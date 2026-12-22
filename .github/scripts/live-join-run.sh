#!/usr/bin/env bash
set -euo pipefail

echo "[live] arch=${LIVE_JOIN_ARCH:-x86_64} pagesize=$(getconf PAGESIZE)"
if [ -z "${ROBLOX_COOKIE:-}" ]; then
  if [ "${GITHUB_EVENT_NAME:-}" = "pull_request" ]; then
    echo "[live] ROBLOX_COOKIE secret unavailable; skipping PR live-join check"
    exit 0
  fi
  echo "[live] ROBLOX_COOKIE repository secret is required" >&2
  exit 2
fi
ROBLOX_COOKIE_ORIG="${ROBLOX_COOKIE:-}"

VERIFY_SHOT=$(printf "%s" "${VERIFY_SCREENSHOT:-false}" | tr "A-Z" "a-z")
PERF_THREADS_LC=$(printf "%s" "${PERF_THREADS:-true}" | tr "A-Z" "a-z")
if [ "$VERIFY_SHOT" = "true" ] && [ "${GRAPHICS_MODE:-minimal}" != "cpu-render" ]; then
  echo "[live] verify_screenshot requires graphics_mode=cpu-render" >&2
  exit 2
fi

HAS_WG_CONF=0
if [ -n "${WG_CONF:-}" ]; then
  HAS_WG_CONF=1
  apt-get update >/dev/null
  DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends wireguard-tools iproute2 iptables >/dev/null
  (umask 077 && printf "%s\n" "$WG_CONF" > /tmp/wg0.conf)
  unset WG_CONF
  trap "wg-quick down /tmp/wg0.conf >/dev/null 2>&1 || true; if [ -f /tmp/resolv.conf.bak ]; then cat /tmp/resolv.conf.bak > /etc/resolv.conf 2>/dev/null || true; fi; rm -f /tmp/resolv.conf.bak /tmp/wg0.conf /tmp/wg0.conf.*" EXIT

  WG_IPV6_AVAILABLE=0
  if ip -6 route show default 2>/dev/null | grep -q .; then
    WG_IPV6_AVAILABLE=1
  fi
  WG_DNS_ENTRIES=()
  TMP_CONF=$(mktemp /tmp/wg0.conf.XXXXXX)
  while IFS= read -r line || [ -n "$line" ]; do
    line=$(printf "%s" "$line" | tr -d "\r")
    trimmed="${line#"${line%%[![:space:]]*}"}"
    case "$trimmed" in
      ""|\#*|\;*)
        printf "%s\n" "$line" >> "$TMP_CONF"
        ;;
      *=*)
        raw_key="${trimmed%%=*}"
        key="${raw_key%"${raw_key##*[![:space:]]}"}"
        case "$key" in
          Address|AllowedIPs|DNS)
            rest="${trimmed#*=}"
            kept=""
            IFS=, read -r -a parts <<< "$rest"
            for item in "${parts[@]}"; do
              item="${item#"${item%%[![:space:]]*}"}"
              item="${item%"${item##*[![:space:]]}"}"
              [ -n "$item" ] || continue
              if [ "$WG_IPV6_AVAILABLE" = "0" ]; then
                case "$item" in
                  *:*) continue ;;
                esac
              fi
              if [ "$key" = "DNS" ]; then
                WG_DNS_ENTRIES+=("$item")
                continue
              fi
              if [ -n "$kept" ]; then kept+=", "; fi
              kept+="$item"
            done
            if [ "$key" = "Address" ] || [ "$key" = "AllowedIPs" ]; then
              if [ -n "$kept" ]; then printf "%s = %s\n" "$key" "$kept" >> "$TMP_CONF"; fi
            fi
            ;;
          *)
            printf "%s\n" "$line" >> "$TMP_CONF"
            ;;
        esac
        ;;
      *)
        printf "%s\n" "$line" >> "$TMP_CONF"
        ;;
    esac
  done < /tmp/wg0.conf
  chmod 600 "$TMP_CONF"
  mv "$TMP_CONF" /tmp/wg0.conf
  wg-quick up /tmp/wg0.conf

  if [ "${#WG_DNS_ENTRIES[@]}" -gt 0 ]; then
    cp /etc/resolv.conf /tmp/resolv.conf.bak
    {
      for entry in "${WG_DNS_ENTRIES[@]}"; do
        case "$entry" in
          *:*)
            if [[ "$entry" =~ ^[0-9A-Fa-f:]+$ ]]; then
              printf "nameserver %s\n" "$entry"
            else
              printf "search %s\n" "$entry"
            fi
            ;;
          *[!0-9.]*)
            printf "search %s\n" "$entry"
            ;;
          *)
            if [[ "$entry" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]]; then
              printf "nameserver %s\n" "$entry"
            else
              printf "search %s\n" "$entry"
            fi
            ;;
        esac
      done
    } > /etc/resolv.conf
  fi
fi

redact_line() {
  local line="$1"
  local secret
  # WG_CONF was unset above; wg0.conf is already torn down by the
  # EXIT trap, so WG_CONF is no longer in the environment and
  # cannot appear in the runtime log. Only these three need redaction:
  # ROBLOX_COOKIE_ORIG, ROBLOX_COOKIE, and TONIC_PROXY.
  for secret in "${ROBLOX_COOKIE_ORIG:-}" "${ROBLOX_COOKIE:-}" "${TONIC_PROXY:-}"; do
    if [ -n "$secret" ]; then
      line="${line//"$secret"/[REDACTED]}"
    fi
  done
  printf "%s\n" "$line"
}

cloudflare_challenge() {
  grep -qiE "^cf-mitigated:[[:space:]]*challenge" "$1" 2>/dev/null \
    || grep -qiE "cf-error-details|challenge-platform|cf-chl-|Just a moment|Attention Required" "$2" 2>/dev/null
}

preflight_header_value() {
  local headers="$1"
  local name="$2"
  [ -f "$headers" ] || return 0
  tr -d "\r" < "$headers" 2>/dev/null \
    | grep -i "^${name}:" 2>/dev/null \
    | head -n 1 \
    | sed -E "s/^[^:]+:[[:space:]]*//" || true
}

sanitize_preflight_text() {
  local raw="$1"
  local max_bytes="${2:-300}"
  raw=$(redact_line "$raw")
  printf "%s" "$raw" \
    | tr "\r\n\t" "   " \
    | tr -s "[:space:]" " " \
    | tr -cd "[:print:]" \
    | head -c "$max_bytes" \
    | sed -E "s/^[[:space:]]+//; s/[[:space:]]+$//" || true
}

log_preflight_error() {
  local label="$1"
  local status="$2"
  local headers="$3"
  local body="$4"
  local content_type cf_mitigated cf_match code message raw snippet summary
  content_type=$(preflight_header_value "$headers" "content-type")
  cf_mitigated=$(preflight_header_value "$headers" "cf-mitigated")
  if cloudflare_challenge "$headers" "$body"; then
    cf_match="yes"
  else
    cf_match="no"
  fi
  code=""
  message=""
  if [ "$status" != "200" ] && [ -f "$body" ]; then
    code=$(sed -n "s/^.*\"code\"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*$/\1/p" "$body" 2>/dev/null | head -n 1 || true)
    message=$(sed -n "s/^.*\"message\"[[:space:]]*:[[:space:]]*\"\([^\"]*\)\".*$/\1/p" "$body" 2>/dev/null | head -n 1 || true)
    code=${code//[^0-9]/}
    code=${code:0:16}
    if [ -n "$message" ]; then
      message=$(sanitize_preflight_text "$message" 200)
    fi
  fi
  summary="[live] preflight ${label} error: status=${status} content-type=$(sanitize_preflight_text "${content_type:-unknown}" 200) cf-mitigated=$(sanitize_preflight_text "${cf_mitigated:-none}" 120) cloudflare_challenge=${cf_match} code=${code:-none} message=${message:-none}"
  redact_line "$summary" >&2
  if [ "$status" != "200" ] && [ -z "$code" ] && [ -z "$message" ] && [ -f "$body" ]; then
    raw=$(head -c 16384 "$body" 2>/dev/null | tr -d "\000" || true)
    snippet=$(sanitize_preflight_text "$raw" 300)
    if [ -n "$snippet" ]; then
      redact_line "[live] preflight ${label} body: ${snippet}" >&2
    fi
  fi
}

rotated_roblosecurity() {
  local headers="$1"
  [ -f "$headers" ] || return 0
  tr -d "\r" < "$headers" 2>/dev/null \
    | sed -n "s/^[Ss][Ee][Tt]-[Cc][Oo][Oo][Kk][Ii][Ee]:[[:space:]]*\.ROBLOSECURITY=\([^;]*\).*/\1/p" \
    | grep -v "^[[:space:]]*$" \
    | tail -n 1
}

preflight_set_cookie_present() {
  local headers="$1"
  local rotated
  rotated=$(rotated_roblosecurity "$headers" || true)
  [ -n "$rotated" ]
}

apply_preflight_cookie_update() {
  local headers="$1"
  local new_cookie
  new_cookie=$(rotated_roblosecurity "$headers" || true)
  if [ -n "$new_cookie" ] && [ "$new_cookie" != "${ROBLOX_COOKIE:-}" ]; then
    ROBLOX_COOKIE="$new_cookie"
    export ROBLOX_COOKIE
    echo "[live] preflight cookie rotation applied (value not logged)"
  fi
}

# Fast preflight before downloading the APK or booting the
# engine. Roblox may rotate .ROBLOSECURITY via Set-Cookie;
# passively apply any rotated value from the auth response before
# engine boot. It separates an expired/invalidated cookie (HTTP 401)
# from other non-200/Cloudflare failures (403/429/settings
# non-200) and local network/DNS/TLS/proxy failures (HTTP 000),
# without printing the cookie or any authenticated identity JSON.
SETTINGS_STATUS=000
SETTINGS_STATUS=$(curl -sS --max-time 15 -L --max-redirs 3 \
  -A "Tonic/live-join-preflight (Linux)" \
  -H "Accept: application/json" \
  -D /tmp/preflight-settings.headers \
  -o /tmp/preflight-settings.json \
  -w "%{http_code}" \
  "https://clientsettings.roblox.com/v2/settings/application/AndroidApp" \
  2>/dev/null) || SETTINGS_STATUS=000
case "$SETTINGS_STATUS" in
  [0-9][0-9][0-9]) ;;
  *) SETTINGS_STATUS=000 ;;
esac
echo "[live] preflight settings: HTTP ${SETTINGS_STATUS}"
if [ "$SETTINGS_STATUS" = "000" ]; then
  echo "[live] preflight failure: network/DNS/TLS/proxy error reaching https://clientsettings.roblox.com/v2/settings/application/AndroidApp (HTTP 000)" >&2
  exit 1
fi
if [ "$SETTINGS_STATUS" != "200" ] \
  || cloudflare_challenge /tmp/preflight-settings.headers /tmp/preflight-settings.json; then
  log_preflight_error "settings" "$SETTINGS_STATUS" /tmp/preflight-settings.headers /tmp/preflight-settings.json
  if cloudflare_challenge /tmp/preflight-settings.headers /tmp/preflight-settings.json; then
    echo "[live] preflight failure: Roblox returned a Cloudflare challenge during preflight settings (HTTP ${SETTINGS_STATUS})" >&2
  else
    echo "[live] preflight failure: Roblox preflight settings request failed (HTTP ${SETTINGS_STATUS}); see sanitized preflight error above" >&2
  fi
  exit 1
fi

AUTH_COOKIE_CONFIG=$(printf "%s" "$ROBLOX_COOKIE" | tr -d "\r\n")
AUTH_COOKIE_CONFIG=${AUTH_COOKIE_CONFIG//\\/\\\\}
AUTH_COOKIE_CONFIG=${AUTH_COOKIE_CONFIG//\"/\\\"}
AUTH_STATUS=000
AUTH_STATUS=$(
  printf "header = \"Cookie: .ROBLOSECURITY=%s\"\n" "$AUTH_COOKIE_CONFIG" \
    | curl -sS --max-time 15 -K - \
      -A "Tonic/live-join-preflight (Linux)" \
      -H "Accept: application/json" \
      -D /tmp/preflight-auth.headers \
      -o /tmp/preflight-auth.json \
      -w "%{http_code}" \
      "https://users.roblox.com/v1/users/authenticated" \
      2>/dev/null
) || AUTH_STATUS=000
unset AUTH_COOKIE_CONFIG
case "$AUTH_STATUS" in
  [0-9][0-9][0-9]) ;;
  *) AUTH_STATUS=000 ;;
esac
if [ "$AUTH_STATUS" = "000" ]; then
  echo "[live] preflight failure: network/DNS/TLS/proxy error reaching https://users.roblox.com/v1/users/authenticated (HTTP 000)" >&2
  exit 1
fi
if [ "$AUTH_STATUS" = "200" ]; then
  if cloudflare_challenge /tmp/preflight-auth.headers /tmp/preflight-auth.json; then
    log_preflight_error "auth" "$AUTH_STATUS" /tmp/preflight-auth.headers /tmp/preflight-auth.json
    echo "[live] preflight failure: Roblox returned a Cloudflare challenge during preflight auth (HTTP 200)" >&2
    exit 1
  fi
  AUTH_SET_COOKIE=no
  if preflight_set_cookie_present /tmp/preflight-auth.headers; then
    AUTH_SET_COOKIE=yes
  fi
  echo "[live] preflight auth: HTTP 200 (cookie valid; set_cookie=${AUTH_SET_COOKIE})"
  apply_preflight_cookie_update /tmp/preflight-auth.headers
  rm -f /tmp/preflight-settings.json /tmp/preflight-settings.headers /tmp/preflight-auth.json /tmp/preflight-auth.headers
elif [ "$AUTH_STATUS" = "401" ]; then
  log_preflight_error "auth" "$AUTH_STATUS" /tmp/preflight-auth.headers /tmp/preflight-auth.json
  if [ "$HAS_WG_CONF" = "1" ]; then
    echo "[live] preflight failure: ROBLOX_COOKIE expired/invalidated (HTTP 401 over WG_CONF)" >&2
  else
    echo "[live] preflight failure: ROBLOX_COOKIE rejected (HTTP 401 — cookie expired/invalidated OR rejected on bare Azure IP; set WG_CONF if valid locally)" >&2
  fi
  exit 1
else
  log_preflight_error "auth" "$AUTH_STATUS" /tmp/preflight-auth.headers /tmp/preflight-auth.json
  if [ "$AUTH_STATUS" = "403" ]; then
    if grep -qiE "User is moderated|account lock|account[[:space:]]+(is[[:space:]]+)?(locked|disabled|banned)" /tmp/preflight-auth.json 2>/dev/null; then
      echo "[live] preflight failure: account is moderated or locked (HTTP 403); check the throwaway account status" >&2
    elif cloudflare_challenge /tmp/preflight-auth.headers /tmp/preflight-auth.json; then
      echo "[live] preflight failure: Roblox returned a Cloudflare challenge (HTTP 403); request may be challenged or rate-limited" >&2
    else
      echo "[live] preflight failure: Roblox returned HTTP 403; could be account moderation/lock, a Cloudflare challenge, or an unknown denial (see sanitized preflight error above)" >&2
    fi
  elif cloudflare_challenge /tmp/preflight-auth.headers /tmp/preflight-auth.json; then
    echo "[live] preflight failure: Roblox returned a Cloudflare challenge during preflight auth (HTTP ${AUTH_STATUS})" >&2
  else
    echo "[live] preflight failure: Roblox preflight auth request failed (HTTP ${AUTH_STATUS}); see sanitized preflight error above" >&2
  fi
  exit 1
fi

if [ -n "${JOIN_URL_INPUT:-}" ]; then
  JOIN_URL="$JOIN_URL_INPUT"
elif [ -n "${PLACE_ID:-}" ]; then
  if ! printf "%s" "$PLACE_ID" | grep -Eq "^[0-9]+$"; then
    echo "[live] place_id must be numeric" >&2
    exit 2
  fi
  JOIN_URL="roblox://experiences/start?placeId=${PLACE_ID}"
else
  echo "[live] provide either place_id or join_url" >&2
  exit 2
fi

APK_DIR=/tmp/tonic-apk
rm -rf "$APK_DIR"
FETCH_ARGS=(--dest "$APK_DIR")
if [ -n "${APK_URL:-}" ]; then
  FETCH_ARGS+=(--apk-url "$APK_URL")
fi
echo "[live] fetching and verifying APK"
FETCH_STATUS=0
timeout --kill-after=5s 300s cargo run -q -p tonic-runtime --locked -- fetch-apk "${FETCH_ARGS[@]}" > /tmp/fetch.log 2>&1 || FETCH_STATUS=$?
APK_PATH=$(sed -n "s/^\[fetch-apk\] apk=//p" /tmp/fetch.log | tail -n 1)
LIB_DIR=$(sed -n "s/^\[fetch-apk\] lib_dir=//p" /tmp/fetch.log | tail -n 1)
if [ "$FETCH_STATUS" -ne 0 ] || [ -z "$APK_PATH" ] || [ -z "$LIB_DIR" ]; then
  echo "[live] fetch-apk failed (exit_status=${FETCH_STATUS})" >&2
  while IFS= read -r line || [ -n "$line" ]; do
    redact_line "$line"
  done < /tmp/fetch.log >&2
  exit 1
fi
echo "[live] APK verified; lib_dir ready"

SUPERVISOR_MULTI_LC=$(printf "%s" "${SUPERVISOR_MULTI:-false}" | tr "A-Z" "a-z")
if [ "$SUPERVISOR_MULTI_LC" = "true" ]; then
  SUPERVISOR_STATUS=0
  APK_PATH="$APK_PATH" LIB_DIR="$LIB_DIR" JOIN_URL="$JOIN_URL" \
    ROBLOX_COOKIE_ORIG="$ROBLOX_COOKIE_ORIG" \
    bash .github/scripts/live-join-supervisor.sh || SUPERVISOR_STATUS=$?
  exit "$SUPERVISOR_STATUS"
fi

export TONIC_PROFILE_ROOT=/tmp/tonic-profiles
rm -rf "$TONIC_PROFILE_ROOT"
ENGINE_ARGS=(
  --apk "$APK_PATH"
  --lib-dir "$LIB_DIR"
  --profile live
  --join-url "$JOIN_URL"
  --cookie-env ROBLOX_COOKIE
  --graphics-mode "$GRAPHICS_MODE"
  --fps 5
  --metrics-interval 30
  --run "$RUN_SECONDS"
  --report-unimplemented
)
if [ "${HOST_LIBC:-false}" = "true" ]; then
  ENGINE_ARGS+=(--host-libc)
fi
if [ "$PERF_THREADS_LC" = "true" ]; then
  ENGINE_ARGS+=(--perf-threads)
fi
if [ -n "${LLVMPIPE_THREADS_INPUT:-}" ]; then
  ENGINE_ARGS+=(--llvmpipe-threads "$LLVMPIPE_THREADS_INPUT")
fi
if [ -n "${MALLOC_ARENA_MAX_INPUT:-}" ]; then
  ENGINE_ARGS+=(--malloc-arena-max "$MALLOC_ARENA_MAX_INPUT")
fi
if [ -n "${SKIP_DRAWS_INPUT:-}" ]; then
  ENGINE_ARGS+=(--skip-draws "$SKIP_DRAWS_INPUT")
fi
STATUS=0
TIMEOUT_SECONDS=$((RUN_SECONDS + 45))
if [ "$VERIFY_SHOT" = "true" ]; then
  bash .github/scripts/live-join-screenshot.sh "${TIMEOUT_SECONDS}" \
    cargo run -q -p tonic-runtime --locked -- "${ENGINE_ARGS[@]}" || STATUS=$?
else
  timeout --kill-after=5s "${TIMEOUT_SECONDS}s" \
    cargo run -q -p tonic-runtime --locked -- "${ENGINE_ARGS[@]}" \
    > /tmp/tonic-engine.log 2>&1 || STATUS=$?
fi

sanitize_line() {
  local line="$1"
  case "$line" in
    "[FLog"*|"[DFLog"*) return 1 ;;
  esac
  case "$line" in
    "[tonic"*|"[engine]"*|"[boot]"*|"[graphics]"*|"[tuning]"*|"[perf]"*|"[window]"*|"[cookies]"*|"[identity]"*|"[deeplink]"*|"[game]"*|"[fetch-apk]"*|"[settings]"*|"[flags]"*|"[storage]"*|"[unimplemented]"*|"[stubs]"*|"[bootstrap"*|"[roblox]"*|"[messagebus]"*|"[audio]"*|"[abi]"*)
      ;;
    *"[stub]"*|*"[android]"*|*"[launch]"*|*"[post]"*|*"[cordial]"*|*"[unanswered"*|*"[media]"*|*"[identity]"*|*"[cookies]"*|*"[settings]"*|*"[flags]"*|*dlopen*|*"panicked at"*|*abort*|*fatal*|*"error:"*)
      ;;
    "=== "*|"*** "*|"No JNI gaps"*|"    "*"at "*|"  assets:"*|"  bootstrapTheApp:"*|"  client settings:"*|"  agdk "*|"  post gate:"*|"  linking:"*|"  permissions:"*|"  launch:"*|"    nativeInit"*|"    flags "*)
      ;;
    *) return 1 ;;
  esac
  redact_line "$line"
}
: > /tmp/tonic-sanitized.log
while IFS= read -r line; do
  sanitize_line "$line" >> /tmp/tonic-sanitized.log || true
done < /tmp/tonic-engine.log
COUNT=$(wc -l < /tmp/tonic-sanitized.log)
tail -n 300 /tmp/tonic-sanitized.log
if [ "$COUNT" -eq 0 ]; then
  echo "[live] runtime produced no sanitized lines; exit_status=${STATUS}"
fi
runtime_diagnosis() {
  if grep -Eq "HTTP 401" /tmp/tonic-sanitized.log; then
    if [ "$HAS_WG_CONF" = "1" ]; then
      echo "[live] runtime failure diagnosis: ROBLOX_COOKIE expired/invalidated (HTTP 401 over WG_CONF)" >&2
    else
      echo "[live] runtime failure diagnosis: ROBLOX_COOKIE rejected (HTTP 401 — cookie expired/invalidated OR rejected on bare Azure IP; set WG_CONF if valid locally)" >&2
    fi
  elif grep -Eq "\[roblox\] app bridge: OPEN_CAPTCHA_VIEW|exitGameWithError|HTTP (403|429)" /tmp/tonic-sanitized.log; then
    echo "[live] runtime failure diagnosis: Roblox access denied or rate-limited (HTTP 403/429, captcha, or exitGameWithError); see sanitized runtime log" >&2
  fi
}
LIFECYCLE_FINGERPRINT='Forcing finalize|RenderView destroyed|~UgcExperienceController|~SurfaceController|stepDataModelJob: No DM yet|Bind workspace now|getFlags: success|onFlagsFailed|startLuaApp_|startApp|StartGame|SurfaceController::'
SENSITIVE_ENGINE_LINE='cookie|ROBLOSECURITY|token|userId|username|displayName'
ENGINE_HARMLESS_SPAM='failed to create shader|\[FLog::FMOD\]|FMOD initialization failed'
ENGINE_LOG_LINE_CAP=80

dump_engine_log_matches() {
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
    for f in /tmp/tonic-profiles/live/data/files/appData/logs/*.log; do
      [ -f "$f" ] || continue
      grep -E "$pattern" "$f" 2>/dev/null || true
    done | grep -viE "$SENSITIVE_ENGINE_LINE" | grep -viE "$exclude_pattern" || true
  )
  if [ "$found" -eq 0 ]; then
    echo "$empty_message" >&2
  fi
}

dump_lifecycle_log() {
  echo "[live] engine lifecycle fingerprint (redacted, max ${ENGINE_LOG_LINE_CAP} lines):" >&2
  dump_engine_log_matches "$LIFECYCLE_FINGERPRINT" \
    "[live] engine logs contained no lifecycle fingerprint lines"
  local counts fmod_err bad_url_err
  counts=$(
    {
      for f in /tmp/tonic-profiles/live/data/files/appData/logs/*.log; do
        [ -f "$f" ] || continue
        cat "$f" 2>/dev/null || true
      done
    } | { grep -viE "$SENSITIVE_ENGINE_LINE" || true; } | awk '
      /FMOD initialization failed|FMOD_RESULT:/ { fmod += 1 }
      /Could not resolve host: (apis|users)|https:\/\/\/experience-signals-ingest/ { url += 1 }
      END { printf "%d %d\n", fmod + 0, url + 0 }
    '
  ) || counts="0 0"
  read -r fmod_err bad_url_err <<<"$counts"
  echo "[live] engine log counts: fmod_err=${fmod_err:-0} bad_url_err=${bad_url_err:-0}"
}

dump_kick_log() {
  dump_engine_log_matches \
    "Disconnection Notification|Client:Disconnect|Error|${LIFECYCLE_FINGERPRINT}" \
    "[live] engine logs contained no disconnect/error lines" \
    "$ENGINE_HARMLESS_SPAM"
}

dump_lifecycle_log
echo "[live] exit_status=${STATUS}"
if [ "$STATUS" -ne 0 ]; then
  runtime_diagnosis
  echo "[live] engine did not exit cleanly (exit_status=${STATUS})" >&2
  dump_kick_log
  exit "$STATUS"
fi
if [ -n "${ROBLOX_COOKIE:-}" ]; then
  JOIN_EVIDENCE=0
  if [ -n "${JOIN_URL_INPUT:-}" ]; then
    if grep -Eq "^\[engine\] run complete: .* last_place=[1-9][0-9]*$" /tmp/tonic-sanitized.log \
      || grep -Eq "^\[game\] joined place " /tmp/tonic-sanitized.log \
      || grep -Eq "^\[game\] server " /tmp/tonic-sanitized.log; then
      JOIN_EVIDENCE=1
    fi
  else
    if grep -Eq "^\[engine\] run complete: .* last_place=${PLACE_ID}$" /tmp/tonic-sanitized.log \
      || grep -Eq "^\[game\] joined place ${PLACE_ID}( |$)" /tmp/tonic-sanitized.log \
      || grep -Eq "^\[game\] server " /tmp/tonic-sanitized.log; then
      JOIN_EVIDENCE=1
    fi
  fi
  if [ "$JOIN_EVIDENCE" -ne 1 ]; then
    runtime_diagnosis
    echo "[live] no verified experience join: missing last_place=${PLACE_ID:-<join_url>} / [game] joined place / [game] server evidence (exit_status=${STATUS})" >&2
    dump_kick_log
    exit 1
  fi
  # A single-boot startup logs `leaveUGCGameInternal` before the game join
  # begins (the app shell handing over to the experience). Only a leave after
  # joining has started, or an explicit disconnect/error hook, proves a kick.
  LEFT_AFTER_JOIN=0
  if grep -Eq "\[game\] disconnected:|\[roblox\] exitGameWithError|\[roblox\] gameDidLeave" /tmp/tonic-sanitized.log; then
    LEFT_AFTER_JOIN=1
  elif awk '
    /^\[game\] (joining server|joined place|server )/ { joined = 1 }
    /^\[game\] left experience/ && joined { left = 1 }
    END { exit(left ? 0 : 1) }
  ' /tmp/tonic-sanitized.log; then
    LEFT_AFTER_JOIN=1
  fi
  if [ "$LEFT_AFTER_JOIN" -eq 1 ]; then
    echo "[live] disconnected/kicked before 120s run ended" >&2
    dump_kick_log
    exit 1
  fi
  echo "[live] verified experience join"
fi
exit "$STATUS"
