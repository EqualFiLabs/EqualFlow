# Local Android ETH wallet

EqualFlow shows one receive address. A 12-word English BIP39 phrase with an empty passphrase restores the leanSPHINCS signer. The 32-byte leanSPHINCS seed is HMAC-SHA256 with the 64-byte BIP39 seed as key and the UTF-8 string `EqualFlow/mobile/leanSPHINCS/c4474ed4/v1` as message. Changing the derivation label, factory address or account creation code changes the recovered address. The PQ-only factory produces a new receive address for a phrase used with the earlier dual-signature prototype. The app stores the phrase in Android encrypted storage after backup acknowledgment and requests a wallet PIN to unlock and send.

The device computes the CREATE2 address from the pinned account creation code, the PQ public key, the v0.9 EntryPoint and the configured factory. It verifies the factory runtime hash against the local chain. Fund the smart-account address before its first send. On the first operation, EntryPoint calls the factory through SenderCreator and deploys the account. Later operations use the same address and omit creation data.

The app displays the recipient, amount and maximum fee before authorization. It builds the EntryPoint EIP-712 digest locally and signs it with leanSPHINCS. The operation signature contains exactly 7,740 raw bytes from the pinned Rust implementation. Before submission the app verifies the proof against the PQ public key. Strict Alto accepts submissions through `eth_sendUserOperation`. The app tracks the operation hash across restarts and checks the EntryPoint event in the chain receipt for the operation hash, sender, nonce and execution success. If submission is interrupted, it can resubmit the exact signed bytes at the same nonce after PIN confirmation. The only spending action is native ETH transfer. No private key import, raw transaction signing, token approvals or WalletConnect methods are exposed.

For the current ETH transfer, the ABI-encoded packed UserOperation measures 8,352 bytes during account creation and 8,288 bytes on subsequent sends. Both exceed the [ERC-7562 canonical mempool limit](https://eips.ethereum.org/EIPS/eip-7562) of 8,192 bytes. The mobile client also requests 2,000,000 verification gas on creation. Local Alto acceptance demonstrates this development configuration.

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
