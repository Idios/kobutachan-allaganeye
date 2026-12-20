#!/usr/bin/env bash
# shellcheck disable=SC2016 # check() takes expressions in single quotes and evals them.
# Integration tests for scripts/wsl-gui-cleanup.sh safety contract.
#
# Runs entirely on Linux (CI ubuntu hook-test job) in an isolated temp root:
# fake Allaganeye checkout + fake HOME + fake TMPDIR. No root, X server, or
# checkpoint-specific binaries are needed.
set -euo pipefail

TEST_SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$TEST_SCRIPT_DIR/../.." && pwd)"
ORIG_SCRIPT="$PROJECT_ROOT/scripts/wsl-gui-cleanup.sh"

WORK="$(mktemp -d)"
LOCK_FILES=()
LIVE_PIDS=()

cleanup() {
  local pid
  for pid in "${LIVE_PIDS[@]:-}"; do
    [[ -n "$pid" ]] || continue
    kill -KILL "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  done
  local lock
  for lock in "${LOCK_FILES[@]:-}"; do
    if [[ -n "$lock" ]]; then
      rm -f -- "$lock" 2>/dev/null || true
    fi
  done
  if [[ -d "$WORK/e2e-stub" ]]; then
    local info xvfb_pid display
    for info in "$WORK"/e2e-stub/run-*.log.xvfb; do
      [[ -f "$info" ]] || continue
      xvfb_pid="$(sed -n 's/^pid=//p' "$info" | sed -n '1p')"
      display="$(sed -n 's/^display=//p' "$info" | sed -n '1p')"
      if [[ -n "$xvfb_pid" ]]; then
        kill -KILL "$xvfb_pid" 2>/dev/null || true
      fi
      if [[ -n "$display" && -f "/tmp/.X${display}-lock" ]] &&
        [[ "$(tr -d '[:space:]' < "/tmp/.X${display}-lock" 2>/dev/null || true)" == "$xvfb_pid" ]]; then
        rm -f -- "/tmp/.X${display}-lock" "/tmp/.X11-unix/X${display}" 2>/dev/null || true
      fi
    done
  fi
  rm -rf -- "$WORK"
}
trap cleanup EXIT

FAKE_HOME="$WORK/home"
FAKE_TMP="$WORK/tmp"
FAKE_REPO="$WORK/repo"
mkdir -p "$FAKE_HOME" "$FAKE_TMP" "$FAKE_REPO/scripts" \
  "$FAKE_REPO/allaganeye" "$FAKE_REPO/gui/src-tauri"
printf '[project]\nname = "allaganeye"\n' > "$FAKE_REPO/pyproject.toml"
cp "$ORIG_SCRIPT" "$FAKE_REPO/scripts/wsl-gui-cleanup.sh"
REPO_SCRIPT="$FAKE_REPO/scripts/wsl-gui-cleanup.sh"
cp "$PROJECT_ROOT/scripts/wsl-gui-e2e.sh" "$FAKE_REPO/scripts/wsl-gui-e2e.sh"
E2E_SCRIPT="$FAKE_REPO/scripts/wsl-gui-e2e.sh"

COPY_ROOT="$WORK/outside"
COPY_DIR="$COPY_ROOT/copy"
mkdir -p "$COPY_DIR"
cp "$ORIG_SCRIPT" "$COPY_DIR/wsl-gui-cleanup.sh"
COPY_SCRIPT="$COPY_DIR/wsl-gui-cleanup.sh"

export HOME="$FAKE_HOME"
export TMPDIR="$FAKE_TMP"

PASS=0
FAIL=0
OUT="$WORK/last-output.txt"

pass() {
  PASS=$((PASS + 1))
  printf 'PASS: %s\n' "$1"
}
fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL: %s\n' "$1" >&2
}

check() {
  if eval "$2"; then pass "$1"; else fail "$1"; fi
}

proc_starttime() {
  local pid="$1" stat rest
  local -a fields
  stat="$(<"/proc/$pid/stat")"
  rest="${stat##*)}"
  read -r -a fields <<< "$rest"
  printf '%s\n' "${fields[19]}"
}

alive() {
  local pid="$1" state
  state="$(ps -o stat= -p "$pid" 2>/dev/null || true)"
  [[ -n "$state" && "$state" != *Z* ]]
}

new_run_dir() {
  local name="$1"
  local dir="$FAKE_TMP/allaganeye-wsl-e2e.$name"
  mkdir -p "$dir"
  printf '%s\n' "$dir"
}

write_dead_runner_pids() {
  local dir="$1"
  printf 'run_id=%s\nrunner_pid=9999999\nrunner_starttime=1\n' "$dir" > "$dir/pids"
}

# ---------------------------------------------------------------------------
# 1. Stale run dir with verified-dead runner is dry-run safe then removed.
# ---------------------------------------------------------------------------
RUN="$(new_run_dir stale)"
write_dead_runner_pids "$RUN"
if bash "$REPO_SCRIPT" > "$OUT" 2>&1; then
  check "dry-run reports stale run dir" 'grep -q "$RUN" "$OUT"'
  check "dry-run keeps run dir" '[[ -d "$RUN" ]]'
else
  fail "dry-run stale exited non-zero"
fi
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "apply removes stale run dir" '[[ ! -d "$RUN" ]]'
else
  fail "apply stale exited non-zero"
fi

# ---------------------------------------------------------------------------
# 2. Run-id environment ownership kills only processes for that run.
# ---------------------------------------------------------------------------
RUN="$(new_run_dir envkill)"
write_dead_runner_pids "$RUN"
AE_E2E_RUN_ID="$RUN" sleep 30 &
OWN_PID=$!
LIVE_PIDS+=("$OWN_PID")
sleep 0.1
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "owned process killed by AE_E2E_RUN_ID" '! alive "$OWN_PID"'
  check "owned process run dir removed" '[[ ! -d "$RUN" ]]'
else
  fail "apply envkill exited non-zero"
fi
wait "$OWN_PID" 2>/dev/null || true

# ---------------------------------------------------------------------------
# 2b. TERM-ignoring owned process escalates to SIGKILL with starttime recheck.
# ---------------------------------------------------------------------------
RUN="$(new_run_dir sigkill)"
write_dead_runner_pids "$RUN"
AE_E2E_RUN_ID="$RUN" bash -c 'trap "" TERM; exec sleep 30' &
OWN_PID=$!
LIVE_PIDS+=("$OWN_PID")
sleep 0.1
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "TERM-ignoring process killed via SIGKILL escalation" '! alive "$OWN_PID"'
  check "sigkill escalation run dir removed" '[[ ! -d "$RUN" ]]'
else
  fail "apply sigkill escalation exited non-zero"
fi
wait "$OWN_PID" 2>/dev/null || true

# ---------------------------------------------------------------------------
# 3. Live run-id process with missing runner identity fails closed.
# ---------------------------------------------------------------------------
RUN="$(new_run_dir noidentity)"
mkdir -p "$RUN"
AE_E2E_RUN_ID="$RUN" sleep 30 &
OWN_PID=$!
LIVE_PIDS+=("$OWN_PID")
sleep 0.1
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "ambiguous run dir kept" '[[ -d "$RUN" ]]'
  check "ambiguous owned process not killed" 'alive "$OWN_PID"'
  check "ambiguous skip is reported" 'grep -q "fail-closed" "$OUT"'
else
  fail "ambiguous run dir apply exited non-zero"
fi
kill -KILL "$OWN_PID" 2>/dev/null || true
wait "$OWN_PID" 2>/dev/null || true
rm -rf -- "$RUN"

# Active fake runner process (cmdline contains wsl-gui-e2e.sh).
LIVE_DIR="$WORK/live-runner"
mkdir -p "$LIVE_DIR"
printf '#!/usr/bin/env bash\nsleep 60\n' > "$LIVE_DIR/wsl-gui-e2e.sh"
bash "$LIVE_DIR/wsl-gui-e2e.sh" &
RUNNER_PID=$!
LIVE_PIDS+=("$RUNNER_PID")
sleep 0.1
RUNNER_START="$(proc_starttime "$RUNNER_PID")"

# ---------------------------------------------------------------------------
# 4. Active runner (PID+starttime) skips its run dir.
# ---------------------------------------------------------------------------
RUN="$(new_run_dir active)"
printf 'run_id=%s\nrunner_pid=%s\nrunner_starttime=%s\n' \
  "$RUN" "$RUNNER_PID" "$RUNNER_START" > "$RUN/pids"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "active runner run dir kept" '[[ -d "$RUN" ]]'
  check "active runner skip reported" 'grep -q "still active" "$OUT"'
else
  fail "active runner apply exited non-zero"
fi
mkdir -p "$FAKE_REPO/gui/node_modules" "$FAKE_REPO/gui/src-tauri/target"
touch "$FAKE_REPO/gui/node_modules/a" "$FAKE_REPO/gui/src-tauri/target/a"
if bash "$REPO_SCRIPT" --apply --build-cache > "$OUT" 2>&1; then
  fail "build-cache should be blocked by active runner"
else
  check "active runner blocks build-cache" 'grep -q "refusing --build-cache" "$OUT"'
  check "active runner build-cache keeps node_modules" '[[ -e "$FAKE_REPO/gui/node_modules/a" ]]'
fi
rm -rf -- "$FAKE_REPO/gui/node_modules" "$FAKE_REPO/gui/src-tauri/target"
rm -rf -- "$RUN"

# ---------------------------------------------------------------------------
# 5. PID reuse (starttime mismatch) must not kill an unrelated process.
# ---------------------------------------------------------------------------
RUN="$(new_run_dir pidreuse)"
# The live process has wsl-gui-e2e.sh in cmdline, but a mismatched starttime.
printf 'run_id=%s\nrunner_pid=%s\nrunner_starttime=1\n' \
  "$RUN" "$RUNNER_PID" > "$RUN/pids"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "PID-reused runner not killed" 'alive "$RUNNER_PID"'
  check "stale run dir still removed" '[[ ! -d "$RUN" ]]'
else
  fail "pidreuse apply exited non-zero"
fi

# Xvfb PID reuse: cmdline contains Xvfb, starttime mismatches -> keep alive, keep lock.
bash -c 'exec -a Xvfb sleep 60' &
FAKE_XVFB_PID=$!
LIVE_PIDS+=("$FAKE_XVFB_PID")
sleep 0.1
RUN="$(new_run_dir xvfb-reuse)"
printf 'run_id=%s\nrunner_pid=9999999\nrunner_starttime=1\nxvfb_pid=%s\nxvfb_starttime=1\nxvfb_display=197\n' \
  "$RUN" "$FAKE_XVFB_PID" > "$RUN/pids"
printf '%s\n' "$FAKE_XVFB_PID" > /tmp/.X197-lock
LOCK_FILES+=("/tmp/.X197-lock")
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "reused Xvfb PID not killed" 'alive "$FAKE_XVFB_PID"'
  check "reused Xvfb lock kept" '[[ -f /tmp/.X197-lock ]]'
  check "reused Xvfb warning reported" 'grep -q "skipped Xvfb pid" "$OUT"'
else
  fail "xvfb reuse apply exited non-zero"
fi

# ---------------------------------------------------------------------------
# 6. Dead Xvfb with matching lock PID cleans lock; mismatched lock stays.
# ---------------------------------------------------------------------------
RUN="$(new_run_dir xvfb-dead)"
printf 'run_id=%s\nrunner_pid=9999999\nrunner_starttime=1\nxvfb_pid=9999999\nxvfb_starttime=1\nxvfb_display=196\n' \
  "$RUN" > "$RUN/pids"
printf '9999999\n' > /tmp/.X196-lock
LOCK_FILES+=("/tmp/.X196-lock")
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "dead Xvfb matching lock removed" '[[ ! -f /tmp/.X196-lock ]]'
else
  fail "xvfb dead apply exited non-zero"
fi

RUN="$(new_run_dir xvfb-mismatch)"
printf 'run_id=%s\nrunner_pid=9999999\nrunner_starttime=1\nxvfb_pid=9999999\nxvfb_starttime=1\nxvfb_display=195\n' \
  "$RUN" > "$RUN/pids"
printf '123456\n' > /tmp/.X195-lock
LOCK_FILES+=("/tmp/.X195-lock")
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "mismatched X lock kept" '[[ -f /tmp/.X195-lock ]]'
else
  fail "xvfb mismatch apply exited non-zero"
fi

# ---------------------------------------------------------------------------
# 7. Tampered run_id in pids must not kill an unrelated run's process.
# ---------------------------------------------------------------------------
OTHER_RUN="$FAKE_TMP/allaganeye-wsl-e2e.other"
mkdir -p "$OTHER_RUN"
AE_E2E_RUN_ID="$OTHER_RUN" sleep 30 &
OTHER_PID=$!
LIVE_PIDS+=("$OTHER_PID")
sleep 0.1
RUN="$(new_run_dir tampered)"
printf 'run_id=%s\nrunner_pid=9999999\nrunner_starttime=1\n' \
  "$OTHER_RUN" > "$RUN/pids"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "tampered run_id does not kill other run" 'alive "$OTHER_PID"'
  check "tampered run_id warning reported" 'grep -q "does not match run dir" "$OUT"'
  check "tampered run dir removed" '[[ ! -d "$RUN" ]]'
else
  fail "tampered run_id apply exited non-zero"
fi
kill -KILL "$OTHER_PID" 2>/dev/null || true
wait "$OTHER_PID" 2>/dev/null || true
rm -rf -- "$OTHER_RUN"

# ---------------------------------------------------------------------------
# 8. Dist backup restore / conflict / active-owner skip / bad name.
# ---------------------------------------------------------------------------
BACKUP="$FAKE_REPO/gui/.dist-e2e-backup.9999999.1"
mkdir -p "$BACKUP"
echo sentinel > "$BACKUP/sentinel"
if bash "$REPO_SCRIPT" > "$OUT" 2>&1; then
  check "dry-run reports restore" 'grep -q "would restore dist backup" "$OUT"'
  check "dry-run keeps backup" '[[ -d "$BACKUP" ]]'
else
  fail "backup dry-run exited non-zero"
fi
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "backup restored to gui/dist" '[[ -f "$FAKE_REPO/gui/dist/sentinel" ]]'
  check "backup dir consumed" '[[ ! -d "$BACKUP" ]]'
else
  fail "backup apply exited non-zero"
fi
rm -rf -- "$FAKE_REPO/gui/dist"

mkdir -p "$FAKE_REPO/gui/dist"
echo current > "$FAKE_REPO/gui/dist/current"
mkdir -p "$BACKUP"
echo sentinel > "$BACKUP/sentinel"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "conflicting backup left in place" '[[ -d "$BACKUP" ]]'
  check "existing gui/dist preserved" '[[ -f "$FAKE_REPO/gui/dist/current" ]]'
  check "conflict warning reported" 'grep -q "left in place" "$OUT"'
else
  fail "backup conflict apply exited non-zero"
fi
rm -rf -- "$BACKUP" "$FAKE_REPO/gui/dist"

ACTIVE_BACKUP="$FAKE_REPO/gui/.dist-e2e-backup.$RUNNER_PID.$RUNNER_START"
mkdir -p "$ACTIVE_BACKUP"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "active runner backup skipped" '[[ -d "$ACTIVE_BACKUP" ]]'
  check "active backup skip reported" 'grep -q "owns dist backup" "$OUT"'
else
  fail "active backup apply exited non-zero"
fi
rm -rf -- "$ACTIVE_BACKUP"

# Crashed E2E run: marker + backup + seam-build dist -> restore original dist.
MARKER="$FAKE_REPO/gui/.dist-e2e-active"
CRASH_BACKUP="$FAKE_REPO/gui/.dist-e2e-backup.9999999.1"
mkdir -p "$FAKE_REPO/gui/dist"
echo seam-build > "$FAKE_REPO/gui/dist/seam"
mkdir -p "$CRASH_BACKUP"
echo original > "$CRASH_BACKUP/sentinel"
printf '9999999.1\n' > "$MARKER"
if bash "$REPO_SCRIPT" > "$OUT" 2>&1; then
  check "crashed marker dry-run reports restore" 'grep -q "would restore dist backup for crashed run" "$OUT"'
  check "crashed marker dry-run keeps marker/backup" '[[ -f "$MARKER" && -d "$CRASH_BACKUP" ]]'
else
  fail "crashed marker dry-run exited non-zero"
fi
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "crashed marker restores original dist" '[[ -f "$FAKE_REPO/gui/dist/sentinel" && ! -e "$FAKE_REPO/gui/dist/seam" ]]'
  check "crashed marker removes backup and marker" '[[ ! -d "$CRASH_BACKUP" && ! -e "$MARKER" ]]'
else
  fail "crashed marker apply exited non-zero"
fi
rm -rf -- "$FAKE_REPO/gui/dist"

# Crashed E2E run with marker but no backup is ambiguous: preserve dist + marker.
mkdir -p "$FAKE_REPO/gui/dist"
echo seam-build > "$FAKE_REPO/gui/dist/seam"
printf '9999999.1\n' > "$MARKER"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "ambiguous marker keeps gui/dist" '[[ -f "$FAKE_REPO/gui/dist/seam" ]]'
  check "ambiguous marker kept" '[[ -f "$MARKER" ]]'
  check "ambiguous marker warning reported" 'grep -q "marker without backup" "$OUT"'
else
  fail "ambiguous marker apply exited non-zero"
fi
mkdir -p "$FAKE_REPO/gui/node_modules" "$FAKE_REPO/target" "$FAKE_REPO/gui/src-tauri/target"
touch "$FAKE_REPO/gui/node_modules/a" "$FAKE_REPO/target/a" "$FAKE_REPO/gui/src-tauri/target/a"
if bash "$REPO_SCRIPT" --apply --build-cache > "$OUT" 2>&1; then
  fail "--build-cache should refuse while dist ownership is unresolved"
else
  check "unresolved dist ownership blocks build-cache" 'grep -q "refusing --build-cache" "$OUT"'
  check "blocked build-cache keeps gui/dist" '[[ -f "$FAKE_REPO/gui/dist/seam" ]]'
  check "blocked build-cache keeps node_modules" '[[ -e "$FAKE_REPO/gui/node_modules/a" ]]'
  check "blocked build-cache keeps workspace target" '[[ -e "$FAKE_REPO/target/a" ]]'
  check "blocked build-cache keeps legacy target" '[[ -e "$FAKE_REPO/gui/src-tauri/target/a" ]]'
fi
rm -rf -- "$FAKE_REPO/gui/node_modules" "$FAKE_REPO/target" "$FAKE_REPO/gui/src-tauri/target" \
  "$FAKE_REPO/gui/dist" "$MARKER"

# Active runner marker must not touch dist/backup/marker.
ACTIVE_MARKER_BACKUP="$FAKE_REPO/gui/.dist-e2e-backup.$RUNNER_PID.$RUNNER_START"
mkdir -p "$FAKE_REPO/gui/dist" "$ACTIVE_MARKER_BACKUP"
echo seam-build > "$FAKE_REPO/gui/dist/seam"
echo original > "$ACTIVE_MARKER_BACKUP/sentinel"
printf '%s.%s\n' "$RUNNER_PID" "$RUNNER_START" > "$MARKER"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "active marker leaves dist intact" '[[ -f "$FAKE_REPO/gui/dist/seam" ]]'
  check "active marker leaves backup intact" '[[ -d "$ACTIVE_MARKER_BACKUP" ]]'
  check "active marker left in place" '[[ -f "$MARKER" ]]'
  check "active marker skip reported" 'grep -q "owns dist marker" "$OUT"'
else
  fail "active marker apply exited non-zero"
fi
mkdir -p "$FAKE_REPO/gui/node_modules" "$FAKE_REPO/target" "$FAKE_REPO/gui/src-tauri/target"
touch "$FAKE_REPO/gui/node_modules/a" "$FAKE_REPO/target/a" "$FAKE_REPO/gui/src-tauri/target/a"
if bash "$REPO_SCRIPT" --apply --build-cache > "$OUT" 2>&1; then
  fail "--build-cache should be blocked by active marker"
else
  check "active marker blocks build-cache" 'grep -q "refusing --build-cache" "$OUT"'
  check "blocked build-cache keeps dist" '[[ -f "$FAKE_REPO/gui/dist/seam" ]]'
  check "blocked build-cache keeps node_modules" '[[ -e "$FAKE_REPO/gui/node_modules/a" ]]'
  check "blocked build-cache keeps workspace target" '[[ -e "$FAKE_REPO/target/a" ]]'
  check "blocked build-cache keeps target" '[[ -e "$FAKE_REPO/gui/src-tauri/target/a" ]]'
fi
rm -rf -- "$FAKE_REPO/gui/node_modules" "$FAKE_REPO/target" "$FAKE_REPO/gui/src-tauri/target"
rm -rf -- "$ACTIVE_MARKER_BACKUP" "$FAKE_REPO/gui/dist" "$MARKER"

# Invalid marker content is left in place with a warning.
printf 'not-a-pair\n' > "$MARKER"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "invalid marker left in place" '[[ -f "$MARKER" ]]'
  check "invalid marker warning" 'grep -q "invalid content" "$OUT"'
else
  fail "invalid marker apply exited non-zero"
fi
rm -f -- "$MARKER"

# L4: PID+starttime matches a live non-runner process -> conservative skip for
# both marker and backup ownership (never restore/delete based on cmdline alone).
sleep 20 &
UNEXPECTED_PID=$!
sleep 0.1
UNEXPECTED_START="$(proc_starttime "$UNEXPECTED_PID")"
UNEXPECTED_BACKUP="$FAKE_REPO/gui/.dist-e2e-backup.$UNEXPECTED_PID.$UNEXPECTED_START"
mkdir -p "$FAKE_REPO/gui/dist" "$UNEXPECTED_BACKUP"
echo seam-build > "$FAKE_REPO/gui/dist/seam"
echo original > "$UNEXPECTED_BACKUP/sentinel"
printf '%s.%s\n' "$UNEXPECTED_PID" "$UNEXPECTED_START" > "$MARKER"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "unexpected-cmdline marker keeps dist" '[[ -f "$FAKE_REPO/gui/dist/seam" ]]'
  check "unexpected-cmdline marker keeps backup" '[[ -d "$UNEXPECTED_BACKUP" ]]'
  check "unexpected-cmdline marker kept" '[[ -f "$MARKER" ]]'
  check "unexpected-cmdline marker skip reported" 'grep -q "cmdline is unexpected" "$OUT"'
else
  fail "unexpected-cmdline marker apply exited non-zero"
fi
rm -rf -- "$UNEXPECTED_BACKUP" "$FAKE_REPO/gui/dist" "$MARKER"
mkdir -p "$UNEXPECTED_BACKUP"
echo original > "$UNEXPECTED_BACKUP/sentinel"
if bash "$REPO_SCRIPT" --apply > "$OUT" 2>&1; then
  check "unexpected-cmdline backup kept" '[[ -d "$UNEXPECTED_BACKUP" ]]'
  check "unexpected-cmdline backup skip reported" 'grep -q "cmdline is unexpected" "$OUT"'
else
  fail "unexpected-cmdline backup apply exited non-zero"
fi
rm -rf -- "$UNEXPECTED_BACKUP"
kill -KILL "$UNEXPECTED_PID" 2>/dev/null || true
wait "$UNEXPECTED_PID" 2>/dev/null || true

# M1: e2e runner refuses an existing dist marker before touching gui/dist.
mkdir -p "$FAKE_REPO/gui/dist"
echo sentinel > "$FAKE_REPO/gui/dist/sentinel"
printf '424242.1\n' > "$MARKER"
if bash "$E2E_SCRIPT" --skip-build > "$OUT" 2>&1; then
  fail "e2e should reject existing dist marker"
else
  check "e2e rejects existing marker" 'grep -q "another E2E run is active" "$OUT"'
  check "e2e marker preflight keeps gui/dist" '[[ -f "$FAKE_REPO/gui/dist/sentinel" ]]'
  check "e2e marker preflight preserves marker" 'grep -qx "424242.1" "$MARKER"'
fi
rm -rf -- "$FAKE_REPO/gui/dist" "$MARKER"

BAD_BACKUP="$FAKE_REPO/gui/.dist-e2e-backup.not-a-pair"
mkdir -p "$BAD_BACKUP"
if bash "$REPO_SCRIPT" > "$OUT" 2>&1; then
  check "unrecognized backup name left" '[[ -d "$BAD_BACKUP" ]]'
  check "unrecognized backup warning" 'grep -q "unrecognized dist backup" "$OUT"'
else
  fail "bad backup dry-run exited non-zero"
fi
rm -rf -- "$BAD_BACKUP"

# ---------------------------------------------------------------------------
# 9. --build-cache fails closed when script is copied outside a checkout.
# ---------------------------------------------------------------------------
mkdir -p "$COPY_ROOT/gui/dist"
echo outside > "$COPY_ROOT/gui/dist/sentinel"
if bash "$COPY_SCRIPT" --build-cache --apply > "$OUT" 2>&1; then
  fail "--build-cache outside checkout should fail"
else
  check "--build-cache outside checkout reports error" 'grep -q "requires running this script from inside" "$OUT"'
  check "--build-cache outside checkout does not delete" '[[ -f "$COPY_ROOT/gui/dist/sentinel" ]]'
fi
rm -rf -- "$COPY_ROOT/gui"

# ---------------------------------------------------------------------------
# 10. Workspace guards (using /tmp copy so REPO_ROOT is not the target).
# ---------------------------------------------------------------------------
WS="$FAKE_HOME/valid-ws"
mkdir -p "$WS/.git" "$WS/allaganeye"
printf '[project]\n' > "$WS/pyproject.toml"
if bash "$COPY_SCRIPT" --workspace "$WS" > "$OUT" 2>&1; then
  check "valid workspace dry-run keeps dir" '[[ -d "$WS" ]]'
  check "valid workspace dry-run reported" 'grep -q "would remove workspace" "$OUT"'
else
  fail "valid workspace dry-run exited non-zero"
fi
if bash "$COPY_SCRIPT" --apply --workspace "$WS" > "$OUT" 2>&1; then
  check "valid workspace removed" '[[ ! -d "$WS" ]]'
else
  fail "valid workspace apply exited non-zero"
fi

WS_LINK="$FAKE_HOME/ws-link"
mkdir -p "$WS_LINK/.git" "$WS_LINK/allaganeye"
printf '[project]\n' > "$WS_LINK/pyproject.toml"
ln -s "$WS_LINK" "$FAKE_HOME/ws-symlink"
if bash "$COPY_SCRIPT" --apply --workspace "$FAKE_HOME/ws-symlink" > "$OUT" 2>&1; then
  fail "symlink workspace should fail"
else
  check "symlink workspace rejected" 'grep -q "refusing to remove symlink workspace" "$OUT" && [[ -d "$WS_LINK" ]]'
fi
if bash "$COPY_SCRIPT" --apply --workspace "$FAKE_HOME/ws-symlink/" > "$OUT" 2>&1; then
  fail "trailing-slash symlink workspace should fail"
else
  check "trailing-slash symlink rejected" 'grep -q "refusing to remove symlink workspace" "$OUT" && [[ -d "$WS_LINK" ]]'
fi
rm -f -- "$FAKE_HOME/ws-symlink"

BAD_WS="$FAKE_HOME/not-checkout"
mkdir -p "$BAD_WS/.git"
printf '[project]\n' > "$BAD_WS/pyproject.toml"
if bash "$COPY_SCRIPT" --apply --workspace "$BAD_WS" > "$OUT" 2>&1; then
  fail "workspace missing allaganeye/ should fail"
else
  check "workspace missing allaganeye/ rejected" 'grep -q "missing .git/pyproject.toml/allaganeye" "$OUT" && [[ -d "$BAD_WS" ]]'
fi
rm -rf -- "$BAD_WS"

if bash "$COPY_SCRIPT" --apply --workspace "$FAKE_HOME" > "$OUT" 2>&1; then
  fail "HOME workspace should fail"
else
  check "HOME workspace rejected" 'grep -q "refusing to remove unsafe workspace path" "$OUT"'
fi
if bash "$COPY_SCRIPT" --apply --workspace "$WORK" > "$OUT" 2>&1; then
  fail "HOME ancestor workspace should fail"
else
  check "HOME ancestor workspace rejected" 'grep -q "refusing to remove ancestor" "$OUT"'
fi
if bash "$REPO_SCRIPT" --apply --workspace "$FAKE_REPO" > "$OUT" 2>&1; then
  fail "self repo workspace should fail"
else
  check "self repo rejected" 'grep -q "refusing to remove unsafe workspace path" "$OUT" && [[ -d "$FAKE_REPO" ]]'
fi

# ---------------------------------------------------------------------------
# 11. Build-cache removal in a valid checkout.
# ---------------------------------------------------------------------------
mkdir -p "$FAKE_REPO/gui/dist" "$FAKE_REPO/gui/node_modules" "$FAKE_REPO/target" "$FAKE_REPO/gui/src-tauri/target"
touch "$FAKE_REPO/gui/dist/a" "$FAKE_REPO/gui/node_modules/a" "$FAKE_REPO/target/a" "$FAKE_REPO/gui/src-tauri/target/a"
if bash "$REPO_SCRIPT" --apply --build-cache > "$OUT" 2>&1; then
  check "build-cache removes gui/dist" '[[ ! -e "$FAKE_REPO/gui/dist" ]]'
  check "build-cache removes node_modules" '[[ ! -e "$FAKE_REPO/gui/node_modules" ]]'
  check "build-cache removes workspace target" '[[ ! -e "$FAKE_REPO/target" ]]'
  check "build-cache removes target" '[[ ! -e "$FAKE_REPO/gui/src-tauri/target" ]]'
else
  fail "build-cache apply exited non-zero"
fi

# ---------------------------------------------------------------------------
# 12. wsl-gui-e2e.sh run-local fixture staging and inherited workflow env.
# ---------------------------------------------------------------------------
E2E_WORK="$WORK/e2e-stub"
E2E_REPO="$E2E_WORK/repo"
STUB_BIN="$E2E_WORK/bin"
mkdir -p "$E2E_REPO/scripts/e2e" "$E2E_REPO/.venv/bin" \
  "$E2E_REPO/gui/src-tauri" "$E2E_REPO/target/debug" "$E2E_REPO/gui/node_modules" \
  "$E2E_REPO/tests/fixtures" "$E2E_REPO/allaganeye" "$STUB_BIN" \
  "$E2E_WORK/outside"
printf '[project]\n' > "$E2E_REPO/pyproject.toml"
cp "$PROJECT_ROOT/scripts/wsl-gui-e2e.sh" "$E2E_REPO/scripts/wsl-gui-e2e.sh"
cp "$PROJECT_ROOT/scripts/e2e/prepare_workflow.py" \
  "$E2E_REPO/scripts/e2e/prepare_workflow.py"
printf 'dummy' > "$E2E_REPO/target/debug/allaganeye-gui"
chmod +x "$E2E_REPO/target/debug/allaganeye-gui"
printf 'dummy' > "$E2E_REPO/tests/fixtures/smoke_3s.mp4"
printf 'real-fixture' > "$E2E_WORK/outside/video.mp4"

cat > "$E2E_REPO/.venv/bin/python3" <<'PY' || true
#!/usr/bin/env bash
if [[ "${1:-}" == "-c" ]]; then
  exit 0
fi
video=""
while (( $# > 0 )); do
  if [[ "$1" == "--video" ]]; then
    shift
    video="${1:-}"
  fi
  shift || true
done
if [[ -n "$video" ]]; then
  exists=0
  if [[ -f "$video" ]]; then exists=1; fi
  printf '%s exists=%s\n' "$video" "$exists" > "$E2E_TEST_LOG.prepare_video"
fi
exit 0
PY
chmod +x "$E2E_REPO/.venv/bin/python3"
cat > "$STUB_BIN/node" <<'SH' || true
#!/usr/bin/env bash
if [[ "${1:-}" == "-p" ]]; then
  printf '22\n'
  exit 0
fi
printf 'workflow=%s\nworkflow_dir=%s\nfixture=%s\npython3=%s\n' \
  "${AE_E2E_WORKFLOW-__unset__}" \
  "${AE_E2E_WORKFLOW_DIR-__unset__}" \
  "${AE_E2E_FIXTURE-__unset__}" \
  "$(command -v python3 2>/dev/null || printf '__missing__')" > "$E2E_TEST_LOG.node_env"
exit 0
SH
cat > "$STUB_BIN/ffprobe" <<'SH' || true
#!/usr/bin/env bash
printf '160,90\n'
exit 0
SH
cat > "$STUB_BIN/xdpyinfo" <<'SH' || true
#!/usr/bin/env bash
display="${2#:}"
lock="/tmp/.X${display}-lock"
[[ -f "$lock" ]] || exit 1
pid="$(tr -d '[:space:]' < "$lock")"
kill -0 "$pid" 2>/dev/null
SH
cat > "$STUB_BIN/Xvfb" <<'SH' || true
#!/usr/bin/env bash
display="${1#:}"
printf 'pid=%s\ndisplay=%s\n' "$$" "$display" > "$E2E_TEST_LOG.xvfb"
printf '%s\n' "$$" > "/tmp/.X${display}-lock"
cleanup_x() {
  rm -f -- "/tmp/.X${display}-lock" "/tmp/.X11-unix/X${display}" 2>/dev/null || true
  exit 0
}
trap cleanup_x TERM INT
while :; do
  sleep 1
done
SH
for cmd in npm cargo tauri-driver WebKitWebDriver; do
  printf '#!/usr/bin/env bash\nexit 0\n' > "$STUB_BIN/$cmd"
done
chmod +x "$STUB_BIN"/*

E2E_TEST_LOG="$E2E_WORK/run-workflow.log"
if PATH="$STUB_BIN:$PATH" E2E_TEST_LOG="$E2E_TEST_LOG" \
  AE_E2E_WORKFLOW=0 AE_E2E_WORKFLOW_DIR="$E2E_WORK/outside/stale" \
  bash "$E2E_REPO/scripts/wsl-gui-e2e.sh" --workflow \
  --fixture "$E2E_WORK/outside/video.mp4" --skip-build > "$OUT" 2>&1; then
  check "workflow stages fixture inside RUN_DIR" \
    'grep -q "^$FAKE_TMP/allaganeye-wsl-e2e\..*/video\.mp4 exists=1$" "$E2E_TEST_LOG.prepare_video"'
  check "workflow sets AE_E2E_WORKFLOW=1" 'grep -qx "workflow=1" "$E2E_TEST_LOG.node_env"'
  check "workflow sets AE_E2E_WORKFLOW_DIR inside RUN_DIR" \
    'grep -q "^workflow_dir=$FAKE_TMP/allaganeye-wsl-e2e\..*/workflow$" "$E2E_TEST_LOG.node_env"'
  check "workflow passes staged fixture to node" \
    'grep -q "^fixture=$FAKE_TMP/allaganeye-wsl-e2e\..*/video\.mp4$" "$E2E_TEST_LOG.node_env"'
  check "workflow leaves source fixture directory untouched" \
    '[[ ! -e "$E2E_WORK/outside/video_allaganeye" ]]'
else
  fail "e2e workflow stub exited non-zero"
fi

E2E_TEST_LOG="$E2E_WORK/run-smoke.log"
if PATH="$STUB_BIN:$PATH" E2E_TEST_LOG="$E2E_TEST_LOG" \
  AE_E2E_WORKFLOW=1 AE_E2E_WORKFLOW_DIR="$E2E_WORK/outside/inherited" \
  bash "$E2E_REPO/scripts/wsl-gui-e2e.sh" --skip-build > "$OUT" 2>&1; then
  check "smoke mode clears inherited AE_E2E_WORKFLOW" \
    'grep -qx "workflow=__unset__" "$E2E_TEST_LOG.node_env"'
  check "smoke mode clears inherited AE_E2E_WORKFLOW_DIR" \
    'grep -qx "workflow_dir=__unset__" "$E2E_TEST_LOG.node_env"'
else
  fail "e2e smoke stub exited non-zero"
fi

# ---------------------------------------------------------------------------
# 13. wsl-gui-e2e.sh resolves .venv from main repo when run in a git worktree.
# ---------------------------------------------------------------------------
WT_MAIN="$E2E_WORK/wt main"
WT_LINKED="$E2E_WORK/wt linked"
mkdir -p "$WT_MAIN/scripts/e2e" "$WT_MAIN/.venv/bin" \
  "$WT_MAIN/gui/src-tauri" "$WT_MAIN/target/debug" "$WT_MAIN/gui/node_modules" \
  "$WT_MAIN/tests/fixtures" "$WT_MAIN/allaganeye"
printf '[project]\n' > "$WT_MAIN/pyproject.toml"
cp "$PROJECT_ROOT/scripts/wsl-gui-e2e.sh" "$WT_MAIN/scripts/wsl-gui-e2e.sh"
cp "$PROJECT_ROOT/scripts/e2e/prepare_workflow.py" \
  "$WT_MAIN/scripts/e2e/prepare_workflow.py"
printf 'dummy' > "$WT_MAIN/tests/fixtures/smoke_3s.mp4"
cp "$E2E_REPO/.venv/bin/python3" "$WT_MAIN/.venv/bin/python3"
chmod +x "$WT_MAIN/.venv/bin/python3"

git -C "$WT_MAIN" init -q
git -C "$WT_MAIN" config user.email "test@example.com"
git -C "$WT_MAIN" config user.name "Test"
git -C "$WT_MAIN" add pyproject.toml scripts/wsl-gui-e2e.sh \
  scripts/e2e/prepare_workflow.py tests/fixtures/smoke_3s.mp4
git -C "$WT_MAIN" commit -q -m "init"
git -C "$WT_MAIN" worktree add -q -b wt-branch "$WT_LINKED"
mkdir -p "$WT_LINKED/allaganeye" "$WT_LINKED/gui/src-tauri" "$WT_LINKED/target/debug" \
  "$WT_LINKED/gui/node_modules"
printf 'dummy' > "$WT_LINKED/target/debug/allaganeye-gui"
chmod +x "$WT_LINKED/target/debug/allaganeye-gui"

# shellcheck disable=SC2034 # referenced inside eval'd check() expressions below.
WT_MAIN_REAL="$(cd -- "$WT_MAIN" && pwd -P)"
# shellcheck disable=SC2034 # referenced inside eval'd check() expressions below.
WT_LINKED_REAL="$(cd -- "$WT_LINKED" && pwd -P)"

# 13a: worktree falls back to main repo .venv even with spaces & bogus GIT_DIR.
E2E_TEST_LOG="$E2E_WORK/run-worktree.log"
if PATH="$STUB_BIN:$PATH" E2E_TEST_LOG="$E2E_TEST_LOG" \
  GIT_DIR="$E2E_WORK/nonexistent.git" GIT_COMMON_DIR="$E2E_WORK/nonexistent.git" \
  bash "$WT_LINKED/scripts/wsl-gui-e2e.sh" --workflow \
  --fixture "$E2E_WORK/outside/video.mp4" --skip-build > "$OUT" 2>&1; then
  check "worktree resolves main repo .venv for workflow" \
    'grep -qx "workflow=1" "$E2E_TEST_LOG.node_env"'
  check "worktree puts main repo .venv/bin/python3 first on PATH" \
    'grep -qxF "python3=$WT_MAIN_REAL/.venv/bin/python3" "$E2E_TEST_LOG.node_env"'
  check "worktree does not require local .venv" \
    '[[ ! -e "$WT_LINKED/.venv" ]]'
else
  fail "worktree e2e workflow stub exited non-zero: $(cat "$OUT")"
fi

# 13b: worktree-local .venv takes precedence over main repo .venv.
mkdir -p "$WT_LINKED/.venv/bin"
cp "$E2E_REPO/.venv/bin/python3" "$WT_LINKED/.venv/bin/python3"
chmod +x "$WT_LINKED/.venv/bin/python3"
E2E_TEST_LOG="$E2E_WORK/run-worktree-local.log"
if PATH="$STUB_BIN:$PATH" E2E_TEST_LOG="$E2E_TEST_LOG" \
  bash "$WT_LINKED/scripts/wsl-gui-e2e.sh" --workflow \
  --fixture "$E2E_WORK/outside/video.mp4" --skip-build > "$OUT" 2>&1; then
  check "worktree local .venv overrides main repo .venv" \
    'grep -qxF "python3=$WT_LINKED_REAL/.venv/bin/python3" "$E2E_TEST_LOG.node_env"'
else
  fail "worktree-local e2e workflow stub exited non-zero: $(cat "$OUT")"
fi
rm -rf -- "$WT_LINKED/.venv"

# 13c: non-git subdir inside a git repo does NOT inherit parent repo's .venv.
NESTED_NONGIT="$WT_MAIN/nested-copy"
mkdir -p "$NESTED_NONGIT/scripts/e2e" "$NESTED_NONGIT/allaganeye" \
  "$NESTED_NONGIT/gui/src-tauri" "$NESTED_NONGIT/target/debug" "$NESTED_NONGIT/gui/node_modules"
printf '[project]\n' > "$NESTED_NONGIT/pyproject.toml"
cp "$PROJECT_ROOT/scripts/wsl-gui-e2e.sh" "$NESTED_NONGIT/scripts/wsl-gui-e2e.sh"
if PATH="$STUB_BIN:$PATH" \
  bash "$NESTED_NONGIT/scripts/wsl-gui-e2e.sh" --workflow --skip-build > "$OUT" 2>&1; then
  fail "non-git copy under git repo should not inherit parent .venv"
else
  check "non-git copy rejects missing local .venv instead of walking up" \
    'grep -q "ERROR: --workflow requires .*nested-copy/.venv/bin/python3" "$OUT"'
fi

for pid in "${LIVE_PIDS[@]:-}"; do
  [[ -n "$pid" ]] || continue
  kill -KILL "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
done

printf 'wsl-gui-cleanup tests: %d passed, %d failed\n' "$PASS" "$FAIL"
if (( FAIL > 0 )); then
  exit 1
fi
