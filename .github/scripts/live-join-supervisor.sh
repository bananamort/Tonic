#!/usr/bin/env bash
# Opt-in live 2-instance supervisor + soak harness.
#
# Runs inside the Ubuntu 24.04 container after `fetch-apk`. It starts one
# authenticated alpha worker (cookie_env=ROBLOX_COOKIE, pixel-8) and one
# unauthenticated guest beta worker (galaxy-s23) through `tonic-supervisor`,
# both sharing the single read-only APK + --lib-dir but with isolated profile
# directories, locks, flags, logs, and control sockets. While they run it
# asserts distinct PIDs/profiles/locks and zero secret leaks, lets alpha finish
# its `--run` soak, stops the supervisor cleanly, verifies alpha's redacted log
# joined place PLACE_ID, and prints sanitized [tuning]/[boot]/[perf] lines plus
# alpha engine-log lifecycle/error diagnostics on pass and failure.
set -euo pipefail
umask 077

log() { printf '[live-supervisor] %s\n' "$*"; }
die() { printf '[live-supervisor] ERROR: %s\n' "$*" >&2; exit 1; }

APK_PATH="${APK_PATH:-}"
LIB_DIR="${LIB_DIR:-}"
PLACE_ID="${PLACE_ID:-}"
RUN_SECONDS="${RUN_SECONDS:-120}"
GRAPHICS_MODE="${GRAPHICS_MODE:-minimal}"

[ -n "$APK_PATH" ] || die "APK_PATH is required"
[ -n "$LIB_DIR" ] || die "LIB_DIR is required"
[ -n "$PLACE_ID" ] || die "PLACE_ID is required"
[[ "$PLACE_ID" =~ ^[0-9]+$ ]] || die "PLACE_ID must be numeric"
[[ "$RUN_SECONDS" =~ ^[0-9]+$ ]] || die "RUN_SECONDS must be a whole number"
[ "$RUN_SECONDS" -gt 0 ] || die "RUN_SECONDS must be positive"
case "$GRAPHICS_MODE" in
  minimal|cpu-render) ;;
  *) die "GRAPHICS_MODE must be minimal or cpu-render" ;;
esac

JOIN_URL="${JOIN_URL:-}"
if [ -z "$JOIN_URL" ]; then
  if [ -n "${JOIN_URL_INPUT:-}" ]; then
    JOIN_URL="$JOIN_URL_INPUT"
  else
    JOIN_URL="roblox://experiences/start?placeId=${PLACE_ID}"
  fi
fi

[ -n "${ROBLOX_COOKIE:-}" ] || die "ROBLOX_COOKIE is required for alpha"
command -v jq >/dev/null 2>&1 || die "jq is required in the live container"

PERF_THREADS_LC=$(printf '%s' "${PERF_THREADS:-true}" | tr 'A-Z' 'a-z')
HOST_LIBC_LC=$(printf '%s' "${HOST_LIBC:-false}" | tr 'A-Z' 'a-z')
[ "$PERF_THREADS_LC" = "true" ] || PERF_THREADS_LC="false"
[ "$HOST_LIBC_LC" = "true" ] || HOST_LIBC_LC="false"

ROBLOX_COOKIE_TRIM=$(printf '%s' "${ROBLOX_COOKIE:-}" | tr -d '\r\n')
ORIG_COOKIE="${ROBLOX_COOKIE_ORIG:-}"
ORIG_COOKIE_TRIM=$(printf '%s' "$ORIG_COOKIE" | tr -d '\r\n')
unset ROBLOX_COOKIE_ORIG
TMP_DIR=$(mktemp -d /tmp/tonic-supervisor.XXXXXX)
STATE_DIR="$TMP_DIR/state"
SECRET_FILE="$TMP_DIR/.secret-patterns"
mkdir -p "$STATE_DIR"
: > "$SECRET_FILE"
chmod 600 "$SECRET_FILE"
for value in "${ROBLOX_COOKIE:-}" "$ROBLOX_COOKIE_TRIM" "$ORIG_COOKIE" "$ORIG_COOKIE_TRIM" "${TONIC_PROXY:-}"; do
  if [ -n "$value" ]; then
    printf '%s\n' "$value" >> "$SECRET_FILE"
  fi
done
[ -s "$SECRET_FILE" ] || die "no secret redaction patterns were initialized"

redact_line() {
  local line="$1"
  local secret
  for secret in "${ROBLOX_COOKIE:-}" "$ROBLOX_COOKIE_TRIM" "$ORIG_COOKIE" "$ORIG_COOKIE_TRIM" "${TONIC_PROXY:-}"; do
    if [ -n "$secret" ]; then
      line="${line//"$secret"/[REDACTED]}"
    fi
  done
  printf '%s\n' "$line"
}

redact_stream() {
  local line
  while IFS= read -r line || [ -n "$line" ]; do
    redact_line "$line"
  done
}

ROOT="${TONIC_SUPERVISOR_ROOT:-/tmp/tonic-supervisor-root}"
MANIFEST=/tmp/tonic-supervisor-manifest.json
SUP_LOG=/tmp/tonic-supervisor.log
RUNTIME_BIN="$PWD/target/debug/tonic-runtime"
SUPERVISOR_BIN="$PWD/target/debug/tonic-supervisor"
SUPERVISOR_PID=""

cleanup() {
  local status=$?
  trap - EXIT
  if [ -n "${SUPERVISOR_PID:-}" ] && kill -0 "$SUPERVISOR_PID" 2>/dev/null; then
    if [ -x "${SUPERVISOR_BIN:-}" ] && [ -S "$ROOT/supervisor.sock" ]; then
      "$SUPERVISOR_BIN" --root "$ROOT" stop --json --stop-timeout-ms 15000 >/dev/null 2>&1 || true
    fi
    for _ in $(seq 1 50); do
      kill -0 "$SUPERVISOR_PID" 2>/dev/null || break
      sleep 0.2
    done
    if kill -0 "$SUPERVISOR_PID" 2>/dev/null; then
      kill "$SUPERVISOR_PID" 2>/dev/null || true
    fi
    wait "$SUPERVISOR_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP_DIR"
  exit "$status"
}
trap cleanup EXIT

check_no_secret() {
  local label="$1"
  shift
  local file
  for file in "$@"; do
    [ -f "$file" ] || continue
    if grep -Fq -f "$SECRET_FILE" -- "$file" 2>/dev/null; then
      die "secret leak detected in ${label}: ${file}"
    fi
  done
}

proc_has_arg() {
  local pid="$1"
  local wanted="$2"
  tr '\0' '\n' < "/proc/$pid/cmdline" | grep -Fx -- "$wanted" >/dev/null
}

proc_env_has() {
  local pid="$1"
  local wanted="$2"
  tr '\0' '\n' < "/proc/$pid/environ" | grep -F -- "$wanted" >/dev/null
}

print_log_tail() {
  local file="$1"
  local lines="${2:-80}"
  [ -f "$file" ] || return 0
  tail -n "$lines" "$file" | redact_stream >&2 || true
}

print_log_head() {
  local file="$1"
  local lines="${2:-120}"
  [ -f "$file" ] || return 0
  head -n "$lines" "$file" | redact_stream >&2 || true
}

LIFECYCLE_FINGERPRINT='Forcing finalize|RenderView destroyed|~UgcExperienceController|~SurfaceController|stepDataModelJob: No DM yet|Bind workspace now|getFlags: success|onFlagsFailed|startLuaApp_|startApp|StartGame|SurfaceController::'
ENGINE_DISCONNECT_ERROR='Disconnection Notification|Client:Disconnect|Error|HttpTraceError|Could not resolve|status:(4[0-9]{2}|5[0-9]{2})|Timedout'
SENSITIVE_ENGINE_LINE='cookie|ROBLOSECURITY|token|userId|username|displayName'
ENGINE_HARMLESS_SPAM='failed to create shader|\[FLog::FMOD\]|FMOD initialization failed'
ENGINE_LOG_LINE_CAP=80

dump_alpha_engine_log_matches() {
  local pattern="$1"
  local empty_message="$2"
  local exclude_pattern="${3:-a^}"
  local found=0
  local f line
  while IFS= read -r line; do
    [ "$found" -lt "$ENGINE_LOG_LINE_CAP" ] || break
    [ -n "$line" ] || continue
    redact_line "$line" >&2
    found=$((found + 1))
  done < <(
    for f in "$ROOT/alpha/data/files/appData/logs"/*.log; do
      [ -f "$f" ] || continue
      grep -E "$pattern" "$f" 2>/dev/null || true
    done | grep -viE "$SENSITIVE_ENGINE_LINE" | grep -viE "$exclude_pattern" || true
  )
  if [ "$found" -eq 0 ]; then
    echo "$empty_message" >&2
  fi
}

dump_alpha_lifecycle_log() {
  echo "[live-supervisor] alpha engine lifecycle fingerprint (redacted, max ${ENGINE_LOG_LINE_CAP} lines):" >&2
  dump_alpha_engine_log_matches "$LIFECYCLE_FINGERPRINT" \
    "[live-supervisor] alpha engine logs contained no lifecycle fingerprint lines"
}

dump_alpha_kick_log() {
  echo "[live-supervisor] alpha engine disconnect/error lines (redacted, max ${ENGINE_LOG_LINE_CAP} lines):" >&2
  dump_alpha_engine_log_matches \
    "${ENGINE_DISCONNECT_ERROR}|${LIFECYCLE_FINGERPRINT}" \
    "[live-supervisor] alpha engine logs contained no disconnect/error lines" \
    "$ENGINE_HARMLESS_SPAM"
}

print_alpha_failure_diagnostics() {
  print_log_head "$ALPHA_LOG" 120
  print_log_tail "$ALPHA_LOG" 120
  dump_alpha_lifecycle_log
  dump_alpha_kick_log
}

echo "[live-supervisor] arch=${LIVE_JOIN_ARCH:-unknown} pagesize=$(getconf PAGESIZE)"
log "building tonic-runtime and tonic-supervisor (--locked)"
cargo build -q --locked -p tonic-runtime -p tonic-supervisor
[ -x "$RUNTIME_BIN" ] || die "missing runtime binary at $RUNTIME_BIN"
[ -x "$SUPERVISOR_BIN" ] || die "missing supervisor binary at $SUPERVISOR_BIN"

rm -rf "$ROOT"
install -d -m 700 "$ROOT"
ROOT=$(readlink -f "$ROOT")
rm -f "$MANIFEST" "$SUP_LOG"
: > "$SUP_LOG"
chmod 600 "$SUP_LOG"

WORKER_ARGS=(
  --apk "$APK_PATH"
  --lib-dir "$LIB_DIR"
  --graphics-mode "$GRAPHICS_MODE"
  --fps 5
  --report-unimplemented
)
if [ "$HOST_LIBC_LC" = "true" ]; then
  WORKER_ARGS+=(--host-libc)
fi
if [ -n "${LLVMPIPE_THREADS_INPUT:-}" ]; then
  WORKER_ARGS+=(--llvmpipe-threads "$LLVMPIPE_THREADS_INPUT")
fi
if [ -n "${MALLOC_ARENA_MAX_INPUT:-}" ]; then
  WORKER_ARGS+=(--malloc-arena-max "$MALLOC_ARENA_MAX_INPUT")
fi
if [ -n "${SKIP_DRAWS_INPUT:-}" ]; then
  WORKER_ARGS+=(--skip-draws "$SKIP_DRAWS_INPUT")
fi

ALPHA_ARGS=(
  --join-url "$JOIN_URL"
  --metrics-interval 30
  --run "$RUN_SECONDS"
)
BETA_ARGS=(
  --join-url "$JOIN_URL"
  --metrics-interval 30
  --run "$((RUN_SECONDS + 120))"
)
if [ "$PERF_THREADS_LC" = "true" ]; then
  ALPHA_ARGS+=(--perf-threads)
  BETA_ARGS+=(--perf-threads)
fi

WORKER_ARGS_JSON=$(jq -n --args '$ARGS.positional' -- "${WORKER_ARGS[@]}")
ALPHA_ARGS_JSON=$(jq -n --args '$ARGS.positional' -- "${ALPHA_ARGS[@]}")
BETA_ARGS_JSON=$(jq -n --args '$ARGS.positional' -- "${BETA_ARGS[@]}")

jq -n \
  --arg root "$ROOT" \
  --arg program "$RUNTIME_BIN" \
  --argjson worker_args "$WORKER_ARGS_JSON" \
  --argjson alpha_args "$ALPHA_ARGS_JSON" \
  --argjson beta_args "$BETA_ARGS_JSON" '
  {
    root: $root,
    worker: { program: $program, args: $worker_args },
    instances: [
      {
        name: "alpha",
        args: $alpha_args,
        cookie_env: "ROBLOX_COOKIE",
        device_profile: "pixel-8",
        restart: "never",
        backoff_ms: 250,
        max_backoff_ms: 10000,
        flags: {}
      },
      {
        name: "beta",
        args: $beta_args,
        device_profile: "galaxy-s23",
        restart: "never",
        backoff_ms: 250,
        max_backoff_ms: 10000,
        flags: {}
      }
    ]
  }' > "$MANIFEST"
chmod 600 "$MANIFEST"
check_no_secret "manifest" "$MANIFEST"

if ! "$SUPERVISOR_BIN" --root "$ROOT" validate --config "$MANIFEST" \
  > "$STATE_DIR/validate.out" 2>&1; then
  redact_stream < "$STATE_DIR/validate.out" >&2 || true
  die "supervisor manifest validation failed"
fi

log "manifest: alpha(cookie_env=ROBLOX_COOKIE device_profile=pixel-8 join=place:${PLACE_ID}) beta(guest device_profile=galaxy-s23) shared_apk=1 shared_lib_dir=1 run_seconds=${RUN_SECONDS} perf_threads=${PERF_THREADS_LC} skip_draws=${SKIP_DRAWS_INPUT:-default}"
"$SUPERVISOR_BIN" --root "$ROOT" run --config "$MANIFEST" --stop-timeout-ms 15000 > "$SUP_LOG" 2>&1 &
SUPERVISOR_PID=$!
log "supervisor started pid=${SUPERVISOR_PID} root=${ROOT}"

query_running() {
  local tag="$1"
  "$SUPERVISOR_BIN" --root "$ROOT" list --json \
    > "$STATE_DIR/list-$tag.json" 2> "$STATE_DIR/list-$tag.err" || return 1
  "$SUPERVISOR_BIN" --root "$ROOT" status alpha --json \
    > "$STATE_DIR/status-alpha-$tag.json" 2>/dev/null || return 1
  "$SUPERVISOR_BIN" --root "$ROOT" status beta --json \
    > "$STATE_DIR/status-beta-$tag.json" 2>/dev/null || return 1
  jq -e '
    .status == "list" and
    (.instances | length) == 2 and
    ([.instances[].name] | sort) == ["alpha", "beta"] and
    all(.instances[];
      .state == "running" and .desired_running == true and
      .restarts == 0 and (.pid | type) == "number"
    ) and
    ([.instances[].pid] | unique | length) == 2 and
    ([.instances[].device_profile] | unique | length) == 2 and
    ([.instances[] | select(.name == "alpha")][0] | .device_profile == "pixel-8") and
    ([.instances[] | select(.name == "beta")][0] | .device_profile == "galaxy-s23")
  ' "$STATE_DIR/list-$tag.json" >/dev/null 2>&1 || return 1
  jq -e --arg name alpha --arg profile pixel-8 '
    .status == "status" and .instance.name == $name and
    .instance.state == "running" and .instance.device_profile == $profile and
    .instance.restarts == 0 and
    (.worker != null) and .worker.status == "status" and
    (.worker.pid | type) == "number" and .worker.pid == .instance.pid and
    (.worker.mode | type) == "string"
  ' "$STATE_DIR/status-alpha-$tag.json" >/dev/null 2>&1 || return 1
  jq -e --arg name beta --arg profile galaxy-s23 '
    .status == "status" and .instance.name == $name and
    .instance.state == "running" and .instance.device_profile == $profile and
    .instance.restarts == 0 and
    (.worker != null) and .worker.status == "status" and
    (.worker.pid | type) == "number" and .worker.pid == .instance.pid and
    (.worker.mode | type) == "string"
  ' "$STATE_DIR/status-beta-$tag.json" >/dev/null 2>&1 || return 1
  local alpha_pid beta_pid
  alpha_pid=$(jq -r '.instances[] | select(.name == "alpha") | .pid' "$STATE_DIR/list-$tag.json")
  beta_pid=$(jq -r '.instances[] | select(.name == "beta") | .pid' "$STATE_DIR/list-$tag.json")
  [ "$alpha_pid" != "$beta_pid" ] || return 1
  return 0
}

assert_runtime_isolation() {
  local tag="$1"
  local alpha_pid beta_pid
  alpha_pid=$(jq -r '.instances[] | select(.name == "alpha") | .pid' "$STATE_DIR/list-$tag.json")
  beta_pid=$(jq -r '.instances[] | select(.name == "beta") | .pid' "$STATE_DIR/list-$tag.json")
  [ -n "$alpha_pid" ] && [ -n "$beta_pid" ] || die "missing instance PIDs"
  [ "$alpha_pid" != "$beta_pid" ] || die "alpha and beta share a PID"

  [ -f "$ROOT/alpha/.lock" ] || die "missing alpha .lock"
  [ -f "$ROOT/beta/.lock" ] || die "missing beta .lock"
  [ "$(stat -c '%d:%i' "$ROOT/alpha/.lock")" != "$(stat -c '%d:%i' "$ROOT/beta/.lock")" ] \
    || die "alpha and beta .lock files collide"
  [ -S "$ROOT/alpha/control.sock" ] || die "missing alpha control.sock"
  [ -S "$ROOT/beta/control.sock" ] || die "missing beta control.sock"
  [ "$(readlink -f "$ROOT/alpha")" != "$(readlink -f "$ROOT/beta")" ] \
    || die "alpha and beta profiles share a directory"

  if grep -Eq 'is already in use|spawn failed|state=failed|restart attempt=' \
    "$ROOT/alpha/worker.log" "$ROOT/beta/worker.log"; then
    die "lock collision, spawn failure, or restart detected in worker logs"
  fi

  proc_has_arg "$alpha_pid" '--cookie-env' || die "alpha missing --cookie-env"
  proc_has_arg "$alpha_pid" 'ROBLOX_COOKIE' || die "alpha missing ROBLOX_COOKIE arg"
  proc_env_has "$alpha_pid" 'ROBLOX_COOKIE=' || die "alpha missing ROBLOX_COOKIE env"
  if proc_has_arg "$beta_pid" '--cookie-env'; then
    die "beta unexpectedly received --cookie-env"
  fi
  if proc_env_has "$beta_pid" 'ROBLOX_COOKIE='; then
    die "beta unexpectedly inherited ROBLOX_COOKIE"
  fi
  if proc_env_has "$beta_pid" 'ROBLOX_COOKIE_ORIG='; then
    die "beta unexpectedly inherited ROBLOX_COOKIE_ORIG"
  fi
  proc_has_arg "$alpha_pid" "$APK_PATH" || die "alpha missing shared --apk"
  proc_has_arg "$beta_pid" "$APK_PATH" || die "beta missing shared --apk"
  proc_has_arg "$alpha_pid" "$LIB_DIR" || die "alpha missing shared --lib-dir"
  proc_has_arg "$beta_pid" "$LIB_DIR" || die "beta missing shared --lib-dir"
  proc_has_arg "$alpha_pid" "$ROOT/alpha/control.sock" \
    || die "alpha missing isolated control socket arg"
  proc_has_arg "$beta_pid" "$ROOT/beta/control.sock" \
    || die "beta missing isolated control socket arg"

  check_no_secret "worker logs" "$ROOT/alpha/worker.log" "$ROOT/beta/worker.log"
  check_no_secret "supervisor log" "$SUP_LOG"
  check_no_secret "supervisor IPC JSON" "$STATE_DIR"/*.json
  check_no_secret "manifest" "$MANIFEST"

  log "running[${tag}]: alpha pid=${alpha_pid} profile=pixel-8 beta pid=${beta_pid} profile=galaxy-s23 restarts=0 locks=distinct sockets=distinct secrets=clean"
}

BOOT_DEADLINE=$(($(date +%s) + 120))
READY=0
while [ "$(date +%s)" -le "$BOOT_DEADLINE" ]; do
  if ! kill -0 "$SUPERVISOR_PID" 2>/dev/null; then
    print_log_tail "$SUP_LOG" 120
    die "supervisor exited before both workers became ready"
  fi
  if query_running initial; then
    READY=1
    break
  fi
  sleep 2
done
if [ "$READY" -ne 1 ]; then
  print_log_tail "$SUP_LOG" 120
  die "both workers did not become running within 120s"
fi
assert_runtime_isolation initial
ALPHA_PID=$(jq -r '.instances[] | select(.name == "alpha") | .pid' "$STATE_DIR/list-initial.json")
BETA_PID=$(jq -r '.instances[] | select(.name == "beta") | .pid' "$STATE_DIR/list-initial.json")

SOAK_START=$(date +%s)
SOAK_DEADLINE=$((SOAK_START + RUN_SECONDS + 120))
LOOP_COUNT=0
MISS_COUNT=0
while :; do
  NOW=$(date +%s)
  TAG=$(printf '%03d' "$((NOW - SOAK_START))")
  RUNNING_OK=0
  if query_running "$TAG"; then
    RUNNING_OK=1
  else
    sleep 2
    if query_running "$TAG"; then
      RUNNING_OK=1
    fi
  fi
  if [ "$RUNNING_OK" -eq 1 ]; then
    MISS_COUNT=0
    CURRENT_ALPHA=$(jq -r '.instances[] | select(.name == "alpha") | .pid' "$STATE_DIR/list-$TAG.json")
    CURRENT_BETA=$(jq -r '.instances[] | select(.name == "beta") | .pid' "$STATE_DIR/list-$TAG.json")
    [ "$CURRENT_ALPHA" = "$ALPHA_PID" ] || die "alpha PID changed during soak"
    [ "$CURRENT_BETA" = "$BETA_PID" ] || die "beta PID changed during soak"
    if [ "$LOOP_COUNT" -eq 0 ] || [ $((LOOP_COUNT % 4)) -eq 0 ]; then
      log "soak[${TAG}s]: alpha pid=${ALPHA_PID} running beta pid=${BETA_PID} running"
    fi
    LOOP_COUNT=$((LOOP_COUNT + 1))
  else
    # Distinguish a finished alpha soak from a worker/status failure.
    sleep 1
    if "$SUPERVISOR_BIN" --root "$ROOT" list --json \
      > "$STATE_DIR/list-end.json" 2>/dev/null; then
      ALPHA_STATE=$(jq -r '.instances[] | select(.name == "alpha") | .state // empty' \
        "$STATE_DIR/list-end.json")
      BETA_STATE=$(jq -r '.instances[] | select(.name == "beta") | .state // empty' \
        "$STATE_DIR/list-end.json")
      if [ "$ALPHA_STATE" = "stopped" ] && [ "$BETA_STATE" = "running" ]; then
        MISS_COUNT=0
        log "alpha soak finished: alpha_state=${ALPHA_STATE} beta_state=${BETA_STATE} elapsed=$((NOW - SOAK_START))s"
        break
      fi
      if [ "$ALPHA_STATE" != "running" ] || [ "$BETA_STATE" != "running" ]; then
        die "workers exited or failed unexpectedly during soak (alpha=${ALPHA_STATE:-unknown} beta=${BETA_STATE:-unknown})"
      fi
      CURRENT_ALPHA=$(jq -r '.instances[] | select(.name == "alpha") | .pid' "$STATE_DIR/list-end.json")
      CURRENT_BETA=$(jq -r '.instances[] | select(.name == "beta") | .pid' "$STATE_DIR/list-end.json")
      [ "$CURRENT_ALPHA" = "$ALPHA_PID" ] || die "alpha PID changed during soak"
      [ "$CURRENT_BETA" = "$BETA_PID" ] || die "beta PID changed during soak"
      MISS_COUNT=$((MISS_COUNT + 1))
      if [ "$MISS_COUNT" -gt 3 ]; then
        die "soak IPC query failed ${MISS_COUNT} consecutive times while workers report running (alpha=${ALPHA_STATE} beta=${BETA_STATE})"
      fi
      log "warning: soak[${TAG}s] IPC query failed transiently (miss=${MISS_COUNT}/3) while both workers report running; continuing"
    else
      die "could not query supervisor during soak"
    fi
  fi
  if [ "$NOW" -ge "$SOAK_DEADLINE" ]; then
    log "soak wait reached ${RUN_SECONDS}s plus boot slack; stopping cleanly"
    break
  fi
  sleep 15
done

log "stopping supervisor cleanly via tonic-supervisor stop"
STOP_STATUS=0
"$SUPERVISOR_BIN" --root "$ROOT" stop --json --stop-timeout-ms 15000 \
  > "$STATE_DIR/stop.json" 2>&1 || STOP_STATUS=$?
if [ "$STOP_STATUS" -ne 0 ]; then
  redact_stream < "$STATE_DIR/stop.json" >&2 || true
  die "tonic-supervisor stop failed (exit_status=${STOP_STATUS})"
fi
SUP_WAIT_STATUS=0
wait "$SUPERVISOR_PID" || SUP_WAIT_STATUS=$?
SUPERVISOR_PID=""
if [ "$SUP_WAIT_STATUS" -ne 0 ]; then
  print_log_tail "$SUP_LOG" 120
  die "supervisor did not exit cleanly after stop (exit_status=${SUP_WAIT_STATUS})"
fi

ALPHA_LOG="$ROOT/alpha/worker.log"
BETA_LOG="$ROOT/beta/worker.log"
check_no_secret "final worker logs" "$ALPHA_LOG" "$BETA_LOG"
check_no_secret "final supervisor log" "$SUP_LOG"
check_no_secret "final supervisor IPC JSON" "$STATE_DIR"/*.json

if grep -Eq 'is already in use|spawn failed|state=failed|restart attempt=' \
  "$ALPHA_LOG" "$BETA_LOG"; then
  die "lock collision, spawn failure, or restart detected during run"
fi
for name in alpha beta; do
  if ! grep -Eq "^\[supervisor\] instance=${name} pid=[0-9]+ exited code=0 signal=none$" \
    "$ROOT/$name/worker.log"; then
    print_log_tail "$ROOT/$name/worker.log" 80
    die "instance ${name} did not exit with code=0 signal=none"
  fi
done
if ! grep -Eq "\[game\] joined place ${PLACE_ID}( |$)" "$ALPHA_LOG"; then
  print_alpha_failure_diagnostics
  die "alpha redacted log is missing [game] joined place ${PLACE_ID}"
fi
# A single-boot startup logs `leaveUGCGameInternal` before the game join
# begins (the app shell handing over to the experience). Only a leave after
# joining has started, or an explicit disconnect/error hook, proves a kick.
LEFT_AFTER_JOIN=0
if grep -Eq "\[game\] disconnected:|\[roblox\] exitGameWithError|\[roblox\] gameDidLeave" \
  "$ALPHA_LOG"; then
  LEFT_AFTER_JOIN=1
elif awk '
  /^\[game\] (joining server|joined place|server )/ { joined = 1 }
  /^\[game\] left experience/ && joined { left = 1 }
  END { exit(left ? 0 : 1) }
' "$ALPHA_LOG"; then
  LEFT_AFTER_JOIN=1
fi
if [ "$LEFT_AFTER_JOIN" -eq 1 ]; then
  print_alpha_failure_diagnostics
  die "alpha disconnected or was kicked during the soak"
fi
if ! grep -Fq '[cookies] injected' "$ALPHA_LOG"; then
  die "alpha did not inject the configured cookie"
fi
if grep -Fq '[cookies] injected' "$BETA_LOG"; then
  die "beta unexpectedly injected a cookie"
fi

log "verified alpha redacted log join evidence: [game] joined place ${PLACE_ID}"
log "clean exit: alpha and beta exited code=0 signal=none; secrets=clean; locks=no-collisions"
log "result: alpha_pid=${ALPHA_PID} pixel-8 auth=cookie_env beta_pid=${BETA_PID} galaxy-s23 guest shared_apk=1 shared_lib_dir=1 isolated_profiles=1 isolated_sockets=1 isolated_locks=1"

dump_alpha_lifecycle_log

echo "[live-supervisor] alpha redacted [tuning]/[boot]/[perf] lines:"
grep -E '\[tuning\]|\[boot\]|\[perf\] (interval|mem|summary|egl) ' "$ALPHA_LOG" \
  | redact_stream || true
echo "[live-supervisor] beta redacted [tuning]/[boot]/[perf] lines:"
grep -E '\[tuning\]|\[boot\]|\[perf\] (interval|mem|summary|egl) ' "$BETA_LOG" \
  | redact_stream || true
