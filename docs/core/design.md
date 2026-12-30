# EqualFlow Core design

## Overview

Use a deterministic Rust planner with a narrow adapter boundary. Keep external
reads, decisions, user authorization and execution separate. An application can
inspect an offline plan before installing any signer. The [requirements](requirements.md)
define the guarantees at each boundary. The [milestones](tasks.md) sequence them.

## Architecture

```mermaid
flowchart LR
    Client[CLI, native app or agent] --> Intent
    Reads[Block-pinned reads] --> Snapshot
    Intent --> Adapter[Product adapter]
    Snapshot --> Adapter
    Adapter -->|Candidates| Planner[Core planner]
    Snapshot --> Planner
    Planner -->|Committed plan| Review[Inspect and simulate]
    Review --> Authority[Owner or independent policy]
    Authority --> Signer[Isolated signer]
    Signer --> Journal[Durable journal]
    Journal --> Backend[Execution backend]
    Backend --> Settlement[Receipt and effects]
    Settlement --> Journal
    Settlement -->|Next step| Reads
```

### Key decisions

1. Start with an independent Cargo workspace under `core/`. A library and CLI
   suffice initially. Split modules into crates only when consumers or isolation
   require it. Keep the existing signing CLI and mobile account unchanged.
2. Expose a deterministic adapter from typed intent and immutable state to
   candidates. Trusted host code registers adapters. An untrusted request cannot
   supply executable plugins or substitute a signing backend.
3. Model account capabilities per release. Never assume a factory, verifier,
   key format or signature size can be exchanged on an existing account.
4. Reuse the interoperability harness as a source of execution fixtures.
   Its v0.8 profile uses a 5,646-byte proof plus a one-byte tag. The 6,772-byte sizing model stays separate from the local release with a
   separately qualified 6,772-byte proof and one-byte tag. Both release
   profiles use pinned Geth and validating Rundler. Hosted admission needs
   its own qualification.

## Components and interfaces

| Component | Input | Output and authority |
| --- | --- | --- |
| Read provider | Deployment manifest, block identity, account | Immutable snapshot. Failover must resolve the same chain and block hash. |
| Product adapter | Typed action and snapshot | Candidate calls, spend bounds, effects, approval requirements and settlement checks. No keys. |
| Planner | Candidates, capabilities and constraints | Ordered steps or a structured reason that no candidate qualifies. |
| Inspector | Serialized plan and registered adapter | Recomputed plan, including derived fields, checked against the original. |
| Simulator | Prepared calls and full account envelope | Current predicted effects, gas quote and explicit limitations. |
| Authority | Final operation, reviewed plan, scope and budget | One-use grant bound to a particular execution. |
| Executor | Grant and finalized operation | Verified signature, durable journal record and submission result. |
| Reconciler | Journal, canonical receipt and adapter checks | Confirmed effects, disputes or remaining work. |

The first three CLI commands are `equalflow capabilities`, `equalflow plan`
and `equalflow inspect`. Planning accepts JSON and produces a self-contained
document. Inspection accepts that document. Neither command broadcasts.
Later clients can expose the same operations through asynchronous C ABI handles
and versioned JSON. Keep owner authorization outside the agent process.

## Data models

| Record | Material fields |
| --- | --- |
| Request | Schema version, product action and exact raw amounts, constraints, state and capability evidence |
| Snapshot | Chain and block identity, sender, deployment state, creation bytes, nonce, EntryPoint, account and signing profiles, adapter-specific facts |
| Candidate | Ordered calls with target, value and data, required allowances, expected effects and invariants |
| Plan | Request, selected steps, dependency order, permission changes, size and cost evidence when available, commitment |
| Execution | Plan commitment, step, revision, exact operation hash and bytes, authorization reference, nonce, attempt state |
| Settlement | Execution identity, canonical block, result, actual fees, balance and permission changes, unresolved discrepancies |

Use decimal strings for full-width token quantities, byte-exact addresses and
hex payloads. Reject ambiguous or out-of-range representations. Define the
commitment over a domain-separated, deterministic serialization of the
versioned plan excluding its own digest. Exclude ambient time, locale and
random identifiers. Publish test vectors with the implementation. A party
can replace and rehash an entire plan. Authority must compare the commitment
with a trusted review and independently verify the final operation.

## Planning algorithm

1. Validate the schema, account profile and snapshot. In offline mode all
   state is caller-supplied. In execution mode, resolve the trusted release
   manifest, account implementation, owner, factory and verifier identities.
2. Obtain deterministic candidate order from the adapter. Decode calls and
   reject contradictions with the intent. Native transfers carry value.
   ERC-20 transfers call the token directly. Neither requires a spender.
3. Where a spender is required, reuse sufficient allowance or propose a
   bounded change. Distinguish exact approval from temporary approval.
   Exact approval can leave a balance when the realized debit is smaller.
   Reject unsupported approval transitions. Prefer an atomic strategy where
   allowed. Split only when permitted and record every prerequisite.
4. Encode each candidate using the account's actual execution ABI. For v0.8
   measure `abi.encode(PackedUserOperation)` as a single tuple including its
   offset, dynamic lengths and padding. Include creation data only on the
   first undeployed step. Include paymaster bytes and the entire tagged
   dummy signature. Fixed-width gas fields may be zero for offline sizing.
   Recompute after finalization. Enforce [ERC-7562 LIM-010](https://eips.ethereum.org/EIPS/eip-7562)
   and any smaller local bound. Never truncate data to fit.
5. Discard candidates that violate authority, atomicity, account capabilities
   or limits. Prefer fewer signatures, then lower comparable costs when
   available, then a deterministic tie-break. No fee comparison is implied
   by a size-only plan. An unavailable capability is an explicit rejection.
6. Return a reviewable snapshot. Any later step depending on confirmed state
   is provisional. Re-read and replan after the prerequisite settles.

## Execution and recovery

After planning, run the exact account action from the real sender. Estimate
via the [bundler RPC](https://eips.ethereum.org/EIPS/eip-7769) using a public
dummy proof. Measure verification slack separately for each profile because
dummy verification can terminate early. Check validation gas, call gas,
pre-verification gas, funding and maximum cost separately from byte size.

Reserve the nonce and key request in durable storage before using a signer.
Bind the user's grant to the chain, account, EntryPoint, nonce, call bytes,
fees, validity, permissions and plan revision. Sign the actual EntryPoint
digest with the pinned profile. Verify locally and persist the exact signed
operation before submission. A lost signing response requires reconciliation
with the signer. A lost submission response requires a lookup by operation
hash and nonce. A replacement needs a fresh grant and signing reservation.

```mermaid
stateDiagram-v2
    Planned --> Simulated
    Simulated --> Authorized
    Authorized --> Signed
    Signed --> Submitted
    Submitted --> Unknown
    Unknown --> Submitted: identical bytes after reconciliation
    Unknown --> Included
    Submitted --> Included
    Included --> Reverted
    Included --> Disputed
    Included --> Settled
    Settled --> Unknown: reorganization
```

Store sensitive execution bytes separately from shareable plans. Retain
successful and failed steps, even when a later step expires. Only release a
dependency after the configured confirmation threshold and effect checks.
Record remaining approvals and offer a separately authorized revocation.

## Product boundaries

**Statics.** Match the TypeScript SDK with independent Rust builders. Pack
one minimum-width byte followed by unsigned big-endian amounts of that width
in basket order. Use the basket token at reward bit zero and constituent
positions one through sixteen. A preset transmits the hash of the reviewed
ABI-encoded routes with an empty route array. Keep the actual paths for
review. Bind limits separately. For direct mint the Diamond spends constituents.
For zap purchases the zap spends USDG. For zap sales it spends unlocked
basket shares and needs distributor authorization. Check actual spender and
allowance for each credit or router action independently. Use
[the Statics integration guide](statics.md) for the market and snapshot
boundary, SDK vectors, fork settlement and envelope breakdown.

**DMM.** Consult vault readiness and simulate before proposing an advance.
An elapsed trading window can change a buy into a buyback with the same
cycle and step. Reject a buy-only grant if the contract can execute either.
Use the minimum-tip entry point for a positive tip floor. Reconcile credited
tips independently of gas and withdrawals.

## Correctness properties and tests

| Property | Regression evidence | Requirements |
| --- | --- | --- |
| Same inputs produce identical decisions | Golden CLI and Rust plans, mutated request, step and commitment | R1, R5.1 |
| Calls preserve authority and economics | Native and ERC-20 ABI vectors, independent adapter, invalid spender and allowance transitions | R2, R4 |
| Every step fits its declared envelope | Independent ABI encoder, first and repeat operations, 32-byte padding boundaries, exact ceiling and overflow | R3 |
| Signing never occurs during planning or estimation | Signer counts, pinned known answers, changed bytes, key rotation and interrupted signer | R5, R6 |
| Settlement survives interruption | Restart at each journal transition, duplicate send, execution revert, stale nonce and reorg fixtures | R7 |
| Product constraints survive optimization | SDK parity, expired routes, bitmap payouts, DMM action change and cross-client plans | R8, R9 |

Report offline serialization, simulation, local inclusion, fork settlement and
hosted admission separately. Running the first milestone proves only offline behavior.
