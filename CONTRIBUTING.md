# Contributing to Tonic

## Workflow (Required for Every Change)

Do not push directly to `main`. Every change goes through a new branch and pull request:

1. Branch from `main`:
   ```bash
   git checkout main && git pull
   git checkout -b <type>/<short-name>
   ```
2. Commit and push the branch:
   ```bash
   git push -u origin <type>/<short-name>
   ```
3. Open a pull request targeting `main`.
4. Confirm checks pass, merge the pull request into `main`, and clean up the branch:
   ```bash
   git checkout main && git pull
   git branch -d <type>/<short-name>
   ```

## Verification

- **CI-only Linux verification:** All builds, `cargo fmt`, `cargo clippy`, `cargo test`, native Clang tests, and fuzzing (`cargo-fuzz` + `libFuzzer`) run in GitHub Actions inside the GPU-less Ubuntu 24.04 container (`ubuntu-24.04`, plus `ubuntu-24.04-arm` for `arm64`). Local macOS builds/tests are not required.
- **Green CI before merge:** Wait for all `pull_request` CI, fuzzing, and same-repository live-join checks to pass before merging into `main`.
- **State what was run:** Report in the PR what CI verified vs. any unverified runtime assumption. Mark any untested claim `INFERRED` in code comments and PR descriptions.
- **Keep offline PR CI offline:** `ci.yml` and `fuzz.yml` `pull_request` workflows must run with zero secrets, APKs, or live accounts.
- **Live-join tests (`workflow_dispatch` + same-repo `pull_request`):** `live-join.yml` runs manually and automatically on same-repository pull requests touching `crates/**`, `native/**`, `Dockerfile`, or the live-join workflow. Use throwaway accounts only with a pre-authenticated **cookie secret** first; `workflow_dispatch` inputs override repository variables (`LIVE_JOIN_PLACE_ID`, `LIVE_JOIN_RUN_SECONDS`) for the target place/join URL and run time. Fork pull requests are gated out with zero secret access; never use `pull_request_target`. If IP-blocked, route outbound TCP + UDP traffic through a paid residential proxy (SOCKS5 UDP or WireGuard).

## Hard Rules

- **No Roblox code or binaries:** Never commit APKs, extracted `.so`/assets, or decompiled material.
- **No secrets in git or CI output:** Never commit `.ROBLOSECURITY` cookies, tokens, or proxy credentials. Never print secrets in logs, upload session directories as public artifacts, or expose secrets to fork pull requests or `pull_request_target` (`live-join.yml` gates forks out and only same-repository PRs receive the repository secrets).
- **Out of scope:** No in-process hooking, memory patching, or script execution/exploiting primitives against the Roblox process.
