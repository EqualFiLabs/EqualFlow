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
