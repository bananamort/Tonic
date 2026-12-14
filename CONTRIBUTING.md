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
- **Green CI before merge:** Wait for all `pull_request` CI and fuzzing checks to pass before merging into `main`.
- **State what was run:** Report in the PR what CI verified vs. any unverified runtime assumption. Mark any untested claim `INFERRED` in code comments and PR descriptions.
- **Keep PR CI offline:** `pull_request` workflows must run with zero secrets, APKs, or live accounts.
- **Live-join tests (`workflow_dispatch` only):** Use throwaway accounts only. Test with a pre-authenticated cookie secret first; if IP-blocked, route outbound TCP + UDP traffic through a paid residential proxy (SOCKS5 UDP or WireGuard).

## Hard Rules

- **No Roblox code or binaries:** Never commit APKs, extracted `.so`/assets, or decompiled material.
- **No secrets in git or CI output:** Never commit `.ROBLOSECURITY` cookies, tokens, or proxy credentials. Never print secrets in logs, upload session directories as public artifacts, or expose secrets to `pull_request` / `pull_request_target`.
- **Out of scope:** No in-process hooking, memory patching, or script execution/exploiting primitives against the Roblox process.
