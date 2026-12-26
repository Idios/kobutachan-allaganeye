#!/usr/bin/env bash
# wsl-gui-cleanup.sh -- inspect/clean WSL GUI E2E leftovers and build caches.
#
# Usage:
#   scripts/wsl-gui-cleanup.sh [--apply] [--build-cache] [--workspace DIR]
#
# Default is dry-run (prints what would be removed/killed).
#   --apply         actually kill stale processes and remove stale run dirs
#   --build-cache   also remove gui/dist, gui/node_modules, target, gui/src-tauri/target
#   --workspace DIR remove a disposable WSL clone under $HOME (run a copy from
#                   /tmp; do NOT point this at your primary WSL dev checkout)
#
# Safety contract:
#   - Repo-scoped actions require this script to live inside an Allaganeye
#     checkout (Cargo.toml + crates/allaganeye-cli + gui/src-tauri). A copy placed in
#     /tmp is valid only for --workspace; --build-cache fails closed there.
#   - Processes are only signalled when identity is proven by PID+starttime,
#     AE_E2E_RUN_ID=$run_dir environment, or the staged binary path inside the
#     run dir. Ambiguous ownership is skipped (fail-closed).
#   - A run dir whose runner identity cannot be verified is skipped when
#     owned processes still exist.
#
# Stale E2E run dirs are created by scripts/wsl-gui-e2e.sh under
# ${TMPDIR:-/tmp}/allaganeye-wsl-e2e.*. Normal runs remove their own run dir
# and processes; this script is for crash recovery (e.g. SIGKILL) and reclaiming
# build cache space.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
if [[ -z "${HOME:-}" || ! -d "$HOME" ]]; then
  printf 'ERROR: HOME is unset or not a directory\n' >&2
  exit 1
fi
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

REPO_VALID=0
if [[ -f "$REPO_ROOT/Cargo.toml" && -d "$REPO_ROOT/crates/allaganeye-cli" &&
  -d "$REPO_ROOT/gui/src-tauri" ]]; then
  REPO_VALID=1
fi
if (( BUILD_CACHE && ! REPO_VALID )); then
  printf 'ERROR: --build-cache requires running this script from inside an Allaganeye checkout (%s is not one)\n' \
    "$REPO_ROOT" >&2
  exit 1
fi

is_safe_pid() {
  local pid="$1"
  [[ "$pid" =~ ^[0-9]+$ ]] && (( pid > 1 ))
}

proc_starttime() {
  local pid="$1" stat rest
  local -a fields
  is_safe_pid "$pid" || return 1
  [[ -r "/proc/$pid/stat" ]] || return 1
  stat="$(<"/proc/$pid/stat")" || return 1
  rest="${stat##*)}"
  read -r -a fields <<< "$rest"
  [[ ${#fields[@]} -ge 20 ]] || return 1
  printf '%s\n' "${fields[19]}"
}

pid_cmdline() {
  local pid="$1"
  is_safe_pid "$pid" || return 0
  tr '\0' ' ' < "/proc/$pid/cmdline" 2>/dev/null || true
}

proc_environ_has() {
  local pid="$1" needle="$2" entry
  is_safe_pid "$pid" || return 1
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

pid_matches() {
  local pid="$1" needle="$2" cmdline
  is_safe_pid "$pid" || return 1
  cmdline="$(pid_cmdline "$pid")"
  [[ "$cmdline" == *"$needle"* ]]
}

# PID+starttime identifies one process instance even if the PID is reused.
pid_instance_matches() {
  local pid="$1" expected_starttime="$2" current
  is_safe_pid "$pid" || return 1
  [[ -n "$expected_starttime" ]] || return 1
  current="$(proc_starttime "$pid" || true)"
  [[ -n "$current" && "$current" == "$expected_starttime" ]]
}

# Conservative runner-active check for marker/backup ownership: PID+starttime
# match means the instance is the runner even if its cmdline looks unexpected,
# so callers must skip (fail-closed) rather than treat it as a crashed run.
pid_matches_runner_instance() {
  local pid="$1" starttime="$2"
  is_safe_pid "$pid" && pid_instance_matches "$pid" "$starttime"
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

pids_with_staged_bin() {
  local staged_bin="$1" proc_dir pid cmdline
  for proc_dir in /proc/[0-9]*; do
    [[ -r "$proc_dir/cmdline" ]] || continue
    pid="${proc_dir#/proc/}"
    [[ "$pid" == "$$" ]] && continue
    cmdline="$(tr '\0' ' ' < "$proc_dir/cmdline" 2>/dev/null || true)"
    if [[ "$cmdline" == "$staged_bin" || "$cmdline" == "$staged_bin "* ]]; then
      printf '%s\n' "$pid"
    fi
  done
  return 0
}

kill_pid_list() {
  local pids="$1" pid starttime i
  local -a kill_pids=()
  local -a kill_starts=()
  [[ -n "$pids" ]] || return 0
  while IFS= read -r pid; do
    [[ -n "$pid" ]] || continue
    starttime="$(proc_starttime "$pid" || true)"
    [[ -n "$starttime" ]] || continue
    kill_pids+=("$pid")
    kill_starts+=("$starttime")
    if pid_instance_matches "$pid" "$starttime"; then
      kill -TERM "$pid" 2>/dev/null || true
    fi
  done <<< "$pids"
  sleep 0.2
  for (( i = 0; i < ${#kill_pids[@]}; i++ )); do
    pid="${kill_pids[$i]}"
    starttime="${kill_starts[$i]}"
    if pid_instance_matches "$pid" "$starttime"; then
      kill -KILL "$pid" 2>/dev/null || true
    fi
  done
}

had_error=0
dist_cleanup_blocked=0

printf '[wsl-gui-cleanup] repo: %s\n' "$REPO_ROOT"
if (( REPO_VALID )); then
  printf '[wsl-gui-cleanup] mode: %s\n' "$(
    if (( APPLY )); then printf 'APPLY'; else printf 'dry-run (pass --apply to perform actions)'; fi
  )"
else
  printf '[wsl-gui-cleanup] warning: %s is not an Allaganeye checkout; repo-scoped cleanup disabled\n' \
    "$REPO_ROOT" >&2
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
  run_id=""
  runner_pid=""
  runner_starttime=""
  driver_pgid=""
  driver_starttime=""
  xvfb_pid=""
  xvfb_starttime=""
  xvfb_display=""
  if [[ -f "$pid_file" && ! -L "$pid_file" ]]; then
    while IFS='=' read -r key value || [[ -n "${key:-}" ]]; do
      [[ -n "${key:-}" ]] || continue
      case "$key" in
        run_id) run_id="${value:-}" ;;
        runner_pid) runner_pid="${value:-}" ;;
        runner_starttime) runner_starttime="${value:-}" ;;
        driver_pgid) driver_pgid="${value:-}" ;;
        driver_starttime) driver_starttime="${value:-}" ;;
        xvfb_pid) xvfb_pid="${value:-}" ;;
        xvfb_starttime) xvfb_starttime="${value:-}" ;;
        xvfb_display) xvfb_display="${value:-}" ;;
      esac
    done < "$pid_file"
  fi

  if [[ -n "$run_id" && "$run_id" != "$run_dir" ]]; then
    printf '  warning: ignoring pids run_id that does not match run dir\n'
  fi
  expected_run_id="$run_dir"

  runner_identity_recorded=0
  if is_safe_pid "$runner_pid"; then
    if [[ -n "$runner_starttime" ]]; then
      runner_identity_recorded=1
      if pid_instance_matches "$runner_pid" "$runner_starttime"; then
        dist_cleanup_blocked=1
        if pid_matches "$runner_pid" "wsl-gui-e2e.sh"; then
          printf '  skipped: runner pid %s is still active\n' "$runner_pid"
          continue
        fi
        printf '  skipped: runner pid %s matches recorded starttime but cmdline is unexpected\n' \
          "$runner_pid"
        continue
      fi
    else
      dist_cleanup_blocked=1
      printf '  skipped: runner pid %s has no recorded starttime; cannot verify identity\n' \
        "$runner_pid"
      continue
    fi
  fi

  owned_pids="$(
    {
      pids_with_run_id "$expected_run_id"
      pids_with_staged_bin "$run_dir/app/allaganeye-gui"
    } | sort -u
  )"

  if (( ! runner_identity_recorded )) && [[ -n "$owned_pids" ]]; then
    dist_cleanup_blocked=1
    printf '  skipped: owned processes exist but runner identity is missing/invalid (fail-closed): %s\n' \
      "$(printf '%s' "$owned_pids" | tr '\n' ' ')"
    continue
  fi

  if [[ -n "$owned_pids" ]]; then
    if (( APPLY )); then
      kill_pid_list "$owned_pids"
      printf '  killed processes owned by run: %s\n' \
        "$(printf '%s' "$owned_pids" | tr '\n' ' ')"
      remaining="$(
        {
          pids_with_run_id "$expected_run_id"
          pids_with_staged_bin "$run_dir/app/allaganeye-gui"
        } | sort -u
      )"
      if [[ -n "$remaining" ]]; then
        dist_cleanup_blocked=1
        printf '  warning: owned processes still alive; leaving run dir in place: %s\n' \
          "$(printf '%s' "$remaining" | tr '\n' ' ')"
        continue
      fi
    else
      printf '  would kill processes owned by run: %s\n' \
        "$(printf '%s' "$owned_pids" | tr '\n' ' ')"
    fi
  fi

  if is_safe_pid "$driver_pgid" && [[ -n "$driver_starttime" ]] &&
    pid_instance_matches "$driver_pgid" "$driver_starttime" &&
    pid_matches "$driver_pgid" "tauri-driver" &&
    proc_environ_has "$driver_pgid" "AE_E2E_RUN_ID=$expected_run_id" &&
    kill -0 -- "-$driver_pgid" 2>/dev/null; then
    if (( APPLY )); then
      kill -TERM -- "-$driver_pgid" 2>/dev/null || true
      sleep 0.2
      if pid_instance_matches "$driver_pgid" "$driver_starttime" &&
        pid_matches "$driver_pgid" "tauri-driver"; then
        kill -KILL -- "-$driver_pgid" 2>/dev/null || true
      fi
      printf '  killed tauri-driver process group %s\n' "$driver_pgid"
    else
      printf '  would kill tauri-driver process group %s\n' "$driver_pgid"
    fi
  fi

  xvfb_identity_verified=0
  if is_safe_pid "$xvfb_pid" && [[ -n "$xvfb_starttime" ]]; then
    current_xvfb_start="$(proc_starttime "$xvfb_pid" || true)"
    if [[ -n "$current_xvfb_start" ]]; then
      if [[ "$current_xvfb_start" == "$xvfb_starttime" ]] &&
        pid_matches "$xvfb_pid" "Xvfb"; then
        xvfb_identity_verified=1
        if (( APPLY )); then
          kill -TERM "$xvfb_pid" 2>/dev/null || true
          for _ in 1 2 3 4 5; do
            kill -0 "$xvfb_pid" 2>/dev/null || break
            sleep 0.1
          done
          if pid_instance_matches "$xvfb_pid" "$xvfb_starttime" &&
            pid_matches "$xvfb_pid" "Xvfb"; then
            kill -KILL "$xvfb_pid" 2>/dev/null || true
          fi
          printf '  killed Xvfb pid %s\n' "$xvfb_pid"
        else
          printf '  would kill Xvfb pid %s\n' "$xvfb_pid"
        fi
      else
        printf '  warning: skipped Xvfb pid %s (starttime mismatch or unexpected cmdline)\n' \
          "$xvfb_pid"
      fi
    else
      # The recorded Xvfb PID no longer exists. Its lock/socket can only be
      # removed below when the lock file still names this exact PID.
      xvfb_identity_verified=1
    fi
  elif [[ -n "$xvfb_pid" || -n "$xvfb_display" ]]; then
    printf '  warning: skipped Xvfb pid/display (missing or incomplete identity record)\n'
  fi

  if [[ "$xvfb_display" =~ ^[0-9]+$ ]]; then
    display_lock="/tmp/.X${xvfb_display}-lock"
    if [[ -f "$display_lock" && ! -L "$display_lock" ]]; then
      lock_pid="$(tr -d '[:space:]' < "$display_lock" 2>/dev/null || true)"
      if (( xvfb_identity_verified )) && is_safe_pid "$xvfb_pid" &&
        [[ "$lock_pid" == "$xvfb_pid" ]]; then
        if (( APPLY )); then
          rm -f -- "$display_lock" "/tmp/.X11-unix/X${xvfb_display}" 2>/dev/null || true
          printf '  removed stale X display %s lock/socket\n' "$xvfb_display"
        else
          printf '  would remove stale X display %s lock/socket\n' "$xvfb_display"
        fi
      else
        printf '  warning: skipped X display %s lock (pid mismatch or unverified Xvfb)\n' \
          "$xvfb_display"
      fi
    fi
  fi

  if (( APPLY )); then
    if rm -rf -- "$run_dir"; then
      printf '  removed %s\n' "$run_dir"
    else
      printf 'ERROR: failed to remove run dir: %s\n' "$run_dir" >&2
      had_error=1
    fi
  else
    printf '  would remove %s\n' "$run_dir"
  fi
done

restore_dist_from_backup() {
  local backup="$1" dist="$2" failed
  failed="${dist}.e2e-failed.$$.${RANDOM}"
  if [[ -e "$dist" || -L "$dist" ]]; then
    if [[ -e "$failed" || -L "$failed" ]]; then
      printf 'ERROR: restore staging path exists: %s\n' "$failed" >&2
      return 1
    fi
    if ! mv -- "$dist" "$failed"; then
      printf 'ERROR: failed to move current gui/dist aside\n' >&2
      return 1
    fi
    if ! mv -- "$backup" "$dist"; then
      printf 'ERROR: failed to move backup into gui/dist; rolling back\n' >&2
      if ! mv -- "$failed" "$dist"; then
        printf 'ERROR: rollback failed; current dist kept at %s\n' "$failed" >&2
      fi
      return 1
    fi
    rm -rf -- "$failed" || printf 'warning: could not remove %s\n' "$failed"
  else
    if ! mv -- "$backup" "$dist"; then
      printf 'ERROR: failed to move backup into gui/dist\n' >&2
      return 1
    fi
  fi
  return 0
}

handled_backup=""
if (( REPO_VALID )); then
  dist_marker="$REPO_ROOT/gui/.dist-e2e-active"
  if [[ -e "$dist_marker" || -L "$dist_marker" ]]; then
    if [[ -L "$dist_marker" || ! -f "$dist_marker" ]]; then
      dist_cleanup_blocked=1
      printf '[wsl-gui-cleanup] warning: skipped dist marker (not a regular file): %s\n' \
        "$dist_marker"
    else
      marker_value="$(tr -d '[:space:]' < "$dist_marker" 2>/dev/null || true)"
      if [[ "$marker_value" =~ ^([0-9]+)\.([0-9]+)$ ]]; then
        marker_pid="${BASH_REMATCH[1]}"
        marker_starttime="${BASH_REMATCH[2]}"
        if pid_matches_runner_instance "$marker_pid" "$marker_starttime"; then
          dist_cleanup_blocked=1
          if pid_matches "$marker_pid" "wsl-gui-e2e.sh"; then
            printf '[wsl-gui-cleanup] active runner %s owns dist marker; skipping\n' \
              "$marker_pid"
          else
            printf '[wsl-gui-cleanup] warning: skipped dist marker (pid %s matches recorded starttime but cmdline is unexpected)\n' \
              "$marker_pid"
          fi
        else
          marker_backup="$REPO_ROOT/gui/.dist-e2e-backup.${marker_pid}.${marker_starttime}"
          if [[ -d "$marker_backup" && ! -L "$marker_backup" ]]; then
            handled_backup="$marker_backup"
            if (( APPLY )); then
              if restore_dist_from_backup "$marker_backup" "$REPO_ROOT/gui/dist"; then
                rm -f -- "$dist_marker" 2>/dev/null || true
                printf '[wsl-gui-cleanup] restored dist backup for crashed run: %s -> gui/dist\n' \
                  "$marker_backup"
              else
                dist_cleanup_blocked=1
                printf 'ERROR: failed to restore dist backup for crashed run: %s\n' \
                  "$marker_backup" >&2
                had_error=1
              fi
            else
              printf '[wsl-gui-cleanup] would restore dist backup for crashed run: %s -> gui/dist\n' \
                "$marker_backup"
            fi
          elif [[ -e "$REPO_ROOT/gui/dist" || -L "$REPO_ROOT/gui/dist" ]]; then
            # A marker without a backup proves nothing about dist ownership:
            # the runner may have died before backing up the original dist, or
            # after restoring it. Leave both for manual resolution.
            dist_cleanup_blocked=1
            printf '[wsl-gui-cleanup] warning: dist marker without backup; leaving gui/dist and marker untouched (inspect manually): %s\n' \
              "$dist_marker"
          else
            if (( APPLY )); then
              rm -f -- "$dist_marker" 2>/dev/null || true
              printf '[wsl-gui-cleanup] removed stale dist marker\n'
            else
              printf '[wsl-gui-cleanup] would remove stale dist marker\n'
            fi
          fi
        fi
      else
        dist_cleanup_blocked=1
        printf '[wsl-gui-cleanup] warning: skipped dist marker with invalid content: %s\n' \
          "$dist_marker"
      fi
    fi
  fi

  for backup in "$REPO_ROOT/gui/.dist-e2e-backup."*; do
    if [[ "$backup" == "$handled_backup" ]]; then
      continue
    fi
    if [[ -L "$backup" || ! -d "$backup" ]]; then
      continue
    fi
    backup_suffix="${backup##*.dist-e2e-backup.}"
    if [[ ! "$backup_suffix" =~ ^([0-9]+)\.([0-9]+)$ ]]; then
      printf '[wsl-gui-cleanup] warning: unrecognized dist backup name (left in place): %s\n' \
        "$backup"
      continue
    fi
    backup_pid="${BASH_REMATCH[1]}"
    backup_starttime="${BASH_REMATCH[2]}"
    if pid_matches_runner_instance "$backup_pid" "$backup_starttime"; then
      dist_cleanup_blocked=1
      if pid_matches "$backup_pid" "wsl-gui-e2e.sh"; then
        printf '[wsl-gui-cleanup] active runner %s owns dist backup; skipping: %s\n' \
          "$backup_pid" "$backup"
      else
        printf '[wsl-gui-cleanup] warning: skipped dist backup (pid %s matches recorded starttime but cmdline is unexpected): %s\n' \
          "$backup_pid" "$backup"
      fi
      continue
    fi
    if [[ ! -e "$REPO_ROOT/gui/dist" && ! -L "$REPO_ROOT/gui/dist" ]]; then
      if (( APPLY )); then
        if restore_dist_from_backup "$backup" "$REPO_ROOT/gui/dist"; then
          printf '[wsl-gui-cleanup] restored dist backup: %s -> gui/dist\n' "$backup"
        else
          dist_cleanup_blocked=1
          printf 'ERROR: failed to restore dist backup: %s\n' "$backup" >&2
          had_error=1
        fi
      else
        printf '[wsl-gui-cleanup] would restore dist backup: %s -> gui/dist\n' "$backup"
      fi
    else
      printf '[wsl-gui-cleanup] warning: leftover dist backup while gui/dist exists (left in place): %s\n' \
        "$backup"
    fi
  done
fi

if (( BUILD_CACHE )); then
  if (( dist_cleanup_blocked )); then
    printf '[wsl-gui-cleanup] ERROR: refusing --build-cache because gui/dist ownership is active or unresolved\n' >&2
    had_error=1
  else
    for path in \
      "$REPO_ROOT/gui/dist" \
      "$REPO_ROOT/gui/node_modules" \
      "$REPO_ROOT/target" \
      "$REPO_ROOT/gui/src-tauri/target"; do
      if [[ -e "$path" || -L "$path" ]]; then
        if (( APPLY )); then
          if rm -rf -- "$path"; then
            printf '[wsl-gui-cleanup] removed build artifact: %s\n' "$path"
          else
            printf 'ERROR: failed to remove build artifact: %s\n' "$path" >&2
            had_error=1
          fi
        else
          printf '[wsl-gui-cleanup] would remove build artifact: %s\n' "$path"
        fi
      fi
    done
  fi
fi

if [[ -n "$WORKSPACE" ]]; then
  # Normalize trailing /. and / so `[[ -L ]]` cannot be bypassed by a
  # symlink path written with a trailing slash (`link/` dereferences it).
  workspace_norm="$WORKSPACE"
  while :; do
    while [[ "$workspace_norm" == */. ]]; do
      workspace_norm="${workspace_norm%/.}"
    done
    if [[ "$workspace_norm" == */ && "$workspace_norm" != "/" ]]; then
      workspace_norm="${workspace_norm%/}"
      continue
    fi
    break
  done
  if [[ -z "$workspace_norm" ]]; then
    workspace_norm="/"
  fi
  if [[ -L "$workspace_norm" ]]; then
    printf 'ERROR: refusing to remove symlink workspace: %s\n' "$workspace_norm" >&2
    exit 1
  fi
  if [[ ! -d "$workspace_norm" ]]; then
    printf 'ERROR: workspace directory not found: %s\n' "$workspace_norm" >&2
    exit 1
  fi
  resolved="$(cd "$workspace_norm" && pwd -P)"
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
  if [[ "$(stat -c %d "$HOME_REAL")" != "$(stat -c %d "$resolved")" ]]; then
    printf 'ERROR: refusing workspace on a different filesystem from HOME: %s\n' \
      "$resolved" >&2
    exit 1
  fi
  if [[ ! -e "$resolved/.git" || ! -f "$resolved/Cargo.toml" ||
    -L "$resolved/Cargo.toml" || ! -d "$resolved/crates/allaganeye-cli" ]]; then
    printf 'ERROR: refusing non-Allaganeye workspace (missing .git/Cargo.toml/crates/allaganeye-cli): %s\n' \
      "$resolved" >&2
    exit 1
  fi
  if (( APPLY )); then
    if rm -rf -- "$resolved"; then
      printf '[wsl-gui-cleanup] removed workspace: %s\n' "$resolved"
    else
      printf 'ERROR: failed to remove workspace: %s\n' "$resolved" >&2
      had_error=1
    fi
  else
    printf '[wsl-gui-cleanup] would remove workspace: %s\n' "$resolved"
  fi
fi

if (( ! APPLY )); then
  printf '[wsl-gui-cleanup] dry-run complete; pass --apply to perform the listed actions\n'
fi
exit "$had_error"
