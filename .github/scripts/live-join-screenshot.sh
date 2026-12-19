#!/usr/bin/env bash
# Run a live-join engine command in the background while waiting for join
# evidence, verify one cpu-render screenshot over the control socket, then wait
# for the engine to finish and return its exit status.
#
# The PNG is validated and deleted by tonic-runtime verify-screenshot; nothing
# is uploaded or left in the workspace.
set -euo pipefail

TIMEOUT_SECONDS="$1"
shift

if [[ ! "$TIMEOUT_SECONDS" =~ ^[0-9]+$ ]]; then
  echo "live-join-screenshot.sh: timeout seconds must be a bare integer, got: $TIMEOUT_SECONDS" >&2
  exit 2
fi

ENGINE_LOG=/tmp/tonic-engine.log
DEADLINE=$(( $(date +%s) + TIMEOUT_SECONDS ))
timeout --kill-after=5s "${TIMEOUT_SECONDS}s" "$@" > "$ENGINE_LOG" 2>&1 &
ENGINE_PID=$!

JOIN_OBSERVED=0
while kill -0 "$ENGINE_PID" 2>/dev/null && [ "$(date +%s)" -lt "$DEADLINE" ]; do
  if [ -n "${JOIN_URL_INPUT:-}" ]; then
    JOIN_RE="^\[game\] joined place |^\[game\] server "
  else
    JOIN_RE="^\[game\] joined place ${PLACE_ID}( |$)|^\[game\] server "
  fi
  if grep -Eq "$JOIN_RE" "$ENGINE_LOG" 2>/dev/null; then
    JOIN_OBSERVED=1
    break
  fi
  sleep 2
done

if [ "$JOIN_OBSERVED" -eq 1 ]; then
  echo "[live] join evidence observed; verifying cpu-render screenshot"
  # Give llvmpipe a few seconds to render a real frame before sampling pixels.
  WAITED=0
  while [ "$WAITED" -lt 5 ] \
    && kill -0 "$ENGINE_PID" 2>/dev/null \
    && [ "$(date +%s)" -lt "$DEADLINE" ]; do
    sleep 1
    WAITED=$((WAITED + 1))
  done
  if kill -0 "$ENGINE_PID" 2>/dev/null; then
    if ! ./target/debug/tonic-runtime verify-screenshot \
      --socket /tmp/tonic-profiles/live/control.sock; then
      kill "$ENGINE_PID" 2>/dev/null || true
      wait "$ENGINE_PID" 2>/dev/null || true
      exit 1
    fi
  else
    echo "[live] engine exited during screenshot settle window; skipping screenshot verification"
  fi
fi

STATUS=0
wait "$ENGINE_PID" || STATUS=$?
exit "$STATUS"
