#!/usr/bin/env bash
# wsl-gui-e2e.sh -- build and run the GUI E2E smoke test headlessly (WSL2/Linux).
#
# Usage:
#   scripts/wsl-gui-e2e.sh [--skip-build] [--keep-temp] [--fixture PATH] [--workflow]
#
# What it does:
#   1. Builds gui/dist with VITE_E2E_SEAM=1 and the debug Tauri binary
#      (unless --skip-build).
#   2. Starts a private Xvfb display and runs scripts/e2e/gui-smoke.mjs
#      against a staged copy of the binary with isolated HOME/XDG/TMPDIR.
#   3. On exit (including failures/signals) kills processes owned by this run,
#      restores any pre-existing gui/dist, and removes its temp directory.
#
# With --workflow, runs the detect -> export -> minimap crop -> clip cut
# workflow through the real GUI and Python CLI against a generated synthetic
# fixture (requires .venv in the checkout; see docs/wsl-gui-test.md).
#
# Ownership: every child spawned for the test inherits AE_E2E_RUN_ID=$RUN_DIR.
# Cleanup only signals PIDs verified by PID+starttime, run-id environment match,
# or the exact staged-binary path (see scripts/wsl-gui-cleanup.sh).
#
# Prerequisites and cleanup notes: docs/wsl-gui-test.md
#
# Exit: 0 pass / 124 timeout / 127 missing prerequisite or unsupported Node.js
#       / other test failure.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
if [[ ! -f "$REPO_ROOT/pyproject.toml" || ! -d "$REPO_ROOT/allaganeye" ||
  ! -d "$REPO_ROOT/gui/src-tauri" ]]; then
  printf 'ERROR: %s does not look like an Allaganeye checkout\n' "$REPO_ROOT" >&2
  exit 1
fi

DIST_DIR="$REPO_ROOT/gui/dist"
DIST_MARKER="$REPO_ROOT/gui/.dist-e2e-active"

resolve_venv_bin() {
  local repo_root="$1"
  if [[ -x "$repo_root/.venv/bin/python3" ]]; then
    printf '%s\n' "$repo_root/.venv/bin"
    return 0
  fi
  if [[ -e "$repo_root/.git" ]]; then
    local common_git_dir common_root
    common_git_dir="$(
      env -u GIT_DIR -u GIT_WORK_TREE -u GIT_COMMON_DIR \
        git -C "$repo_root" rev-parse --git-common-dir 2>/dev/null || true
    )"
    if [[ -n "$common_git_dir" ]]; then
      if [[ "$common_git_dir" != /* ]]; then
        common_git_dir="$repo_root/$common_git_dir"
      fi
      if [[ -d "$common_git_dir" ]] &&
        common_root="$(cd -- "$common_git_dir/.." 2>/dev/null && pwd -P)"; then
        if [[ -f "$common_root/pyproject.toml" && -d "$common_root/allaganeye" &&
          -x "$common_root/.venv/bin/python3" ]]; then
          printf '%s\n' "$common_root/.venv/bin"
          return 0
        fi
      fi
    fi
  fi
  printf '%s\n' "$repo_root/.venv/bin"
}

SKIP_BUILD=0
KEEP_TEMP=0
WORKFLOW=0
FIXTURE_EXPLICIT=0
FIXTURE="$REPO_ROOT/tests/fixtures/smoke_3s.mp4"
VENV_BIN="$(resolve_venv_bin "$REPO_ROOT")"

while (( $# > 0 )); do
  case "$1" in
    --skip-build) SKIP_BUILD=1 ;;
    --keep-temp) KEEP_TEMP=1 ;;
    --workflow) WORKFLOW=1 ;;
    --fixture)
      shift
      if (( $# == 0 )); then
        printf 'ERROR: --fixture requires a path\n' >&2
        exit 1
      fi
      FIXTURE="$1"
      FIXTURE_EXPLICIT=1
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

# The marker means a build run owns gui/dist (or a crashed run left state
# behind). Fail closed before touching anything; the actual acquire below is
# atomic with noclobber to close the concurrent-start race.
if [[ -e "$DIST_MARKER" || -L "$DIST_MARKER" ]]; then
  printf 'ERROR: %s exists: another E2E run is active or a crashed run needs cleanup.\n' \
    "$DIST_MARKER" >&2
  printf '       Run `bash scripts/wsl-gui-cleanup.sh --apply` before starting a new run.\n' >&2
  exit 1
fi

if [[ -d "$HOME/.cargo/bin" ]]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

for cmd in node npm cargo Xvfb xdpyinfo tauri-driver WebKitWebDriver ffprobe; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    printf 'ERROR: %s not found in PATH (see docs/wsl-gui-test.md prerequisites)\n' "$cmd" >&2
    exit 127
  fi
done

NODE_MAJOR="$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || true)"
if [[ ! "$NODE_MAJOR" =~ ^[0-9]+$ ]] || (( NODE_MAJOR < 22 )); then
  printf 'ERROR: Node.js 22+ is required (found %s; see docs/wsl-gui-test.md)\n' \
    "$(node --version 2>/dev/null || printf 'unknown')" >&2
  exit 127
fi

EXPECTED_RESOLUTION=""
if (( WORKFLOW )); then
  if [[ ! -x "$VENV_BIN/python3" ]]; then
    printf 'ERROR: --workflow requires %s/python3 (create the venv first; see docs/wsl-gui-test.md)\n' \
      "$VENV_BIN" >&2
    exit 127
  fi
  if ! "$VENV_BIN/python3" -c 'import cv2, numpy, typer' >/dev/null 2>&1; then
    printf 'ERROR: --workflow requires Python dependencies in %s (pip install -e . -c constraints.txt)\n' \
      "$VENV_BIN" >&2
    exit 127
  fi
else
  if [[ ! -f "$FIXTURE" ]]; then
    printf 'ERROR: fixture not found or not a regular file: %s\n' "$FIXTURE" >&2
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
fi

# Read the 22nd field of /proc/<pid>/stat (timestamps since boot). Paired with
# the PID it identifies a process instance even if the PID is later reused.
proc_starttime() {
  local pid="$1" stat rest
  local -a fields
  [[ "$pid" =~ ^[0-9]+$ ]] && (( pid > 1 )) || return 1
  [[ -r "/proc/$pid/stat" ]] || return 1
  stat="$(<"/proc/$pid/stat")" || return 1
  rest="${stat##*)}"
  read -r -a fields <<< "$rest"
  [[ ${#fields[@]} -ge 20 ]] || return 1
  printf '%s\n' "${fields[19]}"
}

pid_instance_matches() {
  local pid="$1" expected_starttime="$2" current
  [[ "$pid" =~ ^[0-9]+$ ]] && (( pid > 1 )) || return 1
  [[ -n "$expected_starttime" ]] || return 1
  current="$(proc_starttime "$pid" || true)"
  [[ -n "$current" && "$current" == "$expected_starttime" ]]
}

# True when /proc/<pid>/environ contains the exact NUL-delimited entry.
# Reads NUL entries directly (no `tr | grep -q` pipeline) so a match does not
# trigger SIGPIPE on the producer under `set -o pipefail`.
proc_environ_has() {
  local pid="$1" needle="$2" entry
  [[ "$pid" =~ ^[0-9]+$ ]] && (( pid > 1 )) || return 1
  [[ -O "/proc/$pid" && -r "/proc/$pid/environ" ]] || return 1
  {
    while IFS= read -r -d '' entry; do
      if [[ "$entry" == "$needle" ]]; then
        return 0
      fi
    done < "/proc/$pid/environ"
  } 2>/dev/null
  return 1
}

pids_with_run_id() {
  local run_id="$1" proc_dir pid
  for proc_dir in /proc/[0-9]*; do
    pid="${proc_dir#/proc/}"
    [[ "$pid" == "$$" ]] && continue
    if proc_environ_has "$pid" "AE_E2E_RUN_ID=$run_id"; then
      printf '%s\n' "$pid"
    fi
  done
  return 0
}

terminate_run_processes() {
  local run_id="$1" pid pids starttime i
  local -a target_pids=()
  local -a target_starts=()
  pids="$(pids_with_run_id "$run_id")"
  [[ -n "$pids" ]] || return 0
  while IFS= read -r pid; do
    [[ -n "$pid" ]] || continue
    starttime="$(proc_starttime "$pid" || true)"
    [[ -n "$starttime" ]] || continue
    target_pids+=("$pid")
    target_starts+=("$starttime")
    if pid_instance_matches "$pid" "$starttime" &&
      proc_environ_has "$pid" "AE_E2E_RUN_ID=$run_id"; then
      kill -TERM "$pid" 2>/dev/null || true
    fi
  done <<< "$pids"
  sleep 0.2
  for (( i = 0; i < ${#target_pids[@]}; i++ )); do
    pid="${target_pids[$i]}"
    starttime="${target_starts[$i]}"
    if pid_instance_matches "$pid" "$starttime" &&
      proc_environ_has "$pid" "AE_E2E_RUN_ID=$run_id"; then
      kill -KILL "$pid" 2>/dev/null || true
    fi
  done
  pids="$(pids_with_run_id "$run_id")"
  while IFS= read -r pid; do
    [[ -n "$pid" ]] || continue
    starttime="$(proc_starttime "$pid" || true)"
    [[ -n "$starttime" ]] || continue
    if pid_instance_matches "$pid" "$starttime" &&
      proc_environ_has "$pid" "AE_E2E_RUN_ID=$run_id"; then
      kill -KILL "$pid" 2>/dev/null || true
    fi
  done <<< "$pids"
}

RUN_DIR="$(mktemp -d "${TMPDIR:-/tmp}/allaganeye-wsl-e2e.XXXXXX")"
RUN_ID="$RUN_DIR"
PID_FILE="$RUN_DIR/pids"
RUNNER_STARTTIME="$(proc_starttime "$$" || true)"
if [[ -z "$RUNNER_STARTTIME" ]]; then
  printf 'ERROR: cannot read starttime for runner pid %s\n' "$$" >&2
  rm -rf -- "$RUN_DIR"
  exit 1
fi
printf 'run_id=%s\nrunner_pid=%s\nrunner_starttime=%s\n' \
  "$RUN_ID" "$$" "$RUNNER_STARTTIME" > "$PID_FILE"

DIST_BACKUP="$REPO_ROOT/gui/.dist-e2e-backup.$$.${RUNNER_STARTTIME}"
DIST_OWNER="$$.${RUNNER_STARTTIME}"
DIST_BACKED_UP=0
DIST_CREATED=0
DIST_MARKER_OWNED=0
XVFB_PID=""
XVFB_STARTTIME=""
DISPLAY_NUM=""
STAGED_BIN=""

terminate_staged_app() {
  [[ -n "$STAGED_BIN" ]] || return 0
  local proc_dir pid cmdline starttime i
  local -a target_pids=()
  local -a target_starts=()
  for proc_dir in /proc/[0-9]*; do
    [[ -r "$proc_dir/cmdline" ]] || continue
    pid="${proc_dir#/proc/}"
    cmdline="$(tr '\0' ' ' < "$proc_dir/cmdline" 2>/dev/null || true)"
    if [[ "$cmdline" == "$STAGED_BIN" || "$cmdline" == "$STAGED_BIN "* ]]; then
      starttime="$(proc_starttime "$pid" || true)"
      [[ -n "$starttime" ]] || continue
      target_pids+=("$pid")
      target_starts+=("$starttime")
      if pid_instance_matches "$pid" "$starttime"; then
        kill -TERM "$pid" 2>/dev/null || true
      fi
    fi
  done
  sleep 0.1
  for (( i = 0; i < ${#target_pids[@]}; i++ )); do
    pid="${target_pids[$i]}"
    starttime="${target_starts[$i]}"
    pid_instance_matches "$pid" "$starttime" || continue
    cmdline="$(tr '\0' ' ' < "/proc/$pid/cmdline" 2>/dev/null || true)"
    if [[ "$cmdline" == "$STAGED_BIN" || "$cmdline" == "$STAGED_BIN "* ]]; then
      kill -KILL "$pid" 2>/dev/null || true
    fi
  done
}

stop_xvfb() {
  if [[ -n "$XVFB_PID" && -n "$XVFB_STARTTIME" ]] &&
    pid_instance_matches "$XVFB_PID" "$XVFB_STARTTIME"; then
    kill "$XVFB_PID" 2>/dev/null || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      pid_instance_matches "$XVFB_PID" "$XVFB_STARTTIME" || break
      sleep 0.1
    done
    if pid_instance_matches "$XVFB_PID" "$XVFB_STARTTIME"; then
      local cmdline
      cmdline="$(tr '\0' ' ' < "/proc/$XVFB_PID/cmdline" 2>/dev/null || true)"
      if [[ "$cmdline" == *Xvfb* ]]; then
        kill -KILL "$XVFB_PID" 2>/dev/null || true
      fi
    fi
    wait "$XVFB_PID" 2>/dev/null || true
  fi
}

restore_dist_backup() {
  local failed="${DIST_DIR}.e2e-failed.$$.${RUNNER_STARTTIME}"
  local moved_current=0
  if [[ ! -d "$DIST_BACKUP" || -L "$DIST_BACKUP" ]]; then
    printf '[wsl-gui-e2e] ERROR: dist backup missing or not a directory: %s\n' \
      "$DIST_BACKUP" >&2
    return 1
  fi
  if [[ -e "$DIST_DIR" || -L "$DIST_DIR" ]]; then
    if [[ -e "$failed" || -L "$failed" ]]; then
      printf '[wsl-gui-e2e] ERROR: restore staging path already exists: %s\n' \
        "$failed" >&2
      return 1
    fi
    if ! mv -- "$DIST_DIR" "$failed"; then
      printf '[wsl-gui-e2e] ERROR: failed to move current gui/dist aside\n' >&2
      return 1
    fi
    moved_current=1
  fi
  if ! mv -- "$DIST_BACKUP" "$DIST_DIR"; then
    printf '[wsl-gui-e2e] ERROR: failed to restore gui/dist from %s\n' \
      "$DIST_BACKUP" >&2
    if (( moved_current )); then
      if mv -- "$failed" "$DIST_DIR" 2>/dev/null; then
        printf '[wsl-gui-e2e] notice: rolled back current gui/dist\n' >&2
      else
        printf '[wsl-gui-e2e] ERROR: could not roll back gui/dist from %s\n' \
          "$failed" >&2
      fi
    fi
    return 1
  fi
  if (( moved_current )); then
    if ! rm -rf -- "$failed"; then
      printf '[wsl-gui-e2e] warning: could not remove %s\n' "$failed" >&2
    fi
  fi
  return 0
}

cleanup() {
  local status=$?
  local key value driver_pgid="" driver_starttime="" driver_cmd lock_file lock_pid
  trap - EXIT INT TERM
  set +e

  terminate_staged_app
  if [[ -f "$PID_FILE" && ! -L "$PID_FILE" ]]; then
    while IFS='=' read -r key value || [[ -n "${key:-}" ]]; do
      case "$key" in
        driver_pgid) driver_pgid="${value:-}" ;;
        driver_starttime) driver_starttime="${value:-}" ;;
      esac
    done < "$PID_FILE"
  fi
  if [[ "$driver_pgid" =~ ^[0-9]+$ ]] && (( driver_pgid > 1 )) &&
    kill -0 -- "-$driver_pgid" 2>/dev/null &&
    proc_environ_has "$driver_pgid" "AE_E2E_RUN_ID=$RUN_ID"; then
    driver_cmd="$(tr '\0' ' ' < "/proc/$driver_pgid/cmdline" 2>/dev/null || true)"
    local current_starttime
    current_starttime="$(proc_starttime "$driver_pgid" || true)"
    if [[ "$driver_cmd" == *tauri-driver* ]] &&
      { [[ -z "$driver_starttime" ]] || [[ "$current_starttime" == "$driver_starttime" ]]; }; then
      kill -TERM -- "-$driver_pgid" 2>/dev/null
      sleep 0.2
      if [[ -n "$driver_starttime" ]] &&
        pid_instance_matches "$driver_pgid" "$driver_starttime" &&
        proc_environ_has "$driver_pgid" "AE_E2E_RUN_ID=$RUN_ID"; then
        kill -KILL -- "-$driver_pgid" 2>/dev/null
      fi
    fi
  fi
  stop_xvfb
  terminate_run_processes "$RUN_ID"

  if [[ -n "$DISPLAY_NUM" && "$DISPLAY_NUM" =~ ^[0-9]+$ ]]; then
    lock_file="/tmp/.X${DISPLAY_NUM}-lock"
    if [[ -f "$lock_file" && ! -L "$lock_file" ]]; then
      lock_pid="$(tr -d '[:space:]' < "$lock_file" 2>/dev/null)"
      if [[ -n "$XVFB_PID" && "$lock_pid" == "$XVFB_PID" ]]; then
        rm -f -- "$lock_file" "/tmp/.X11-unix/X${DISPLAY_NUM}" 2>/dev/null
      fi
    fi
  fi

  # If a signal arrived between `mv dist backup` and setting DIST_BACKED_UP,
  # the uniquely-named backup proves our ownership; recover it on exit.
  if (( ! DIST_BACKED_UP && DIST_MARKER_OWNED )) &&
    [[ -d "$DIST_BACKUP" && ! -L "$DIST_BACKUP" ]]; then
    DIST_BACKED_UP=1
  fi
  dist_resolved=0
  if (( DIST_BACKED_UP )); then
    if restore_dist_backup; then
      dist_resolved=1
    else
      printf '[wsl-gui-e2e] ERROR: gui/dist restore failed; backup kept at %s\n' \
        "$DIST_BACKUP" >&2
      status=1
    fi
  elif (( DIST_CREATED )); then
    if rm -rf -- "$DIST_DIR" 2>/dev/null; then
      dist_resolved=1
    else
      printf '[wsl-gui-e2e] warning: could not remove generated gui/dist\n' >&2
      status=1
    fi
  else
    dist_resolved=1
  fi
  if (( DIST_MARKER_OWNED && dist_resolved )); then
    if [[ -f "$DIST_MARKER" && ! -L "$DIST_MARKER" ]]; then
      marker_value="$(tr -d '[:space:]' < "$DIST_MARKER" 2>/dev/null || true)"
      if [[ "$marker_value" == "$DIST_OWNER" ]]; then
        rm -f -- "$DIST_MARKER" 2>/dev/null || true
      fi
    fi
  elif (( DIST_MARKER_OWNED && ! dist_resolved )); then
    printf '[wsl-gui-e2e] note: leaving dist marker for crash recovery: %s\n' \
      "$DIST_MARKER" >&2
  fi

  if [[ -n "$RUN_DIR" && -d "$RUN_DIR" ]]; then
    if (( KEEP_TEMP )); then
      printf '[wsl-gui-e2e] temp kept: %s\n' "$RUN_DIR" >&2
    else
      if ! rm -rf -- "$RUN_DIR"; then
        printf '[wsl-gui-e2e] warning: could not remove temp dir: %s\n' "$RUN_DIR" >&2
      fi
    fi
  fi
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if (( ! SKIP_BUILD )); then
  # Acquire the dist ownership marker atomically (O_CREAT|O_EXCL via noclobber)
  # BEFORE touching gui/dist. The early preflight gives a clear message for a
  # stale marker; noclobber closes the race against a concurrent run.
  if ! ( set -C; printf '%s\n' "$DIST_OWNER" > "$DIST_MARKER" ) 2>/dev/null; then
    printf 'ERROR: could not acquire %s (another E2E run is active; run cleanup first)\n' \
      "$DIST_MARKER" >&2
    exit 1
  fi
  DIST_MARKER_OWNED=1

  if [[ -e "$DIST_DIR" || -L "$DIST_DIR" ]]; then
    if [[ ! -d "$DIST_DIR" || -L "$DIST_DIR" ]]; then
      printf 'ERROR: gui/dist exists but is not a regular directory: %s\n' "$DIST_DIR" >&2
      exit 1
    fi
    if [[ -e "$DIST_BACKUP" || -L "$DIST_BACKUP" ]]; then
      printf 'ERROR: dist backup path already exists: %s\n' "$DIST_BACKUP" >&2
      exit 1
    fi
    if ! mv -- "$DIST_DIR" "$DIST_BACKUP"; then
      printf 'ERROR: failed to back up gui/dist to %s\n' "$DIST_BACKUP" >&2
      exit 1
    fi
    DIST_BACKED_UP=1
  fi
  DIST_CREATED=1
fi

start_xvfb() {
  local d ready attempt display_lock lock_owner
  for (( d = 90; d <= 120; d++ )); do
    if [[ -e "/tmp/.X${d}-lock" || -e "/tmp/.X11-unix/X${d}" ]]; then
      continue
    fi
    AE_E2E_RUN_ID="$RUN_ID" Xvfb ":${d}" -screen 0 1440x900x24 -nolisten tcp \
      >"$RUN_DIR/xvfb.log" 2>&1 &
    XVFB_PID=$!
    ready=0
    for (( attempt = 0; attempt < 50; attempt++ )); do
      if ! kill -0 "$XVFB_PID" 2>/dev/null; then
        break
      fi
      if xdpyinfo -display ":${d}" >/dev/null 2>&1; then
        display_lock="/tmp/.X${d}-lock"
        if [[ -f "$display_lock" && ! -L "$display_lock" ]]; then
          lock_owner="$(tr -d '[:space:]' < "$display_lock" 2>/dev/null || true)"
          # Another concurrent runner may have won this display; never adopt
          # its X server as ours. Only accept the display whose lock names us.
          if [[ "$lock_owner" == "$XVFB_PID" ]]; then
            ready=1
          fi
        else
          ready=1
        fi
        break
      fi
      sleep 0.1
    done
    # On WSL, /tmp/.X11-unix is mode 0777 (not 1777) so Xvfb cannot create the
    # filesystem socket and serves X11 via the Linux abstract socket instead.
    if (( ready )) && kill -0 "$XVFB_PID" 2>/dev/null; then
      DISPLAY_NUM="$d"
      XVFB_STARTTIME="$(proc_starttime "$XVFB_PID" || true)"
      if [[ -z "$XVFB_STARTTIME" ]]; then
        printf 'ERROR: cannot read starttime for Xvfb pid %s\n' "$XVFB_PID" >&2
        stop_xvfb
        return 1
      fi
      printf 'xvfb_pid=%s\nxvfb_starttime=%s\nxvfb_display=%s\n' \
        "$XVFB_PID" "$XVFB_STARTTIME" "$DISPLAY_NUM" >> "$PID_FILE"
      return 0
    fi
    kill "$XVFB_PID" 2>/dev/null || true
    wait "$XVFB_PID" 2>/dev/null || true
    display_lock="/tmp/.X${d}-lock"
    if [[ -f "$display_lock" && ! -L "$display_lock" ]]; then
      lock_owner="$(tr -d '[:space:]' < "$display_lock" 2>/dev/null || true)"
      if [[ "$lock_owner" == "$XVFB_PID" ]]; then
        rm -f -- "$display_lock" "/tmp/.X11-unix/X${d}" 2>/dev/null || true
      fi
    fi
    XVFB_PID=""
  done
  printf 'ERROR: could not start Xvfb on displays 90-120\n' >&2
  return 1
}

cd "$REPO_ROOT/gui"

if (( WORKFLOW )); then
  WORKFLOW_DIR="$RUN_DIR/workflow"
  mkdir -p "$WORKFLOW_DIR"
  if (( FIXTURE_EXPLICIT )); then
    if [[ ! -f "$FIXTURE" ]]; then
      printf 'ERROR: fixture not found or not a regular file: %s\n' "$FIXTURE" >&2
      exit 1
    fi
    FIXTURE="$(cd "$(dirname "$FIXTURE")" && pwd -P)/$(basename "$FIXTURE")"
    # prepare_workflow.py writes metadata/cache beside its input video; stage
    # the explicit fixture inside RUN_DIR so external recordings are untouched.
    STAGED_FIXTURE="$WORKFLOW_DIR/$(basename "$FIXTURE")"
    if [[ -e "$STAGED_FIXTURE" || -L "$STAGED_FIXTURE" ]]; then
      printf 'ERROR: staged fixture path already exists: %s\n' "$STAGED_FIXTURE" >&2
      exit 1
    fi
    if ! cp -- "$FIXTURE" "$STAGED_FIXTURE"; then
      printf 'ERROR: failed to copy fixture into run dir: %s\n' "$STAGED_FIXTURE" >&2
      exit 1
    fi
    FIXTURE="$STAGED_FIXTURE"
    "$VENV_BIN/python3" "$REPO_ROOT/scripts/e2e/prepare_workflow.py" \
      --video "$FIXTURE"
  else
    FIXTURE="$WORKFLOW_DIR/workflow.mp4"
    "$VENV_BIN/python3" "$REPO_ROOT/scripts/e2e/prepare_workflow.py" \
      --video "$FIXTURE" --generate
  fi
  VIDEO_SIZE="$(ffprobe -v error -select_streams v:0 \
    -show_entries stream=width,height -of csv=p=0 "$FIXTURE" 2>/dev/null | sed -n '1p' | tr -d '\r')"
  if [[ ! "$VIDEO_SIZE" =~ ^[0-9]+,[0-9]+$ ]]; then
    printf 'ERROR: could not read video resolution from workflow fixture: %s\n' \
      "$FIXTURE" >&2
    exit 1
  fi
  EXPECTED_RESOLUTION="${VIDEO_SIZE%,*}×${VIDEO_SIZE#*,}"
fi

if [[ ! -d node_modules ]]; then
  printf '[wsl-gui-e2e] npm ci\n'
  npm ci --no-audit --no-fund
fi

if (( ! SKIP_BUILD )); then
  printf '[wsl-gui-e2e] build frontend (VITE_E2E_SEAM=1)\n'
  VITE_E2E_SEAM=1 npm run build
  printf '[wsl-gui-e2e] build Tauri GUI and Rust CLI debug binaries\n'
  (
    cd "$REPO_ROOT"
    # Force tauri-build to re-embed the freshly built E2E dist.
    touch "$REPO_ROOT/gui/src-tauri/build.rs"
    cargo build -p allaganeye-gui -p allaganeye-cli
  )
fi

BUILT_BIN="$REPO_ROOT/target/debug/allaganeye-gui"
BUILT_CLI_BIN="$REPO_ROOT/target/debug/allaganeye"
if [[ ! -x "$BUILT_BIN" ]]; then
  printf 'ERROR: built binary not found: %s\n' "$BUILT_BIN" >&2
  exit 1
fi

mkdir -p \
  "$RUN_DIR/app" \
  "$RUN_DIR/artifacts" \
  "$RUN_DIR/home" \
  "$RUN_DIR/tmp" \
  "$RUN_DIR/xdg/data" \
  "$RUN_DIR/xdg/cache" \
  "$RUN_DIR/xdg/config" \
  "$RUN_DIR/xdg/state" \
  "$RUN_DIR/xdg/runtime" \
  "$RUN_DIR/xdg/mesa"
chmod 700 "$RUN_DIR/xdg/runtime"
STAGED_BIN="$RUN_DIR/app/allaganeye-gui"
cp "$BUILT_BIN" "$STAGED_BIN"
chmod +x "$STAGED_BIN"
if [[ -x "$BUILT_CLI_BIN" ]]; then
  cp "$BUILT_CLI_BIN" "$RUN_DIR/app/allaganeye"
  chmod +x "$RUN_DIR/app/allaganeye"
fi

start_xvfb

export DISPLAY=":${DISPLAY_NUM}"
unset WAYLAND_DISPLAY
unset LOG_DIR_OVERRIDE
# Isolate every state directory the app / WebKitGTK / GStreamer / Mesa may
# write so the real WSL $HOME is not polluted and runs stay independent.
export HOME="$RUN_DIR/home"
export TMPDIR="$RUN_DIR/tmp"
export XDG_DATA_HOME="$RUN_DIR/xdg/data"
export XDG_CACHE_HOME="$RUN_DIR/xdg/cache"
export XDG_CONFIG_HOME="$RUN_DIR/xdg/config"
export XDG_STATE_HOME="$RUN_DIR/xdg/state"
export XDG_RUNTIME_DIR="$RUN_DIR/xdg/runtime"
export MESA_SHADER_CACHE_DIR="$RUN_DIR/xdg/mesa"
# App-level overrides from the developer shell would change the smoke path.
unset ALLAGANEYE_BIN ALLAGANEYE_FFMPEG ALLAGANEYE_EXPORT_CONCURRENCY \
  ALLAGANEYE_INTEGRITY_SKIP ALLAGANEYE_SAMPLE_VIDEO_DIR \
  ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER
export GDK_BACKEND=x11
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export WEBKIT_DISABLE_DMABUF_RENDERER=1
export LIBGL_ALWAYS_SOFTWARE=1
unset AE_E2E_WORKFLOW AE_E2E_WORKFLOW_DIR
if (( WORKFLOW )); then
  # The Rust fallback spawns `python3 -m allaganeye`; prepend the venv so the
  # CLI subprocess resolves the project dependencies installed there.
  export PATH="$VENV_BIN:$PATH"
  export AE_E2E_WORKFLOW=1
  export AE_E2E_WORKFLOW_DIR="$WORKFLOW_DIR"
fi
export AE_E2E_APP_BIN="$STAGED_BIN"
export AE_E2E_FIXTURE="$FIXTURE"
export AE_E2E_EXPECT_RESOLUTION="$EXPECTED_RESOLUTION"
export AE_E2E_ARTIFACT_DIR="$RUN_DIR/artifacts"
export AE_E2E_PID_FILE="$PID_FILE"

set +e
if command -v timeout >/dev/null 2>&1; then
  AE_E2E_RUN_ID="$RUN_ID" timeout "${AE_E2E_TIMEOUT:-180}" \
    node "$REPO_ROOT/scripts/e2e/gui-smoke.mjs"
else
  AE_E2E_RUN_ID="$RUN_ID" node "$REPO_ROOT/scripts/e2e/gui-smoke.mjs"
fi
NODE_RC=$?
set -e

if (( NODE_RC != 0 )); then
  printf '[wsl-gui-e2e] FAILED (exit %s)\n' "$NODE_RC" >&2
  exit "$NODE_RC"
fi

printf '[wsl-gui-e2e] OK\n'
