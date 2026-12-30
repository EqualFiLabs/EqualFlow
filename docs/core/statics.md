# Statics in EqualFlow Core

Use `statics::StaticsAdapter` with Core's `plan` and `inspect` functions. The
host chooses a verified `Market` and supplies `Facts` and `QuoteInput` from the
same canonical block hash, chain and wallet as the Core snapshot. Include the
actual token allowances for each planned spender. The adapter commits the
observations, routes, quote, and final call bytes in the usual plan. The host
owns the RPC transport, canonical block lookup, deployment verification,
simulation and authorization.

- Compact mint and extension spend the individual constituents through the
  Diamond. Redemption uses spendable shares and a separate entry point for
  explicitly accepted impairment. Reward bit zero selects the basket token.
  Bits one through sixteen select the ordered constituents.
- Zap purchases spend USDG through the zap. Zap sales spend unlocked basket
  shares and require the recorded distributor permission. A router purchase
  spends USDG through the router. A router sale prefunds shares through the
  Diamond. The router delivers to the paying wallet.
- USDG borrowing calls the Diamond using the sell-direction preset. Extension
  and repayment call the Diamond using the buy-direction preset and approve
  the zap. Only the borrower can extend, and the deadline is bounded by
  maturity. Repayment can be paid by another wallet. Impaired repayment
  excludes impaired legs and requires explicit consent.

Preset paths stay in the review. The contract call carries the directional
route hash and an empty route array. An explicit inline route remains a
separate choice. Core derives aggregate and per-leg limits independently using
SDK rounding. On each execution attempt, `verify_ready` checks the original
canonical block and current account, facts, balances relevant to share spend,
loan and allowance observations. Its result is the first ready envelope only.
The host must still simulate the exact calls and obtain authorization.

`reconcile` checks the execution frame with its chain, sender, nonce, wrapper,
logs and before/after balances and credit state. Feed it evidence after the
host has matched the canonical receipt, operation identity and required
confirmations. It reports the actual quote amount, reward payouts, loan state
and residual allowances. When the first operation of a split only approves
spend, the action remains pending. A fresh snapshot and plan must precede
further authorization. The host can show the remaining allowance and offer a
separately authorized revocation.

The Rust adapter contract now takes `Candidate.allowances` as a vector.
Existing serialized plans retain `allowance` for their first allowance and
include `additional_allowances` only when needed. Use
`PlanBody::allowances()` to iterate both fields. Core keeps the product
action together, uses existing account batch support for approvals, and
reports a size error if even an ordered approval or action step exceeds its
envelope ceiling.

## Revisions and byte vectors

- Statics contracts [e7b3cab09d9653a6de4c3b321a3e1562e40d230f](https://github.com/EqualFiLabs/statics/tree/e7b3cab09d9653a6de4c3b321a3e1562e40d230f)
- Statics SDK [20f9624be4f4db45adf1b201269604fc406ec99b](https://github.com/EqualFiLabs/statics-sdk/tree/20f9624be4f4db45adf1b201269604fc406ec99b)

Run from `core/`.

```sh
cargo test --locked statics_vectors
cargo test --locked statics_quotes
```

CI regenerates the fixture using Node 22.22.0 and the SDK's checked-in npm
lockfile. Rust compares bytes across all sixteen constituent counts and all
32 packed widths. The fixture also contains an SDK-generated SHA-256 digest
of the calldata for all 262,124 valid reward masks. The digest streams raw
calldata in ascending constituent count and numeric mask order.

To regenerate the vectors from the root, check out the SDK revision above at
`core/target/statics-m3/sdk` and run:

```sh
npm --prefix core/target/statics-m3/sdk ci --ignore-scripts
npm --prefix core/target/statics-m3/sdk run build
node scripts/statics-vectors.mjs core/target/statics-m3/sdk core/tests/fixtures/statics/vectors.json
```

## Isolated fork settlement

Use Foundry v1.9.0 and a configured `ROBINHOOD_MAINNET` archive RPC. Run from
`core/`.

```sh
cargo test --locked --features statics-fork statics_settlement -- --nocapture
```

Enabling the fixture requires the archive endpoint and fails when a
prerequisite is missing. The test prepares the exact upstream contract
revision and its dependencies in ignored build storage. It compiles with
upstream compiler settings, IPFS bytecode metadata and CBOR enabled. It reads
Robinhood mainnet chain 4663 at L2 block 91,275,907
(`0x02e02a12d59e8291e0a55b72c67187857514d55a3291c3c0b21e7ec2c9a7756f`) and
checks the historical USDG, PoolManager and quoter runtime identities.
The local Statics deployment uses the real AAPL and META underlying pools at
that block.

Each profile completes purchase, holder reward claim, partial sale, USDG
borrow, extension and full repayment. The fixture funds test USDG and the
reward reserve, warps forward for reward eligibility and explicitly clears
leftover approvals between independent actions. The Rust bridge consumes
actual on-fork quotes, balances, logs and liability reads. Rust produces the
account wrapper sent into the Foundry EVM and checks that each conversion
settles for its quoted USDG amount. Foundry runs in a disposable fork with
synthetic block identities for local mutations. The harness observes
execution-frame logs and state, with a disposable wallet implementing the
account execution ABI. These checks establish protocol settlement and account
calldata compatibility. Core's separate Milestone 2 harness covers signed
UserOperations, EntryPoint inclusion and bundler receipt matching.

## 16-constituent envelope limits

Measured with four-byte packed limits, tagged signatures, a 152-byte creation
payload for first operation and no paymaster. All sizes are bytes for the
complete encoded v0.8 operation. The limit is 8,192 bytes.

| Profile | Action | First | Repeat |
| --- | --- | ---: | ---: |
| 5,646 | Bounded approval and preset buy | 7,264 | 7,104 |
| 6,772 | Bounded approval and preset buy | 8,384 | 8,224 |
| 6,772 | Preset buy with sufficient allowance | 8,032 | 7,872 |
| 6,772 | Bounded approval and USDG loan extension | 8,352 | 8,192 |

When a large-profile purchase requires approval, an atomic plan fails before
signing. A user who allows dependent steps can approve first, but the
purchase still requires a refreshed quote and authorization. A tighter
policy can reject an operation that fits the standard ceiling. Envelope
measurements establish byte-limit fit. The fork rehearsal executes two
constituents with both proof profiles; the 16-constituent table comes from
offline measurement.
