#!/usr/bin/env bash
# wsl-gui-cleanup.sh -- inspect/clean WSL GUI E2E leftovers and build caches.
#
# Usage:
#   scripts/wsl-gui-cleanup.sh [--apply] [--build-cache] [--workspace DIR]
#
# Default is dry-run (prints what would be removed/killed).
#   --apply         actually kill stale processes and remove stale run dirs
#   --build-cache   also remove gui/dist, gui/node_modules, gui/src-tauri/target
#   --workspace DIR remove a WSL checkout directory (refuses repo root/home/root)
#
# Stale E2E run dirs are created by scripts/wsl-gui-e2e.sh under
# ${TMPDIR:-/tmp}/allaganeye-wsl-e2e.*. Normal runs remove their own run dir
# and processes; this script is for crash recovery (e.g. SIGKILL) and reclaiming
# build cache space.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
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

printf '[wsl-gui-cleanup] repo: %s\n' "$REPO_ROOT"
if (( APPLY )); then
  printf '[wsl-gui-cleanup] mode: APPLY\n'
else
  printf '[wsl-gui-cleanup] mode: dry-run (pass --apply to perform actions)\n'
fi

shopt -s nullglob
for run_dir in "$TMP_ROOT"/allaganeye-wsl-e2e.*; do
  [[ -d "$run_dir" ]] || continue
  printf '[wsl-gui-cleanup] stale run dir: %s\n' "$run_dir"
  pid_file="$run_dir/pids"
  if [[ -f "$pid_file" ]]; then
    while IFS='=' read -r key value; do
      case "$key" in
        driver_pgid)
          if [[ "$value" =~ ^[0-9]+$ ]] && kill -0 -- "-$value" 2>/dev/null; then
            if (( APPLY )); then
              kill -TERM -- "-$value" 2>/dev/null || true
              sleep 0.2
              kill -KILL -- "-$value" 2>/dev/null || true
              printf '  killed process group %s\n' "$value"
            else
              printf '  would kill process group %s\n' "$value"
            fi
          fi
          ;;
        xvfb_pid)
          if [[ "$value" =~ ^[0-9]+$ ]] && kill -0 "$value" 2>/dev/null; then
            if (( APPLY )); then
              kill "$value" 2>/dev/null || true
              printf '  killed Xvfb pid %s\n' "$value"
            else
              printf '  would kill Xvfb pid %s\n' "$value"
            fi
          fi
          ;;
        xvfb_display)
          if [[ -n "$value" && -e "/tmp/.X${value}-lock" ]]; then
            if (( APPLY )); then
              rm -f "/tmp/.X${value}-lock" "/tmp/.X11-unix/X${value}" 2>/dev/null || true
              printf '  removed stale X display %s lock/socket\n' "$value"
            else
              printf '  would remove stale X display %s lock/socket\n' "$value"
            fi
          fi
          ;;
      esac
    done < "$pid_file"
  fi
  if (( APPLY )); then
    rm -rf "$run_dir"
    printf '  removed %s\n' "$run_dir"
  else
    printf '  would remove %s\n' "$run_dir"
  fi
done

if (( BUILD_CACHE )); then
  for path in \
    "$REPO_ROOT/gui/dist" \
    "$REPO_ROOT/gui/node_modules" \
    "$REPO_ROOT/gui/src-tauri/target"; do
    if [[ -e "$path" ]]; then
      if (( APPLY )); then
        rm -rf "$path"
        printf '[wsl-gui-cleanup] removed build artifact: %s\n' "$path"
      else
        printf '[wsl-gui-cleanup] would remove build artifact: %s\n' "$path"
      fi
    fi
  done
fi

if [[ -n "$WORKSPACE" ]]; then
  if [[ ! -d "$WORKSPACE" ]]; then
    printf 'ERROR: workspace directory not found: %s\n' "$WORKSPACE" >&2
    exit 1
  fi
  resolved="$(cd "$WORKSPACE" && pwd -P)"
  if [[ "$resolved" == "/" || "$resolved" == "$HOME" || "$resolved" == "$REPO_ROOT" || -e "$resolved/scripts/wsl-gui-cleanup.sh" ]]; then
    printf 'ERROR: refusing to remove unsafe workspace path: %s\n' "$resolved" >&2
    exit 1
  fi
  if (( APPLY )); then
    rm -rf "$resolved"
    printf '[wsl-gui-cleanup] removed workspace: %s\n' "$resolved"
  else
    printf '[wsl-gui-cleanup] would remove workspace: %s\n' "$resolved"
  fi
fi

if (( ! APPLY )); then
  printf '[wsl-gui-cleanup] dry-run complete; pass --apply to perform the listed actions\n'
fi
