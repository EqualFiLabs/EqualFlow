# Local Android ETH wallet

EqualFlow shows one receive address. A 12-word English BIP39 phrase with an empty passphrase restores the leanSPHINCS signer. The 32-byte leanSPHINCS seed is HMAC-SHA256 with the 64-byte BIP39 seed as key and the UTF-8 string `EqualFlow/mobile/leanSPHINCS/c4474ed4/v1` as message. Changing the derivation label, factory address or account creation code changes the recovered address. The PQ-only factory produces a new receive address for a phrase used with the earlier dual-signature prototype. The app stores the phrase in Android encrypted storage after backup acknowledgment and requests a wallet PIN to unlock and send.

The device computes the CREATE2 address from the pinned account creation code, the PQ public key, the v0.9 EntryPoint and the configured factory. It verifies the factory runtime hash against the local chain. Fund the smart-account address before its first send. On the first operation, EntryPoint calls the factory through SenderCreator and deploys the account. The account pins that factory as its stateless verifier and supplies its own immutable public key on each validation. Later operations use the same address and omit creation data.

The app displays the recipient, amount and maximum fee before authorization. It builds the EntryPoint EIP-712 digest locally and signs it with leanSPHINCS. The operation signature contains exactly 7,740 raw bytes from the pinned Rust implementation. Before submission the app verifies the proof against the PQ public key. Strict Alto accepts submissions through `eth_sendUserOperation`. The app tracks the operation hash across restarts and checks the EntryPoint event in the chain receipt for the operation hash, sender, nonce and execution success. If submission is interrupted, it can resubmit the exact signed bytes at the same nonce after PIN confirmation. The only spending action is native ETH transfer. No private key import, raw transaction signing, token approvals or WalletConnect methods are exposed.

For the current ETH transfer, the ABI-encoded packed UserOperation measures 8,352 bytes during account creation and 8,288 bytes on subsequent sends. Both exceed the [ERC-7562 canonical mempool limit](https://eips.ethereum.org/EIPS/eip-7562) of 8,192 bytes. Local Alto acceptance demonstrates this development configuration.

## Transfer gas estimates

Before opening the approval dialog, the wallet calls `eth_estimateUserOperationGas` with the sender, nonce, transfer calldata and fee quote. It includes the factory fields only when the account needs deployment. A public placeholder fills all 7,740 signature bytes with nonzero data so the bundler prices the signature calldata before the user unlocks the signer. The wallet takes the returned call gas and pre-verification gas directly. The approved maximum fee uses the final three gas fields. The wallet signs those same fields after PIN confirmation and retains them on retry.

On the pinned shared verifier, a local Prague opcode trace measured 125,349 execution gas for the published valid proof and 65,145 for the all-`ff` placeholder against the same key and digest. The invalid proof can exit at the first WOTS layer. The wallet therefore adds up to 64,000 verification gas for the valid proof and reserves another 4,000 for validation slack. The final verification limit stays below 500,000. If the bundler estimate plus the 4,000 slack cannot fit, preparation stops before approval. When only part of the proof allowance fits, the wallet uses the remaining room. Strict admission still validates the real signed operation. RPC failures and unusable quotes stop the transfer.

Run `python3 -B scripts/mobile-smoke --host-test` to see the bundler estimate, signed verification limit and whole-bundle receipt gas for a first and repeat transfer. In one local run, Alto estimated 459,206 and 116,433 verification gas respectively. The signed limits were 499,999 and 184,433. Both transfers settled.

## Shared verifier measurements

A local Prague Anvil comparison used EntryPoint v0.9, solc 0.8.30, via IR and 200 optimizer runs. Both versions sent 0.001 ETH with the same disposable key, recipient and gas fields (700,000 verification gas on the first transfer and 400,000 on the repeat). Each version signed its own counterfactual address. Fresh signatures can change the calldata gas slightly.

| Measurement | Embedded verifier | Shared factory verifier |
|---|---:|---:|
| Wallet runtime bytes | 1,841 | 873 |
| One-time factory creation gas (simulated) | 648,823 | 785,285 |
| SenderCreator call gas on first transfer | 409,254 | 214,867 |
| Account validation gas on repeat transfer | 136,987 | 142,590 |
| First transfer, whole transaction receipt gas | 808,170 | 616,191 |
| Repeat transfer, whole transaction receipt gas | 339,030 | 339,270 |

Run `python3 -B scripts/pq-bundler-smoke --direct` to measure fresh first and repeat transfers with the fixed benchmark gas limits. The SenderCreator and validation figures are trace frames. Receipt gas includes the whole single-operation bundle and the Prague calldata floor.

## Run on an Android development device

Install Flutter 3.50.2, JDK 17, Android SDK 36, NDK 28.2.13676358, Docker, Python 3.9+, Foundry v1.9.0 and rustup. With the Android platform tools and Flutter on PATH, use the serial from `adb devices`. Gradle builds the signer for ARM64, ARMv7 and x86-64 using cargo-ndk.

```sh
(cd pq-cli && rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android)
cargo install cargo-ndk --locked --version 4.1.2
make pq-mobile-smoke DEVICE=emulator-5554
```

The smoke creates a disposable Prague chain, verifies the compiled account asset, and starts strict Alto. It uses ADB reverse forwarding for the two loopback ports and removes those forwards on exit. It drives Flutter on the device, writes a backup, restores in a fresh secure storage namespace, funds the receive address and checks the recipient's exact wei increase after a confirmed transfer. It also corrupts one byte of a full-size post-quantum proof and checks that the device makes zero bundler submissions. The Flutter unit suite also checks a signer failure and an ECDSA-only result before submission.

The Linux host equivalent, `python3 -B scripts/mobile-smoke --host-test`, exercises the same Dart signer and transfer service at nonces zero and one.

For an interactive development session, run `python3 -B scripts/mobile-smoke --device SERIAL --run` from the repository root. Create a disposable wallet. Use `cast rpc --rpc-url http://127.0.0.1:PORT anvil_setBalance ADDRESS 0xde0b6b3a7640000` with the printed Anvil port and the displayed receive address. This credits one local ETH. The chain is discarded when the session ends. This milestone targets Android debug builds on chain 31337.
