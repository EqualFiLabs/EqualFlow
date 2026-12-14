# leanSPHINCS interoperability harness

Run from the EqualFlow repository root on Linux x86-64 with Docker, Git, Python 3.12+, rustup, and Foundry v1.9.0.

```sh
git submodule update --init --depth 1 -- integrations/ethlabs/pqai
git -C integrations/ethlabs/pqai submodule update --init --depth 1 -- lib/account-abstraction lib/openzeppelin-contracts
make pq-interop PROFILE=5646 ENTRYPOINT=0.8
```

`make pq-interop` selects the same pair by default. The smoke uses fresh local keys and a disposable chain with loopback RPC ports. The supported command takes no public endpoints, keys, or broadcast options. The passing command prints first and repeat results and writes a JSON report to `integrations/pq-interop/out/interop-5646-*/report.json`. CI runs this same command.

## Pins and encodings

- [5646 profile](profiles/5646.json) pins the Rust crate, generated Solidity verifier, EthLabs source, independent reference vector, compiler and EntryPoint allocation.
- The Rust signer and account both verify the EntryPoint's 32-byte digest followed by four zero bytes. The public key consists of two left-aligned 18-byte words in the Solidity ABI. The UserOperation signature consists of the `0x00` type byte followed by the 5,646-byte proof.
- The reference seed and digest in the manifest were evaluated with `keygen(seed, STANDARD)` and `sign(secret_key, digest + bytes(4))` from the independently implemented upstream Python reference. The harness checks the full public key and SHA-256 of the full proof, then verifies it in Rust and Solidity. It also checks the changed digest, wrong key, and rejection of the original proof length. [Reference implementation](https://github.com/ethereum/lean-sphincs/blob/e03316dff00781c6e11a9ddaba15d3f6b63a87d5/evm/sphincs.py)
- [The EthLabs patch](contracts/ethlabs-5646.patch) is applied to a build copy of the pinned account and factory. It preserves the ERC-1967 proxy and SenderCreator deployment path. A second key word extends the factory arguments from `(bytes32,address,uint256)` to `(bytes32,bytes32,address,uint256)`. The patch adapts initialization, owner keys, and proof verification for the new widths, and disables ECDSA recovery and frame transactions.
- The EthLabs submodule's account-abstraction dependency supplies account-side source interfaces and base code. The executable EntryPoint comes from the separately pinned Offchain Labs v0.8 genesis allocation. Geth starts that code at the canonical address with its matching SenderCreator. The harness checks code and linkage and independently computes the v0.8 EIP-712 domain for local chain ID 31337. [EntryPoint v0.8 release](https://github.com/eth-infinitism/account-abstraction/releases/tag/v0.8.0)
- The [7740 profile](profiles/7740.json) is a size-only control. The harness ABI-encodes the old EthLabs account's first and repeat UserOperations using the original factory ABI and pinned proof bytes, yielding 8,480 and 8,352 bytes. This control is never submitted.

## What passes

The local Geth v1.16.7 chain activates Prague at genesis. Geth supplies the tracing expected by stock Rundler v0.11.0's v0.8 validator, which runs with `--network dev`.

For each transfer, the harness calls `eth_estimateUserOperationGas` with a dummy signature consisting of the `0x00` tag and 5,646 nonzero `0xff` bytes. It sets the gas limits before signing the final UserOperation hash. The harness counts Rust `sign` invocations, requires zero during estimation and exactly one per transfer, and records each count in `signingRequests`. The reference vector uses a separate test key and counter.

The harness submits via `eth_sendUserOperation`, compares the bundler receipt with the matching EntryPoint event, verifies transfer and fee accounting, checks the initialized proxy, and observes nonces `0 → 1 → 2`. It requires specific bundler rejections for the dummy signature, a modified proof, a changed transfer at the current nonce, and an included nonce replay.

The signed first and repeat operations must measure 6,432 and 6,272 packed ABI bytes, within the 8,192-byte budget. The command records raw quotes and signed gas limits. It adds 4,000 gas to each quote and allows up to 140,000 extra verification gas because the verifier can reject the dummy proof early. The signed verification gas stays below 500,000, and the recorded validation trace must fit the signed limit. These limits are assertions in the harness. [ERC-7562](https://eips.ethereum.org/EIPS/eip-7562)

The report includes local key generation and signing elapsed time, the raw and tagged signature lengths, packed UserOperation size, account creation and verifier gas, operation gas, and bundle gas. Compilation uses solc 0.8.39, Prague, optimizer runs 200, via IR, and IPFS/CBOR metadata. The build directory retains the source inputs, pinned compiler, Standard JSON, and artifacts. Before any local transaction, replay must reproduce creation code, runtime code and metadata from that input, and the expected metadata trailer must be present.

The profile is experimental. These results cover local admission and settlement against the pinned stock bundler. Hosted provider admission, production custody and mobile integration require separate validation. To evaluate a later leanSPHINCS revision, add separate pins and adapt the signer encoding, account patch, and reference vector together before extending the profile selector.
