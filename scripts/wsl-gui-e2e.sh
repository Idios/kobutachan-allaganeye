#!/usr/bin/env bash
# wsl-gui-e2e.sh -- build and run the GUI E2E smoke test headlessly (WSL2/Linux).
#
# Usage:
#   scripts/wsl-gui-e2e.sh [--skip-build] [--keep-temp] [--fixture PATH]
#
# What it does:
#   1. Builds gui/dist with VITE_E2E_SEAM=1 and the debug Tauri binary
#      (unless --skip-build).
#   2. Starts a private Xvfb display and runs scripts/e2e/gui-smoke.mjs
#      against a staged copy of the binary with isolated XDG state.
#   3. On exit (including failures/signals) kills Xvfb/tauri-driver/app,
#      restores any pre-existing gui/dist, and removes its temp directory.
#
# Prerequisites and cleanup notes: docs/wsl-gui-test.md
#
# Exit: 0 pass / 124 timeout / 127 missing prerequisite / other test failure.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"

SKIP_BUILD=0
KEEP_TEMP=0
FIXTURE="$REPO_ROOT/tests/fixtures/smoke_3s.mp4"

while (( $# > 0 )); do
  case "$1" in
    --skip-build) SKIP_BUILD=1 ;;
    --keep-temp) KEEP_TEMP=1 ;;
    --fixture)
      shift
      if (( $# == 0 )); then
        printf 'ERROR: --fixture requires a path\n' >&2
        exit 1
      fi
      FIXTURE="$1"
      ;;
    -h|--help)
      awk 'NR==1 && /^#!/ {next} /^# ?/ {sub(/^# ?/, ""); print; next} {exit}' "$0"
      exit 0
      ;;
    *)
      printf 'ERROR: unknown argument: %s\n' "$1" >&2
      exit 1
      ;;
  esac
  shift
done

if [[ -d "$HOME/.cargo/bin" ]]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

for cmd in node npm cargo Xvfb xdpyinfo tauri-driver WebKitWebDriver ffprobe; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    printf 'ERROR: %s not found in PATH (see docs/wsl-gui-test.md prerequisites)\n' "$cmd" >&2
    exit 127
  fi
done

if [[ ! -f "$FIXTURE" ]]; then
  printf 'ERROR: fixture not found: %s\n' "$FIXTURE" >&2
  exit 1
fi
FIXTURE="$(cd "$(dirname "$FIXTURE")" && pwd -P)/$(basename "$FIXTURE")"
VIDEO_SIZE="$(ffprobe -v error -select_streams v:0 \
  -show_entries stream=width,height -of csv=p=0 "$FIXTURE" 2>/dev/null | sed -n '1p' | tr -d '\r')"
if [[ ! "$VIDEO_SIZE" =~ ^[0-9]+,[0-9]+$ ]]; then
  printf 'ERROR: could not read video resolution from fixture: %s\n' "$FIXTURE" >&2
  exit 1
fi
EXPECTED_RESOLUTION="${VIDEO_SIZE%,*}×${VIDEO_SIZE#*,}"

RUN_DIR="$(mktemp -d "${TMPDIR:-/tmp}/allaganeye-wsl-e2e.XXXXXX")"
PID_FILE="$RUN_DIR/pids"
printf 'runner_pid=%s\n' "$$" > "$PID_FILE"

DIST_DIR="$REPO_ROOT/gui/dist"
DIST_BACKUP="$REPO_ROOT/gui/.dist-e2e-backup.$$"
DIST_EXISTED=0
DIST_BACKED_UP=0
XVFB_PID=""
DISPLAY_NUM=""
STAGED_BIN=""

terminate_staged_app() {
  [[ -n "$STAGED_BIN" ]] || return 0
  local proc_dir pid cmdline
  for proc_dir in /proc/[0-9]*; do
    [[ -r "$proc_dir/cmdline" ]] || continue
    pid="${proc_dir#/proc/}"
    cmdline="$(tr '\0' ' ' < "$proc_dir/cmdline" 2>/dev/null || true)"
    if [[ "$cmdline" == "$STAGED_BIN" || "$cmdline" == "$STAGED_BIN "* ]]; then
      kill -TERM "$pid" 2>/dev/null || true
    fi
  done
  sleep 0.1
  for proc_dir in /proc/[0-9]*; do
    [[ -r "$proc_dir/cmdline" ]] || continue
    pid="${proc_dir#/proc/}"
    cmdline="$(tr '\0' ' ' < "$proc_dir/cmdline" 2>/dev/null || true)"
    if [[ "$cmdline" == "$STAGED_BIN" || "$cmdline" == "$STAGED_BIN "* ]]; then
      kill -KILL "$pid" 2>/dev/null || true
    fi
  done
}

stop_xvfb() {
  if [[ -n "$XVFB_PID" ]] && kill -0 "$XVFB_PID" 2>/dev/null; then
    kill "$XVFB_PID" 2>/dev/null || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      kill -0 "$XVFB_PID" 2>/dev/null || break
      sleep 0.1
    done
    if kill -0 "$XVFB_PID" 2>/dev/null; then
      kill -KILL "$XVFB_PID" 2>/dev/null || true
    fi
    wait "$XVFB_PID" 2>/dev/null || true
  fi
}

cleanup() {
  local status=$?
  local key value driver_cmd lock_file lock_pid
  trap - EXIT INT TERM
  set +e

  terminate_staged_app
  if [[ -f "$PID_FILE" ]]; then
    while IFS='=' read -r key value || [[ -n "${key:-}" ]]; do
      if [[ "$key" == "driver_pgid" && "$value" =~ ^[0-9]+$ ]] && (( value > 1 )); then
        if [[ -r "/proc/$value/cmdline" ]]; then
          driver_cmd="$(tr '\0' ' ' < "/proc/$value/cmdline" 2>/dev/null || true)"
          if [[ "$driver_cmd" == *tauri-driver* ]]; then
            kill -TERM -- "-$value" 2>/dev/null
            sleep 0.2
            kill -KILL -- "-$value" 2>/dev/null
          fi
        fi
      fi
    done < "$PID_FILE"
  fi
  stop_xvfb
  if [[ -n "$DISPLAY_NUM" && "$DISPLAY_NUM" =~ ^[0-9]+$ ]]; then
    lock_file="/tmp/.X${DISPLAY_NUM}-lock"
    if [[ -f "$lock_file" ]]; then
      lock_pid="$(tr -d '[:space:]' < "$lock_file" 2>/dev/null)"
      if [[ -n "$XVFB_PID" && "$lock_pid" == "$XVFB_PID" ]]; then
        rm -f -- "$lock_file" "/tmp/.X11-unix/X${DISPLAY_NUM}" 2>/dev/null
      fi
    fi
  fi

  if (( DIST_BACKED_UP )); then
    if [[ -d "$DIST_BACKUP" ]]; then
      rm -rf -- "$DIST_DIR"
      if ! mv "$DIST_BACKUP" "$DIST_DIR" 2>/dev/null; then
        printf '[wsl-gui-e2e] ERROR: failed to restore gui/dist from %s\n' "$DIST_BACKUP" >&2
        status=1
      fi
    fi
  elif (( ! SKIP_BUILD )) && (( ! DIST_EXISTED )); then
    rm -rf -- "$DIST_DIR"
  fi

  if [[ -d "$RUN_DIR" ]]; then
    if (( KEEP_TEMP )); then
      printf '[wsl-gui-e2e] temp kept: %s\n' "$RUN_DIR" >&2
    else
      rm -rf -- "$RUN_DIR"
    fi
  fi
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if (( ! SKIP_BUILD )) && [[ -d "$DIST_DIR" ]]; then
  DIST_EXISTED=1
  mv "$DIST_DIR" "$DIST_BACKUP"
  DIST_BACKED_UP=1
fi

start_xvfb() {
  local d ready
  for (( d = 90; d <= 120; d++ )); do
    if [[ -e "/tmp/.X${d}-lock" || -e "/tmp/.X11-unix/X${d}" ]]; then
      continue
    fi
    Xvfb ":${d}" -screen 0 1440x900x24 -nolisten tcp >"$RUN_DIR/xvfb.log" 2>&1 &
    XVFB_PID=$!
    ready=0
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      if ! kill -0 "$XVFB_PID" 2>/dev/null; then
        break
      fi
      if xdpyinfo -display ":${d}" >/dev/null 2>&1; then
        ready=1
        break
      fi
      sleep 0.1
    done
    # On WSL, /tmp/.X11-unix is mode 0777 (not 1777) so Xvfb cannot create the
    # filesystem socket and serves X11 via the Linux abstract socket instead.
    if (( ready )) && kill -0 "$XVFB_PID" 2>/dev/null; then
      DISPLAY_NUM="$d"
      printf 'xvfb_pid=%s\nxvfb_display=%s\n' "$XVFB_PID" "$DISPLAY_NUM" >> "$PID_FILE"
      return 0
    fi
    kill "$XVFB_PID" 2>/dev/null || true
    wait "$XVFB_PID" 2>/dev/null || true
    XVFB_PID=""
  done
  printf 'ERROR: could not start Xvfb on displays 90-120\n' >&2
  return 1
}

cd "$REPO_ROOT/gui"
if [[ ! -d node_modules ]]; then
  printf '[wsl-gui-e2e] npm ci\n'
  npm ci --no-audit --no-fund
fi

if (( ! SKIP_BUILD )); then
  printf '[wsl-gui-e2e] build frontend (VITE_E2E_SEAM=1)\n'
  VITE_E2E_SEAM=1 npm run build
  printf '[wsl-gui-e2e] build Tauri debug binary\n'
  (
    cd "$REPO_ROOT/gui/src-tauri"
    # Force tauri-build to re-embed the freshly built E2E dist.
    touch build.rs
    cargo build
  )
fi

BUILT_BIN="$REPO_ROOT/gui/src-tauri/target/debug/allaganeye-gui"
if [[ ! -x "$BUILT_BIN" ]]; then
  printf 'ERROR: built binary not found: %s\n' "$BUILT_BIN" >&2
  exit 1
fi

mkdir -p \
  "$RUN_DIR/app" \
  "$RUN_DIR/artifacts" \
  "$RUN_DIR/xdg/data" \
  "$RUN_DIR/xdg/cache" \
  "$RUN_DIR/xdg/config" \
  "$RUN_DIR/xdg/state"
STAGED_BIN="$RUN_DIR/app/allaganeye-gui"
cp "$BUILT_BIN" "$STAGED_BIN"
chmod +x "$STAGED_BIN"

start_xvfb

export DISPLAY=":${DISPLAY_NUM}"
unset WAYLAND_DISPLAY
unset LOG_DIR_OVERRIDE
export XDG_DATA_HOME="$RUN_DIR/xdg/data"
export XDG_CACHE_HOME="$RUN_DIR/xdg/cache"
export XDG_CONFIG_HOME="$RUN_DIR/xdg/config"
export XDG_STATE_HOME="$RUN_DIR/xdg/state"
export GDK_BACKEND=x11
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export WEBKIT_DISABLE_DMABUF_RENDERER=1
export LIBGL_ALWAYS_SOFTWARE=1
export AE_E2E_APP_BIN="$STAGED_BIN"
export AE_E2E_FIXTURE="$FIXTURE"
export AE_E2E_EXPECT_RESOLUTION="$EXPECTED_RESOLUTION"
export AE_E2E_ARTIFACT_DIR="$RUN_DIR/artifacts"
export AE_E2E_PID_FILE="$PID_FILE"

set +e
if command -v timeout >/dev/null 2>&1; then
  timeout "${AE_E2E_TIMEOUT:-180}" node "$REPO_ROOT/scripts/e2e/gui-smoke.mjs"
else
  node "$REPO_ROOT/scripts/e2e/gui-smoke.mjs"
fi
NODE_RC=$?
set -e

if (( NODE_RC != 0 )); then
  printf '[wsl-gui-e2e] FAILED (exit %s)\n' "$NODE_RC" >&2
  exit "$NODE_RC"
fi

printf '[wsl-gui-e2e] OK\n'
