# EqualFlow Core requirements

## Introduction

EqualFlow Core is an embeddable Rust library for EqualFi applications and agents.
A caller specifies an outcome and limits. Core prepares a reviewable plan, obtains
authority for a particular execution, and reconciles its effects. The first
milestone ends at an offline plan. Later milestones add execution and product
integrations. See the [design](design.md) and [delivery plan](tasks.md).

## Glossary

- An **intent** names an outcome, account, network and constraints.
- A **snapshot** records the state and capabilities used to plan at a specific block.
- A **candidate** is one adapter-proposed way to satisfy an intent.
- A **plan** commits to the inputs, selected calls, permissions, costs or size
  bounds, expected effects and dependencies.
- A **step** requires one independently authorized operation. Multiple calls
  inside an atomic step succeed or revert together.
- An **execution** is one finalized signed submission. **Settlement** compares
  its confirmed effects with the plan.

## Requirements

### R1. Portable planning

As an application developer, I want one planning API across products so that
every client makes the same decision.

1. Given identical versioned input and adapter revisions, Core SHALL return the
   same ordered plan and commitment, or the same structured rejection.
2. Offline planning and inspection SHALL require no secret, signer, network,
   wall clock or mutable global configuration.
3. The CLI SHALL expose machine-readable capabilities, planning and inspection.
   Invalid requests SHALL fail with a nonzero exit and a stable error category.
   Unknown versions, fields and out-of-range amounts SHALL fail closed.

### R2. Product adapters

As a product developer, I want to add protocol behavior without changing shared
account, signing or submission code.

1. An adapter SHALL describe concrete calls, financial effects, required
   permissions and execution constraints. It SHALL receive no signer authority.
2. Core SHALL support native and ERC-20 transfers with exact integer amounts.
   An additional adapter SHALL be testable through the same public interface.
3. The plan SHALL distinguish contract-enforced constraints, local decisions
   and simulated or expected outcomes. Clients SHALL preserve that distinction.

### R3. Account capabilities and transaction limits

As an account holder, I want incompatible operations rejected before I sign.

1. Core SHALL identify the chain, account, deployment state, EntryPoint,
   account execution methods and proof profile used for planning. Supplied
   capabilities SHALL be distinguished from independently verified state.
2. For EntryPoint v0.8, Core SHALL size each complete ABI-encoded packed
   UserOperation including creation data when required, account calls,
   paymaster data and the full profile signature length. It SHALL enforce
   the lower of 8,192 bytes and any stricter configured ceiling.
3. If no permitted strategy fits, Core SHALL reject the request without
   silently changing the account, proof profile, recipient or user bounds.

### R4. Permissions and dependencies

As an owner, I want to know which approvals survive an action and what can
happen if a later step fails.

1. Core SHALL avoid redundant approvals and describe each required token,
   spender, amount and potential residual allowance. An ordinary token
   transfer SHALL require no approval. Unlimited approval SHALL never be inferred.
2. If atomicity is required, Core SHALL produce one compatible atomic step or
   reject. Otherwise, a split SHALL expose ordered dependencies, partial
   completion risk and which steps require refreshed state before execution.
3. Execution SHALL check token return behavior and allowance transitions,
   including zero-first requirements. Temporary approval SHALL require
   verified cleanup semantics and explicit treatment of existing allowances.

### R5. Review and authorization

As a reviewer, I want to authorize the economic action and the operation
that implements it.

1. Inspection SHALL reconstruct the plan and reject any inconsistent material
   field or commitment. A matching commitment SHALL confer no spending authority.
2. Before signing, Core SHALL verify identities, chain, current state, expiry,
   nonce, permissions, fees and exact calls against trusted policy. It SHALL
   simulate the assembled action and present the maximum exposure, expected
   effects and applicable guarantees.
3. Changes to authorized fields SHALL require renewed authorization.
   Independent agent policy SHALL reject unknown calls and outcomes beyond
   delegated authority even when a simulation predicts a permitted result.

### R6. Signing, recovery and submission

As an owner, I want consistent account recovery and bounded use of my signing key.

1. Recovery SHALL reproduce the account from its pinned derivation, account
   manifest and rotation state. An obsolete owner key SHALL fail verification.
2. Estimation SHALL use a public profile-specific dummy signature. Core SHALL
   request one signature per finalized operation, verify it locally and persist
   the signed bytes before submission. An ambiguous signing result SHALL
   suspend automatic signing retries.
3. Core SHALL coordinate nonce and signing-request reservations across active
   writers or refuse concurrent signing. Key usage SHALL respect profile limits
   across restarts, rotation and device recovery.

### R7. Settlement and restart

As an operator, I want to resume an interrupted workflow without duplicating a payment.

1. Core SHALL persist submission state and reconcile chain, EntryPoint, sender,
   nonce, operation hash, execution status and financial effects. Inclusion alone
   SHALL NOT count as success.
2. After an ambiguous send, Core SHALL reconcile before retrying identical
   signed bytes. A conflicting nonce or reorganization SHALL block dependent
   steps until resolved.
3. Partial completion SHALL expose confirmed effects, residual permissions,
   pending work and recovery options. Core SHALL refresh quotes, account
   state and authorization for dependent operations.

### R8. Statics

As a basket holder, I want to buy, manage and exit a basket from a single account.

1. The adapter SHALL match pinned SDK calldata for one through sixteen assets,
   including compact mint, redemption, impaired redemption, loan extension,
   conversion and reward masks. It SHALL distinguish spendable and locked shares.
2. Preset quotes SHALL expose reviewed routes and bind the directional preset
   hash, per-leg limits, aggregate limit, receiver and deadline. Stale presets
   SHALL require a fresh quote. A missing preset SHALL NOT trigger an
   unreviewed route change.
3. The adapter SHALL reconcile USDG purchases and sales, holder rewards,
   borrowing, extension and repayment against actual balances, credit state
   and emitted events. An impaired exit SHALL require explicit consent.

### R9. Product independence and clients

As a product owner, I want the same Core to support a wallet and a market executor.

1. A DMM adapter SHALL plan against vault readiness, cycle, step, possible
   actions and minimum tip without changing shared planner logic.
2. An observer, planner or proposer SHALL have no execution authority. A
   delegated executor SHALL be limited by independently enforced policy.
3. Rust, CLI and native bindings SHALL agree on commitments, amounts, decisions
   and errors. The public versioned interface SHALL keep custody secrets out
   of serialized plans, logs and agent responses.
