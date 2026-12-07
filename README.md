# PQCWallet

Monorepo for the PQCWallet project, bringing together on-chain smart contracts and a cross-platform mobile app in preparation for post-quantum cryptography.

## Packages

- `smart-contracts` – Solidity contracts built with Foundry.
- `mobile` – Flutter application for iOS and Android.
- `docs` – Project documentation.
- `ops` – Operational scripts and configuration.

## Digest semantics (canonical)

- Wallet verifies WOTS over `userOpHash`.
- Aggregator attests EIP-712 with `pqcSigDigest = keccak256(wotsSig||wotsPk||confirm||propose)`.
- Atomic rotation; `nonce = WOTS index`.

```
sig =
  ecdsaSig[65] ||
  wotsSig[2144] ||       // 67 * 32
  wotsPk[2144]  ||       // 67 * 32
  confirmNextCommit[32] ||
  proposeNextCommit[32]  // total = 4417 bytes
```

## Post-quantum signing CLI

Run `make pq-smoke` from the repository root on Unix with Make, Python 3.9+, rustup
and Foundry v1.9.0 on PATH. Rustup and Foundry resolve the pinned Rust 1.96.0
and solc 0.8.30 toolchains on first use. The command creates a disposable key,
signs a fresh 32-byte digest, verifies it in Rust and on a private Prague Anvil
node, and checks six rejection cases. It prints key generation and signing
times, calldata byte counts, verifier execution gas and full transaction receipt
gas. The reference vector takes 125,302 execution gas and 333,250 transaction
gas with the pinned via-IR build. Fresh inputs can produce different gas totals.

To use the CLI directly, build it with `cargo build --release --locked` from
`pq-cli`. From that directory:

```sh
d=$(mktemp -d)
digest=0x030a11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dc
target/release/equalflow-pq keygen --key "$d/key" --public-key "$d/pk"
target/release/equalflow-pq sign --key "$d/key" --digest "$digest" --out "$d/sig"
target/release/equalflow-pq verify --public-key "$d/pk" --digest "$digest" --signature "$d/sig"
```

The input is exactly `0x` followed by 64 hex digits. The CLI signs the decoded
bytes directly. The public key is 32 raw bytes (16-byte public seed followed by
16-byte root), and the signature is 7,740 raw bytes. Verification exits 0 for a
valid signature, 1 for an invalid signature and 2 for an input or I/O error.

The disposable private key is plaintext, with ASCII header
`EqualFlow/leanSPHINCS/c4474ed4/v1`, one LF and a 32-byte OS-random seed. Its
directory must be owned by the user and mode 0700. Key generation creates files
at mode 0600 and refuses existing output names. Remove the disposable directory
when finished. The profile has a lifetime bound of 2³⁰ messages per key. The CLI
does not track usage across key copies.

This experimental profile pins [EthLib](https://github.com/ethereum/EthLib/tree/c4474ed422d83b6b735ef802ee43960abe1b788f/EthLib/Cryptography/Sphincs)
and [leanVM](https://github.com/leanEthereum/leanVM/tree/92a97c919b2f2d6fe09853090b6b23f781ecec07/crates/lean_sphincs)
from draft EIP-8504. The Solidity library and wrapper come from the
[matching MIT implementation](https://github.com/CruzMolina/lean-sphincs-evm/tree/284c36c21bc7bf38a3f68a506193c98eaffeefd3/src).

## Local hybrid ERC-4337 transfer

Run `make pq-userop-smoke` with the signing CLI prerequisites above and access to
GitHub for the checksum-pinned EntryPoint release. The command creates disposable
ECDSA and leanSPHINCS keys, funds a transfer-only fixture on a fresh Prague Anvil
chain, and submits one native transfer through EntryPoint v0.6.0. An unlocked
local EOA submits the bundle. Both signers sign the exact 32 bytes returned by
`getUserOpHash`. The v0.6 unpacked UserOperation carries
`r[32] || s[32] || v[1] || leanSPHINCS[7740]`, with low-s ECDSA and v = 27 or 28.

The harness downloads the official release artifact (SHA-256
`467954685b0e8d3bbf980b8a9d67d729b2063d1c868705938bfcc5bb4bb60b42`).
Its creation code, runtime template, and metadata reproduce from the published
input with solc 0.8.17, London, via IR, and 1,000,000 optimizer runs.
Anvil simulates the constructors and installs their resulting code and storage,
including EntryPoint's SenderCreator. The hybrid account uses the same compiler
profile as the standalone verifier. All submissions go to that ephemeral node.
[EntryPoint release](https://github.com/eth-infinitism/account-abstraction/blob/abff2aca61a8f0934e533d0d352978055fddbd96/deployments/mainnet/EntryPoint.json)
and [compiler input](https://github.com/eth-infinitism/account-abstraction/blob/abff2aca61a8f0934e533d0d352978055fddbd96/deployments/mainnet/solcInputs/a4c52f0671aad8941c53d6ead2063803.json).

A pass requires a successful UserOperationEvent matching the hash and account,
an exact 0.001 ETH transfer, and a single nonce increment. Changing the recipient
or amount, omitting either signature, or making just one signature invalid must
produce AA24 at the original nonce. Replaying the successful bundle must produce
AA25. Every rejection preserves the account deposit, nonce and tracked balances.

Output includes standalone verifier execution and receipt gas on the same digest,
gas inside the account validation frame (including prefunding), full handleOps
calldata bytes, EntryPoint's per-operation gas accounting, and transaction receipt
gas. EntryPoint accounting includes the supplied preVerificationGas allowance.
The receipt measures the entire one-operation transaction on Prague. The smoke
covers direct local submission. Bundler mempool admission and public deployment
are outside its scope.

## EntryPoint v0.9 and strict bundler smoke

Run `make pq-bundler-smoke` with the CLI prerequisites above and a local Docker
engine. The harness publishes ephemeral Anvil and Alto RPC ports on loopback,
generates separate disposable account and executor keys, and prepares a native
transfer of 0.001 ETH. To exercise only the direct transfer, run
`python3 -B scripts/pq-bundler-smoke --direct`.

The fixture installs the canonical EntryPoint and SenderCreator runtime code,
including constructor immutables, and sets their post-construction nonces on
Prague Anvil. Their SHA-256 digests are pinned. Both runtimes require a Sourcify
exact match. This uses the addresses from the
[v0.9.0 release](https://github.com/eth-infinitism/account-abstraction/releases/tag/v0.9.0).
The account signs the 32-byte EIP-712 digest from the packed v0.9 operation
using the same hybrid signature format as the v0.6 smoke.

The first submission calls `handleOps` directly. The second uses a fresh nonce,
requests an estimate with both signatures, finalizes gas limits and signs again.
Alto has its own funded executor and strict tracing enabled. Success requires
an accepted operation hash matching EntryPoint, a successful bundler receipt,
a matching on-chain event and executor transaction, one nonce increment, the
exact recipient balance change and gas settlement. The harness prints account
validation gas, operation accounting, calldata size, and transaction receipt gas.

Docker builds the local image from the pinned Alto v1.2.8 manifest. The
[Dockerfile](ops/alto/Dockerfile) checks the original validator checksum and
applies the [decoder patch](ops/alto/decoder.patch) for the EntryPoint
`DelegateAndRevert` simulation result. Build and run require no registry push.
The smoke also signs a transfer from an unstaked test account that reads the
block number during validation. The same signed bytes must produce a successful
EntryPoint event in simulation and an Alto `-32502` rejection naming `NUMBER`.
The test checks the nonce, deposit, and balances after rejection.
[Upstream decoder issue](https://github.com/pimlicolabs/alto/issues/810).
