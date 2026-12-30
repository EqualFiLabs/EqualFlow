# EqualFlow Core implementation plan

Each checkbox is an independently reviewable change or checkpoint. The commands
below are acceptance targets for the corresponding milestone. Later commands
describe future interfaces. Use disposable keys and isolated fixtures. No
public deployment is required. See [requirements](requirements.md) and
[design](design.md).

## 1. Offline planner

- [ ] **1.1** Create the Rust library and CLI under `core/`. Define strict
  request, snapshot, capability and error types. Exercise malformed inputs,
  full-width quantities and version negotiation. Run `cargo test --locked`
  from the workspace and require all schema tests to pass. _R1, R3.1_
- [ ] **1.2** Implement the adapter boundary and native and ERC-20 transfers.
  Compare encoded calls with independent ABI fixtures. Exercise a third
  adapter using the public API. Require all adapter tests to pass. _R2_
- [ ] **1.3** Assemble single and batch calls. Model approval consent,
  dependencies, residual allowance and explicit refusal of unsupported
  transitions. Test sufficient, missing and insufficient nonzero allowances,
  forbidden splits and provisional later steps. _R3, R4.1–2_
- [ ] **1.4** Measure the complete v0.8 envelope, including the creation and
  paymaster fields. Check 5,646 and 6,772 byte proof lengths with a tag,
  exact-limit acceptance, padding overflow and tighter configured limits. _R3_
- [ ] **1.5** Add domain-separated commitments and CLI inspection. Check saved
  plans against a full rebuild, mutate fields and confirm that an inconsistent
  plan fails. Publish offline examples and a locked CI job. _R1, R5.1_
- [ ] **Checkpoint** Run `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets --locked -- -D warnings` and
  `cargo test --workspace --locked` in the Core workspace. Require all to
  pass and reproduce a plan without a key or RPC. _R1–R5_

## 2. Accounts and execution

- [x] **2.1** Add release manifests and recovery fixtures for counterfactual,
  deployed and rotated accounts. Reject mismatched identities and invalid
  signatures. Require `cargo test --locked recovery` to pass. _R3.1, R6.1_
- [x] **2.2** Integrate the signer behind a counted interface. Qualify each
  proof profile separately with independent known answers and verifier
  tests. Require `cargo test --locked signing` to report zero requests during
  estimation and one per newly signed operation. _R5, R6_
- [x] **2.3** Implement nonce reservations, signature accounting and a durable
  journal. Inject lost responses, restarts and reorgs. Require
  `cargo test --locked journal` to demonstrate safe retry and conflict handling. _R6, R7_
- [x] **2.4** Exercise the v0.8 backend with a local validating bundler.
  Require `make pq-interop` and `make core-execution CORE_PROFILE=5646`
  and `make core-execution CORE_PROFILE=6772` to confirm first and repeat
  transfers, rotation, exact ERC-20 effects, failed execution and receipt matching. _R3, R5–R7_

## 3. Statics

- [x] **3.1** Pin SDK and contract revisions. Generate independent calldata
  fixtures for all constituent counts, amount widths, reward masks and both
  conversion directions. Require `cargo test --locked statics_vectors` to
  match every byte and reject malformed inputs. _R8.1–2_
- [x] **3.2** Add block-pinned quotes, approval and effect checks. Exercise a
  stale preset, locked balance, impaired exit and an incomplete workflow with
  a surviving allowance. Require `cargo test --locked statics_quotes` to pass. _R4, R7, R8_
- [x] **3.3** Rehearse purchase, reward claim and sale, then USDG credit,
  extension and repayment on an isolated fork. Require
  `cargo test --locked --features statics-fork statics_settlement` to
  reconcile balances and liabilities. Record single-step size failures. _R7, R8_

See [Statics validation and reproduction](statics.md).

## 4. Compact execution

- [ ] **4.1** Compare real operation sizes and gas across accounts and allowance
  states. Add account methods only where existing execution falls short.
  Require `cargo test --locked execution_budget` to cover declared limits. _R3, R4_
- [ ] **4.2** For any new atomic approval path, test token return behavior,
  exact spending, cleanup and rollback. Require an isolated 16-asset purchase
  with one signature and no residual allowance before advertising that
  capability. Record actual receipt and gas evidence. _R4, R6, R8_

## 5. Second product

- [ ] **5.1** Add DMM readiness, action, minimum tip and settlement fixtures.
  Require `cargo test --locked dmm` to handle the buy-to-buyback transition
  and competing executors without product-specific changes in Core. _R2, R9.1_

## 6. Delegation

- [ ] **6.1** Expose read, plan and propose scopes to agents. Add independent
  authorization with budget reservations, expiry and revocation before
  enabling delegated execution. Require `cargo test --locked policy` to
  reject unseen targets, altered calls and out-of-scope outcomes. _R5, R9.2_

## 7. Client parity

- [ ] **7.1** Add versioned native bindings and compare golden plans and
  errors across Rust, CLI and Dart. Require `cargo test --locked bindings`
  and `flutter test` in their respective projects to pass. _R1, R9.3_
- [ ] **Checkpoint** Restore a disposable CLI account on a second client,
  review an agent-proposed purchase, authorize it once, claim and sell,
  restart and reconcile. Confirm a DMM proposal uses the same planner.
  Report which profiles, providers and environments actually passed. _R1–R9_
