# tonic-supervisor

Multi-instance orchestrator for Tonic's headless CPU worker. One foreground
supervisor spawns `N` isolated `tonic-runtime` processes, owns their restarts
and logs, and exposes a small CLI over an owner-only Unix admin socket.

## Quick start

```bash
cargo build -p tonic-supervisor -p tonic-runtime

cat > roster.json <<'EOF'
{
  "root": "/srv/tonic/instances",
  "worker": {
    "program": "target/release/tonic-runtime",
    "args": ["--apk", "/srv/tonic/base.apk", "--lib-dir", "/srv/tonic/lib"]
  },
  "instances": [
    {
      "name": "alpha",
      "args": ["--join-url", "roblox://experiences/start?placeId=1818"],
      "cookie_env": "ROBLOX_COOKIE",
      "proxy": "socks5://user:pass@127.0.0.1:1080",
      "restart": "on-failure",
      "max_retries": 3,
      "backoff_ms": 250,
      "max_backoff_ms": 10000,
      "flags": { "DFIntTaskSchedulerTargetFps": "5" }
    },
    {
      "name": "beta",
      "args": ["--join-url", "roblox://experiences/start?placeId=1818"],
      "cookie_env": "ROBLOX_COOKIE",
      "netns": "tonic-beta",
      "restart": "never"
    }
  ]
}
EOF

tonic-supervisor validate --config roster.json
tonic-supervisor --root /srv/tonic/instances run --config roster.json
# from another terminal / service manager:
tonic-supervisor --root /srv/tonic/instances list --json
tonic-supervisor --root /srv/tonic/instances status alpha --json
tonic-supervisor --root /srv/tonic/instances launch alpha --place-id 1818
tonic-supervisor --root /srv/tonic/instances leave alpha
tonic-supervisor --root /srv/tonic/instances set-mode alpha cpu-render
tonic-supervisor --root /srv/tonic/instances send-key alpha --evdev-code 30 --down
tonic-supervisor --root /srv/tonic/instances send-mouse alpha --action move --x 100 --y 120 --dx 5 --dy 0
tonic-supervisor --root /srv/tonic/instances send-text alpha --text "hello" --submit
tonic-supervisor --root /srv/tonic/instances restart alpha
tonic-supervisor --root /srv/tonic/instances start alpha
tonic-supervisor --root /srv/tonic/instances add --config gamma-instance.json
tonic-supervisor --root /srv/tonic/instances remove alpha
tonic-supervisor --root /srv/tonic/instances screenshot alpha --json
tonic-supervisor --root /srv/tonic/instances shutdown alpha
tonic-supervisor --root /srv/tonic/instances stop
```

`launch` supports server-targeted and private-server joins with `--job-id`
(`gameId`), `--access-code` (`accessCode`) and `--link-code` (`linkCode`).
Those codes, `send-text` contents, proxy URLs and cookie values are never
logged. `add --config <instance.json>` accepts one instance object with the
same schema as a manifest entry, validates it with the manifest rules, prepares
its isolated directory and starts it; `remove <name>` stops that worker cleanly,
drops it from the supervisor, and removes only transient runtime files (stale
`control.sock`, `.lock`, `supervisor-state.json`) without touching siblings. The
profile directory is preserved: cookies, `device-profile`, session data, logs,
and screenshots remain on disk for inspection or re-adding. A failed `add`
rolls back only a directory it created, never a pre-existing profile.

`screenshot <name>` forwards to a running cpu-render worker and returns the
owner-only (`0600`) PNG path, dimensions and byte count saved under
`<root>/<name>/screenshots/` (`0700`); minimal workers refuse screenshots until
their mode is switched to cpu-render.

`tonic-supervisor --help` documents the full manifest and flags. Per-instance
directories are `<root>/<name>/` (mode `0700`) with `flags.json`,
`worker.log`, `control.sock`, `.lock`, `supervisor-state.json`, and
`TONIC_FILES_DIR=<root>/<name>/data`. The runtime is always invoked with
`--profile <name> --control-socket <root>/<name>/control.sock` and
`TONIC_PROFILE_ROOT=<root>`; when `cookie_env` is set, the supervisor also
passes `--cookie-env <VAR>` (and rejects duplicating `--cookie-env` in
`worker.args`/`args`). Cookie environment variables are isolated per instance:
an instance that does not opt in through `cookie_env` or `--cookie-env` has
the cookie variables referenced elsewhere in the manifest (including
`ROBLOX_COOKIE`) removed from its environment, so an unauthenticated sibling
never inherits credentials. Duplicate names and path-like names are refused before
any process starts. `flags.json` is rewritten from the manifest's `flags` map
each time `run` prepares an instance, so edits to the generated file are
overwritten on supervisor startup.

Restart policies are `never`, `on-failure`, and `always`; `max_retries` caps
total restart attempts (omitted means unlimited) and backoff is exponential
from `backoff_ms` up to `max_backoff_ms`. Supervisor shutdown (`SIGINT`/
`SIGTERM` or `stop`) and per-instance `shutdown` always override `always`.
Workers run in their own process group; clean stop sends the worker control
socket `Shutdown`, falls back to `SIGTERM`, and escalates to `SIGKILL` after
`--stop-timeout-ms` so no children are orphaned.

## Tuning knobs

Tonic injects no built-in Roblox FastFlags; only the user-provided
`flags.json` / `TONIC_FLAGS` layer is applied. The Linux/Mesa/allocator knobs
below can be appended to `worker.args` or an instance's `args` and work in
either graphics mode:

- `--skip-draws <off|all|every-n>` / `--draw-skip <N>` (`1` = off)
  controls draw-call skipping. Default: `all` boot-deferred in `minimal`,
  `off` in `cpu-render`; both flags override that default in either mode.
  Live `set-mode` applies the target mode's default when the flag was
  omitted (preserving explicit overrides), so mode switches do not leave
  `cpu-render` screenshots draw-starved.
- `--llvmpipe-threads <1..=64|auto>` sets `LP_NUM_THREADS` before Mesa
  loads. Default: `1` in `minimal` (only when `LP_NUM_THREADS` is unset) and
  `auto` in `cpu-render`. An explicit count overrides the environment; an
  explicit `auto` clears `LP_NUM_THREADS`.
- `--malloc-arena-max <1..=64|auto>` caps glibc malloc arenas with
  `mallopt(M_ARENA_MAX, n)` before threads start. Default: `2` in `minimal`
  (unless `MALLOC_ARENA_MAX` is already set) and `auto` in `cpu-render`.
  An explicit `auto` calls `mallopt(M_ARENA_MAX, 0)` to restore glibc's
  automatic arena policy even when `MALLOC_ARENA_MAX` was inherited.

The resolved values are reported as `llvmpipe-threads=...` and
`malloc-arena-max=...` on the worker's `[tuning]` startup line.

## Proxy and egress note (important)

The per-instance `proxy` field sets `TONIC_PROXY`, `ALL_PROXY`, `HTTP_PROXY`,
`HTTPS_PROXY`, and the lowercase variants **only for that child**; instances
without a proxy have all seven variables removed so a parent environment cannot
leak into them. This is a Rust-side environment only: `ureq` respects it for
HTTP fetches such as APK download, client settings, and identity lookup.

**`libroblox.so`'s C++ TCP and RakNet UDP game traffic does not honour those
environment variables.** It needs OS-level routing: `--netns <name>` (wrapped
as `ip netns exec <name> ...`), a WireGuard tunnel, or an external transparent
proxy/namespace. Creating the namespace/tunnel and privileges are operator
responsibilities. **INFERRED:** offline CI tests the argv shape for `--netns`
and the per-child proxy environment, but does not create a real network
namespace or tunnel.

Supervisor logs and status responses never include proxy URLs/credentials,
cookie environment values, or WireGuard keys; captured worker stdout/stderr is
redacted before being appended to `worker.log`. Offline integration tests use
the `tonic-stub-worker` binary (not the production runtime) to exercise
concurrent isolation, `flock` duplicate rejection, independent IPC
`Status`/`Shutdown`, restart/backoff state machines, malformed/oversized frames,
and proxy/log isolation without an APK or network.
