# EqualFlow

EqualFlow’s local ETH wallet uses EntryPoint v0.9. Every outgoing transfer requires one layered leanSPHINCS signature over the operation digest. The Android app creates and restores the smart account from a 12-word backup. Receiving ETH requires only its address.

See [the mobile wallet guide](docs/mobile.md) for the device smoke test and local setup.

For an opt-in Robinhood testnet deployment of the pinned Ethlabs account stack, see the [testnet release guide](docs/ethlabs-testnet-deployment.md). The shipped release record remains a local-chain fixture.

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

## Local PQ ERC-4337 transfer

Run `make pq-userop-smoke` with the signing CLI prerequisites above and access to
GitHub for the checksum-pinned EntryPoint release. The command creates a disposable
leanSPHINCS key, funds a transfer-only fixture on a fresh Prague Anvil
chain, and submits one native transfer through EntryPoint v0.6.0. An unlocked
local EOA submits the bundle. The account signs the exact 32 bytes returned by
`getUserOpHash`. The UserOperation carries the raw 7,740-byte proof.

The harness downloads the official release artifact (SHA-256
`467954685b0e8d3bbf980b8a9d67d729b2063d1c868705938bfcc5bb4bb60b42`).
Its creation code, runtime template, and metadata reproduce from the published
input with solc 0.8.17, London, via IR, and 1,000,000 optimizer runs.
Anvil simulates the constructors and installs their resulting code and storage,
including EntryPoint's SenderCreator. The account uses the same compiler
profile as the standalone verifier. All submissions go to that ephemeral node.
[EntryPoint release](https://github.com/eth-infinitism/account-abstraction/blob/abff2aca61a8f0934e533d0d352978055fddbd96/deployments/mainnet/EntryPoint.json)
and [compiler input](https://github.com/eth-infinitism/account-abstraction/blob/abff2aca61a8f0934e533d0d352978055fddbd96/deployments/mainnet/solcInputs/a4c52f0671aad8941c53d6ead2063803.json).

A pass requires a successful UserOperationEvent matching the hash and account,
an exact 0.001 ETH transfer, and a single nonce increment. Changing the recipient
or amount, omitting the proof, or corrupting the proof must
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
using the same raw leanSPHINCS signature format as the v0.6 smoke.

The direct checks create the first account through SenderCreator and send a repeat transfer. The Alto check uses a fresh nonce,
requests an estimate with the PQ signature, finalizes gas limits and signs again.
Alto has its own funded executor and strict tracing enabled. Success requires
an accepted operation hash matching EntryPoint, a successful bundler receipt,
a matching on-chain event and executor transaction, one nonce increment, the
exact recipient balance change and gas settlement. The harness prints account
validation gas, sender creation gas, operation accounting, calldata size, and transaction receipt gas.

Docker builds the local image from the pinned Alto v1.2.8 manifest. The
[Dockerfile](ops/alto/Dockerfile) checks the original validator checksum and
applies the [decoder patch](ops/alto/decoder.patch) for the EntryPoint
`DelegateAndRevert` simulation result. Build and run require no registry push.
The smoke also signs a transfer from an unstaked test account that reads the
block number during validation. The same signed bytes must produce a successful
EntryPoint event in simulation and an Alto `-32502` rejection naming `NUMBER`.
The test checks the nonce, deposit, and balances after rejection.
[Upstream decoder issue](https://github.com/pimlicolabs/alto/issues/810).

## Stock bundler compatibility

Run `make pq-bundler-compat` with the bundler-smoke prerequisites. The test starts a fresh Prague Anvil chain and the unmodified multi-architecture Rundler v0.11.0 release image pinned by digest. It checks the advertised EntryPoint and sends 0.001 ETH in each case. The small ECDSA control uses the upstream SimpleAccountFactory creation artifact with the local v0.9 EntryPoint constructor argument. The two PQ transfers use the same fresh EqualFlow key, wallet and recipient at successive nonces. The harness uses explicit local fee prices so estimation and admission can be tested independently of a wallet's fee-quote provider. [Rundler release](https://github.com/alchemyplatform/rundler/releases/tag/v0.11.0)

| Transfer | Packed ABI bytes | Canonical size rule | Observed stock Rundler admission |
|---|---:|---|---|
| ECDSA control with account creation | 800 | Fits | Accepted and settled |
| EqualFlow with account creation | 8,352 | 160 bytes over | Accepted and settled |
| EqualFlow repeat | 8,288 | 96 bytes over | Accepted and settled |

The target prints the gas quote, final signed limits, encoded size and admission outcome separately. Each accepted operation must have a matching EntryPoint event, successful execution, the expected ETH balance changes and a fee within its signed maximum. If the first PQ transfer is rejected, the harness directly executes that same signed operation on the disposable chain to prepare the repeat case and reports the changed admission result as a test failure. The existing patched-Alto smoke remains a separate comparison. Public operators can enforce the 8,192-byte rule even when this local Rundler release admits the same operation. [ERC-7562, LIM-010](https://eips.ethereum.org/EIPS/eip-7562#limitations)

The default Ethlabs wallet runs the EqualFlow CLI signer and restored mobile signer against one upstream account through stock Rundler. Use `make pq-ethlabs-smoke` on a Linux host or supply `DEVICE` for Android. [Restore and rotation instructions](docs/mobile.md#default-ethlabs-account)

Use `make pq-interop` to validate the pinned 5,646-byte leanSPHINCS development profile through stock Rundler and EntryPoint v0.8 on disposable Geth. [Interoperability harness](integrations/pq-interop/README.md)
