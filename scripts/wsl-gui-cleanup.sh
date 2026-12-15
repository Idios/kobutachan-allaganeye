#!/usr/bin/env bash
# wsl-gui-cleanup.sh -- inspect/clean WSL GUI E2E leftovers and build caches.
#
# Usage:
#   scripts/wsl-gui-cleanup.sh [--apply] [--build-cache] [--workspace DIR]
#
# Default is dry-run (prints what would be removed/killed).
#   --apply         actually kill stale processes and remove stale run dirs
#   --build-cache   also remove gui/dist, gui/node_modules, gui/src-tauri/target
#   --workspace DIR remove a WSL checkout under $HOME (run from another checkout)
#
# Stale E2E run dirs are created by scripts/wsl-gui-e2e.sh under
# ${TMPDIR:-/tmp}/allaganeye-wsl-e2e.*. Normal runs remove their own run dir
# and processes; this script is for crash recovery (e.g. SIGKILL) and reclaiming
# build cache space.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
HOME_REAL="$(cd "$HOME" && pwd -P)"
TMP_ROOT="${TMPDIR:-/tmp}"

APPLY=0
BUILD_CACHE=0
WORKSPACE=""

while (( $# > 0 )); do
  case "$1" in
    --apply) APPLY=1 ;;
    --build-cache) BUILD_CACHE=1 ;;
    --workspace)
      shift
      if (( $# == 0 )); then
        printf 'ERROR: --workspace requires a path\n' >&2
        exit 1
      fi
      WORKSPACE="$1"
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

pid_cmdline() {
  local pid="$1"
  tr '\0' ' ' < "/proc/$pid/cmdline" 2>/dev/null || true
}

pid_matches() {
  local pid="$1"
  local needle="$2"
  local cmdline
  [[ "$pid" =~ ^[0-9]+$ ]] || return 1
  (( pid > 1 )) || return 1
  cmdline="$(pid_cmdline "$pid")"
  [[ "$cmdline" == *"$needle"* ]]
}

printf '[wsl-gui-cleanup] repo: %s\n' "$REPO_ROOT"
if (( APPLY )); then
  printf '[wsl-gui-cleanup] mode: APPLY\n'
else
  printf '[wsl-gui-cleanup] mode: dry-run (pass --apply to perform actions)\n'
fi

shopt -s nullglob

for run_dir in "$TMP_ROOT"/allaganeye-wsl-e2e.*; do
  if [[ -L "$run_dir" ]]; then
    printf '[wsl-gui-cleanup] skipped symlink run dir: %s\n' "$run_dir"
    continue
  fi
  [[ -d "$run_dir" ]] || continue
  printf '[wsl-gui-cleanup] stale run dir: %s\n' "$run_dir"

  pid_file="$run_dir/pids"
  runner_pid=""
  driver_pgid=""
  xvfb_pid=""
  xvfb_display=""
  if [[ -f "$pid_file" && ! -L "$pid_file" ]]; then
    while IFS='=' read -r key value || [[ -n "${key:-}" ]]; do
      [[ -n "${key:-}" ]] || continue
      case "$key" in
        runner_pid) runner_pid="${value:-}" ;;
        driver_pgid) driver_pgid="${value:-}" ;;
        xvfb_pid) xvfb_pid="${value:-}" ;;
        xvfb_display) xvfb_display="${value:-}" ;;
      esac
    done < "$pid_file"
  fi

  if [[ "$runner_pid" =~ ^[0-9]+$ ]] && (( runner_pid > 1 )) &&
    pid_matches "$runner_pid" "wsl-gui-e2e.sh"; then
    printf '  skipped: runner pid %s is still active\n' "$runner_pid"
    continue
  fi

  if [[ "$driver_pgid" =~ ^[0-9]+$ ]] && (( driver_pgid > 1 )) &&
    kill -0 -- "-$driver_pgid" 2>/dev/null &&
    pid_matches "$driver_pgid" "tauri-driver"; then
    if (( APPLY )); then
      kill -TERM -- "-$driver_pgid" 2>/dev/null || true
      sleep 0.2
      kill -KILL -- "-$driver_pgid" 2>/dev/null || true
      printf '  killed tauri-driver process group %s\n' "$driver_pgid"
    else
      printf '  would kill tauri-driver process group %s\n' "$driver_pgid"
    fi
  fi

  if [[ "$xvfb_pid" =~ ^[0-9]+$ ]] && (( xvfb_pid > 1 )) &&
    kill -0 "$xvfb_pid" 2>/dev/null &&
    pid_matches "$xvfb_pid" "Xvfb"; then
    if (( APPLY )); then
      kill "$xvfb_pid" 2>/dev/null || true
      printf '  killed Xvfb pid %s\n' "$xvfb_pid"
    else
      printf '  would kill Xvfb pid %s\n' "$xvfb_pid"
    fi
  fi

  if [[ "$xvfb_display" =~ ^[0-9]+$ ]]; then
    display_lock="/tmp/.X${xvfb_display}-lock"
    if [[ -f "$display_lock" && ! -L "$display_lock" ]]; then
      lock_pid="$(tr -d '[:space:]' < "$display_lock" 2>/dev/null || true)"
      if [[ "$xvfb_pid" =~ ^[0-9]+$ ]] && (( xvfb_pid > 1 )) &&
        [[ "$lock_pid" == "$xvfb_pid" ]]; then
        if (( APPLY )); then
          rm -f -- "$display_lock" "/tmp/.X11-unix/X${xvfb_display}" 2>/dev/null || true
          printf '  removed stale X display %s lock/socket\n' "$xvfb_display"
        else
          printf '  would remove stale X display %s lock/socket\n' "$xvfb_display"
        fi
      else
        printf '  warning: skipped X display %s lock (pid mismatch)\n' "$xvfb_display"
      fi
    fi
  fi

  if (( APPLY )); then
    rm -rf -- "$run_dir"
    printf '  removed %s\n' "$run_dir"
  else
    printf '  would remove %s\n' "$run_dir"
  fi
done

for backup in "$REPO_ROOT/gui/.dist-e2e-backup."*; do
  if [[ -L "$backup" || ! -d "$backup" ]]; then
    continue
  fi
  backup_pid="${backup##*.dist-e2e-backup.}"
  if [[ "$backup_pid" =~ ^[0-9]+$ ]] && (( backup_pid > 1 )) &&
    pid_matches "$backup_pid" "wsl-gui-e2e.sh"; then
    printf '[wsl-gui-cleanup] active runner %s owns dist backup; skipping: %s\n' \
      "$backup_pid" "$backup"
    continue
  fi
  if [[ ! -d "$REPO_ROOT/gui/dist" ]]; then
    if (( APPLY )); then
      mv -- "$backup" "$REPO_ROOT/gui/dist"
      printf '[wsl-gui-cleanup] restored dist backup: %s -> gui/dist\n' "$backup"
    else
      printf '[wsl-gui-cleanup] would restore dist backup: %s -> gui/dist\n' "$backup"
    fi
  else
    printf '[wsl-gui-cleanup] warning: leftover dist backup while gui/dist exists (left in place): %s\n' "$backup"
  fi
done

if (( BUILD_CACHE )); then
  for path in \
    "$REPO_ROOT/gui/dist" \
    "$REPO_ROOT/gui/node_modules" \
    "$REPO_ROOT/gui/src-tauri/target"; do
    if [[ -e "$path" ]]; then
      if (( APPLY )); then
        rm -rf -- "$path"
        printf '[wsl-gui-cleanup] removed build artifact: %s\n' "$path"
      else
        printf '[wsl-gui-cleanup] would remove build artifact: %s\n' "$path"
      fi
    fi
  done
fi

if [[ -n "$WORKSPACE" ]]; then
  if [[ -L "$WORKSPACE" ]]; then
    printf 'ERROR: refusing to remove symlink workspace: %s\n' "$WORKSPACE" >&2
    exit 1
  fi
  if [[ ! -d "$WORKSPACE" ]]; then
    printf 'ERROR: workspace directory not found: %s\n' "$WORKSPACE" >&2
    exit 1
  fi
  resolved="$(cd "$WORKSPACE" && pwd -P)"
  if [[ "$resolved" == "/" || "$resolved" == "$HOME_REAL" || "$resolved" == "$REPO_ROOT" ]]; then
    printf 'ERROR: refusing to remove unsafe workspace path: %s\n' "$resolved" >&2
    exit 1
  fi
  if [[ "$HOME_REAL" == "$resolved"/* || "$REPO_ROOT" == "$resolved"/* ]]; then
    printf 'ERROR: refusing to remove ancestor of HOME/repo: %s\n' "$resolved" >&2
    exit 1
  fi
  if [[ "$resolved" == /mnt/* || "$resolved" != "$HOME_REAL"/* ]]; then
    printf 'ERROR: --workspace must be an ext4 checkout under HOME: %s\n' "$resolved" >&2
    exit 1
  fi
  if [[ ! -e "$resolved/.git" || ! -f "$resolved/pyproject.toml" ]]; then
    printf 'ERROR: refusing non-Allaganeye workspace (missing .git/pyproject.toml): %s\n' \
      "$resolved" >&2
    exit 1
  fi
  if (( APPLY )); then
    rm -rf -- "$resolved"
    printf '[wsl-gui-cleanup] removed workspace: %s\n' "$resolved"
  else
    printf '[wsl-gui-cleanup] would remove workspace: %s\n' "$resolved"
  fi
fi

if (( ! APPLY )); then
  printf '[wsl-gui-cleanup] dry-run complete; pass --apply to perform the listed actions\n'
fi
