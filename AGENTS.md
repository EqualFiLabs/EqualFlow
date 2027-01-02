# AGENTS.md


PLEASE INSTALL THE FLUTTER SDK VIA GIT SO YOU CAN PROPERLY TEST

A predictable guide for coding agents working on the EqualFlow repo.
Key directories:

- `/smart-contracts` → Solidity (Foundry)  
- `/mobile` → Flutter/Dart (cross-platform mobile app)  
- `/pq-cli` → Rust leanSPHINCS signer and CLI
- `/integrations/ethlabs` → pinned upstream account source and Foundry build config

Agents should use these commands, styles, and rules when generating or modifying code.

---

## Setup commands

### Contracts (run from `/smart-contracts`)
- Install dependencies: `forge install`
- Build: `forge build`
- Run all tests: `forge test -vv`
- Run gas snapshot: `forge snapshot`
- Run static analysis: `slither .`

### Mobile (run from `/mobile`)
- Install dependencies: `flutter pub get`
- Analyze code: `flutter analyze`
- Run all tests: `flutter test`
- Start dev app: `flutter run`
- Format: `dart format .`

### Post-quantum CLI
- From `/pq-cli`, run `cargo test --release --locked`
- From the repository root, run `make pq-smoke` for the Rust and on-chain verifier smoke test

---

## Code style

### Solidity
- Use each component's pinned compiler: `smart-contracts` defaults to solc 0.8.24, its `pq` profile uses 0.8.30, and `integrations/ethlabs` uses 0.8.33
- SPDX license identifier required at top of every file
- Use NatSpec comments (`@notice`, `@dev`, `@param`, `@return`) for public/external functions
- Always use `uint256` (no `uint`)
- Explicit error messages in `require`
- Events emitted on state changes
- Follow Checks-Effects-Interactions pattern
- Revert reasons must be specific (no generic “fail”)

### Dart / Flutter
- Flutter 3.x with `flutter_lints`
- Follow the existing widget and service patterns
- Use `single quotes`; keep the semicolons required by Dart syntax
- Keep widget build methods pure
- Theme: dark, cyberpunk (primary neon teal `#00E5FF`, magenta `#FF3D81`)
- No analytics/telemetry unless explicitly added in `/ops/`

---

## Task guidance

- Break work into tasks **≤ 1 day** (4–6 hours max)
- Each task must include:
  - **Steps** (imperative, reproducible)
  - **Acceptance criteria** (binary, testable; must include command to run and expected output)
  - **Artifacts** (files/branches modified or created)
- All new code must include tests:
  - Solidity → Foundry test in `/smart-contracts/test/`
  - Dart → Flutter test in `/mobile/test/`
- No TODOs, placeholders, or “stubs”
- Use Conventional Commits (`feat:`, `fix:`, `chore:` etc.)

---

## Project-specific notes

- Current mobile and smoke tests target a disposable local Prague chain (chain ID 31337)
- The transfer flow uses EntryPoint v0.9; its address in `mobile/lib/pq/transfer.dart` must match `mobile/assets/ethlabs-release.json`
- New mobile wallets use the pinned Ethlabs account. Check `mobile/assets/ethlabs-release.json` and `docs/mobile.md` before changing deployment or restore logic
- The mobile signing flow uses leanSPHINCS. The earlier WOTS wallet and token-permit flow are not part of the current app
- Back up the 12-word phrase before the first send. After key rotation, a fresh restore also needs the original account address

---

## Example acceptance criteria (pattern)

Run forge test -vv → all tests pass, exit code 0

Run flutter test → shows "All tests passed!"

PR opened with title "feat(wallet): add XYZ" and 100% CI green

---

## Agent boundaries

- Do not add new dependencies without justification
- Do not disable lints/tests
- Do not remove license headers
