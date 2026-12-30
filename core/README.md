# EqualFlow Core

EqualFlow Core builds and inspects deterministic transaction plans from caller-supplied, block-pinned data. The Rust library accepts typed adapters. The CLI ships with native and ERC-20 transfers.

## Run the examples

Run these commands from this directory with Rust 1.96.0.

```sh
cargo run --locked --bin equalflow -- capabilities
cargo run --locked --bin equalflow -- plan examples/native-transfer.json > native-plan.json
cargo run --locked --bin equalflow -- inspect native-plan.json
cargo run --locked --bin equalflow -- plan - < examples/erc20-transfer.json
```

The examples use synthetic snapshots, factory data and addresses. Pass `-` to read either a request or a saved plan from standard input. Successful commands print JSON to standard output. A failed command exits nonzero and prints a JSON error with a stable `code` to standard error.

## Request schema

Version 1 uses `schema_version`, `snapshot`, `policy` and `intent`.

- Supply the chain ID, block number and hash, canonical EntryPoint v0.8 address, sender, nonce and deployment state. Counterfactual accounts require the factory address and factory calldata. Declare the account's supported execution methods and the proof profile. Supply the packed paymaster bytes as `0x` for a self-funded operation.
- Encode uint256 values as decimal strings without signs or leading zeros, except `"0"`. Use 20-byte addresses, 32-byte block hashes, and whole hexadecimal bytes with a `0x` prefix. The planner normalizes hex digits to lowercase. Version 1 accepts up to 256 distinct token and spender allowance observations and the CLI reads up to 1 MiB of JSON.
- Choose `require_atomic` or `allow_dependent_steps`. Enable `allow_exact_approval` to authorize a proposed bounded approval in the plan. A positive `max_user_operation_bytes` applies when below the 8,192-byte ceiling. Use `null` for the standard ceiling.
- Use intent kind `native_transfer` with `recipient` and `amount`. Use `erc20_transfer` with an additional `token`. Both reference intents transfer from the sender's own balance. Amounts are in the asset's smallest units.

## Read a plan

The prepared envelope includes the account calldata, optional initialization bytes and ABI size. Size comes from encoding one complete EntryPoint v0.8 `PackedUserOperation` tuple, including the outer offset, all fixed-width gas slots, all dynamic lengths and padding, packed paymaster bytes and the full tagged signature-sized placeholder. Gas fields use zero bytes for sizing. The 5,646-byte proof profile, 6,772-byte sizing model, and separately qualified 6,772-byte release all use a one-byte zero tag. Plan evidence covers offline byte size. Gas, current account state, token return behavior, economic effects and bundler admission require execution-stage validation.

A planned step contains the envelope for review. A `refresh_required` step describes its prerequisite, calls, expected effects and modeled repeat size. After confirming the prerequisite, refresh the block-pinned facts and replan the dependent action. Account batch support declares EVM rollback when a subcall reverts. Token return values and resulting allowances require separate verification.

The planner uses an observed sufficient allowance as supplied. Otherwise a zero observation and explicit consent can produce one exact approval. An insufficient nonzero observation requires a separately authorized reset. `possible_remaining_allowance` gives a conservative upper bound based on the observed or proposed amount. A separately planned approval can survive interruption before the action.

## Commitment and inspection

The JSON document has a `plan` body and a `commitment`. The commitment is SHA-256 over ASCII `EqualFlow/Core/Plan/v1`, one zero byte and the compact UTF-8 JSON of the `plan` body. Object keys are sorted lexicographically at every level, array order is preserved and byte fields and numeric strings use the canonical forms above. The digest uses lowercase `0x`-prefixed hex.

[The golden native transfer plan](examples/native-transfer.plan.json) has commitment `0x433f687ed0976180ac5b8e896512a7f197e5d2f7e976cdc71750ee92fbe96bdf`. Inspection rebuilds the request with the registered adapter and compares the full plan and commitment. A complete replacement can produce a different valid plan. Compare the resulting commitment with a trusted review when binding an external authorization.

## Add a Rust adapter

Implement `Adapter` with a stable name, revision and typed serializable intent. Return an ordered group of calls, typed expected effects, any allowance requirement and whether approval and action must stay atomic. For a required allowance, describe exactly one matching spend effect for the snapshot sender. Core checks those fields, plans approval when permitted and applies account capabilities and size limits. Keep the adapter deterministic for a fixed intent, snapshot and revision. The host application selects trusted adapters and provides all pinned state.

## Validate

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The byte-for-byte fixtures in `tests/fixtures` were generated with `cast calldata` for the account wrappers and `cast abi-encode` for the packed tuple. Tests use the frozen fixtures and the offline CLI directly.

## Execute on the local v0.8 fixture

The Unix Rust library exposes `execution::Executor` and the `V08` backend for
self-funded native transfers, exact ERC-20 transfers of explicitly enabled
tokens, and owner rotation. The CLI remains an offline planner. The library
accepts a trusted transport, independently approved review, release manifest,
and signer. The release pairs the deployed account with one proof width. The
qualified `lean_sphincs_6772` release has a distinct identity from the offline
`lean_sphincs_6772_model` sizing profile.

1. Open the existing `Journal`, or explicitly create a private ledger for
   fresh custody. Enroll each key with an authoritative count of previous
   requests. Restore the latest ledger together with recovered key material.
2. Recover using the original public key and CREATE2 salt. Core recomputes
   the counterfactual proxy address and compares it with the factory. For an
   existing account, it verifies the runtime, implementation, verifier, and
   current owner. A rotated key still uses the original recovery descriptor.
3. Prepare a transfer from a rebuilt plan, or prepare a rotation to a specific
   public key. Review the exact operation, expected effect, validity window,
   and fee and total exposure caps. Return the review digest only after the
   independent approval decision. Core checks the exact call and EIP-712
   digest against EntryPoint and re-simulates current state before signing.
4. Request a signature, then submit and reconcile by the journal operation
   identifier. The EntryPoint digest is the separate operation hash. Signing
   requests are counted before any signer call. A lost response requires a
   lookup of the original proof via `recover_signing`. An uncertain send
   requires a canonical event, bundler lookup and current nonce check before
   Core can replay the same persisted bytes. Confirmation requires matching
   identity, canonical receipt, execution result, and effect evidence.

Each qualified profile uses its own full-length, all-nonzero dummy proof
with a zero tag. The local backend adds 4,000 gas to each quote and up to
140,000 further verification gas within the 499,999 verification ceiling.
The dummy can exit early. The fixture records the measured verifier and
account validation gas for each proof width. Native effects use the exact
value-bearing execution frame. ERC-20 effects also require an explicit ABI `true` return, the exact token event and matching balance deltas across the inclusion
block. Additional transfers involving those token balances in the same block
can make settlement disputed.

Trusted custody must keep one authoritative journal for each key across all
writers and devices. The ledger assumes a private local filesystem supporting
exclusive POSIX locks, atomic rename and file/directory sync. Its checksum
checks accidental corruption. Restoring stale copies, relying on a second
ledger for the same key or signing outside the tracked custody host can lose
request accounting. Keep separate seeds for separate proof profiles. The
standard request ceilings are 340,000 for 5,646 bytes and 130,687 for 6,772
bytes. Ambiguous and invalid signing responses consume requests.

The trusted approval window prevents Core from signing or resending after
expiry. The account does not enforce that window onchain, so a previously
submitted operation may settle later. Pending, disputed, conflicting and
reorganized steps hold the account's next signing reservation. Core v0.8
execution accepts a disposable chain ID and requires a genesis pin, canonical
block reads, Geth `eth_simulateV1` and `callTracer`, and validating Rundler.
The fixture uses loopback ports, local-only seeds, and disposable journals.

See the pinned [interop fixture](../integrations/pq-interop/README.md) for
setup, profile pins, and exact reproduction commands.


## Statics

The Rust library supports compact Statics actions, reviewed preset and inline
routes, bounded approvals, USDG credit and settlement checks. See the
[Statics integration guide](../docs/core/statics.md) for pinned sources,
reproduction commands and the 16-constituent envelope limits.
