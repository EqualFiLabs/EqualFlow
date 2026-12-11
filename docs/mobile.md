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

For an interactive development session with the original EqualFlow account, run `python3 -B scripts/mobile-smoke --device SERIAL --run` from the repository root. Create a disposable wallet. Use `cast rpc --rpc-url http://127.0.0.1:PORT anvil_setBalance ADDRESS 0xde0b6b3a7640000` with the printed Anvil port and the displayed receive address. This credits one local ETH. The chain is discarded when the session ends. This milestone targets Android debug builds on chain 31337.

## Default Ethlabs account

Run `make pq-ethlabs-smoke DEVICE=emulator-5554` for the Android wallet or `make pq-ethlabs-smoke` for the Dart service on Linux. Use the Flutter, Rust, Foundry and Docker prerequisites above. Initialize Flutter packages in `mobile` before the first host run. The target initializes the pinned Ethlabs submodule and its two Solidity dependencies. Ethlabs is the default for fresh app storage. When the app finds a saved original EqualFlow wallet it selects that profile. Use the original launcher, `python3 -B scripts/mobile-smoke --device SERIAL --run`, to supply its factory and Alto endpoint. That launcher also selects the original profile when restoring on fresh storage.

The CLI creates the Ethlabs proxy on its first ETH transfer through stock Rundler v0.11.0 and EntryPoint v0.9. The replacement signer generates a new independent 12-word phrase. After backup confirmation, Android displays its public key. The command-line client signs a self-call to rotate the owner to that public key. The restore inputs are the **original account address and the replacement phrase**. Deriving a new account address from the rotated key would strand the original account. Restore checks the proxy, implementation, proof verifier, current owner and disabled ECDSA recovery before saving the backup. Restored transfers use the same Rust signer through the Android native library and wrap its raw proof with the Ethlabs type byte `0x00`.

The smoke verifies successful EntryPoint events at one address, the recipient's exact balance increases, and rejection of a new transfer signed by the retired owner at the next unused nonce. On an installation that still has the retired phrase, choose **Restore wallet**, enter the existing PIN, the replacement phrase, and the original account address already saved on that device. After PIN entry, the app checks any retained operation journal against the chain. Confirmed, reverted or superseded transfers are cleared before restore; unresolved operations still block replacement. A confirmed local rotation must finish installing its journaled backup through **Unlock**. The app checks the replacement key against the active on-chain owner before saving it. A fresh installation still needs the original address and replacement phrase. Android backs up the replacement phrase and clears operation journals with durable secure-storage writes. Android CI uses separate secure-storage namespaces to exercise fresh restore and in-place replacement of a retired backup, then sends from the in-place restored wallet. Only the replacement **public** key is handed to the CLI. The host variant exercises the transfer service with the Linux Rust library. Android CI also creates a fresh Ethlabs wallet, restores its phrase before deployment and sends the first transfer through the pinned factory. CI runs the original EqualFlow Android smoke as well.

On the disposable local fixture, build the Ethereum CLI signer and generate its original `key` and `pk` in a private directory with `equalflow-pq keygen`. The local transaction client accepts the chain and bundler loopback ports, the factory, the Rust signer executable and that key directory. For example, using those values in shell variables:

```sh
python3 -B scripts/ethlabs_wallet.py --chain-port "$CHAIN_PORT" --bundler-port "$BUNDLER_PORT" \
  --factory "$FACTORY" --signer "$SIGNER" --keys "$KEY_DIR" send "$RECIPIENT" 1000000000000000
python3 -B scripts/ethlabs_wallet.py --chain-port "$CHAIN_PORT" --bundler-port "$BUNDLER_PORT" \
  --factory "$FACTORY" --signer "$SIGNER" --keys "$KEY_DIR" rotate "$BACKED_UP_PUBLIC_KEY"
```

Start the default Android local wallet with `python3 -B scripts/ethlabs-smoke --device SERIAL --run`. Choose **Create wallet** and back up the phrase. The app derives the address from the pinned factory. The first transfer creates the account with ECDSA recovery unset. To restore before key rotation, enter the phrase and leave the address blank. The CLI key directory identifies the original salt-zero account on this fixture. On mobile, choose **Prepare replacement key**, save the phrase and original address, and supply only the displayed public key to the CLI after checking it. Once rotation settles, use **Restore wallet** with those two backup inputs.

The profile uses the unmodified Ethlabs `SimpleSphincsAccount`, factory, proxy and verifier at commit `d4d93bcfccb1dc2e85bbdd462ac960af2152e344`. The build uses solc 0.8.33, Prague, via IR, 200 optimizer runs and embedded IPFS metadata. It retains Foundry build info, replays the Standard JSON and checks artifact metadata before exercising the proxy. The local account supports the ERC-4337 path. For the frame-helper constructor argument the fixture uses the internal-only Solidity `FrameOps` library, whose dispatcher rejects calls. Native frame transactions and ECDSA recovery are outside this experiment. The build pins are specific to this fixture and upstream describes its contracts as unaudited. [Ethlabs source](https://github.com/ethlabs-org/PQAI-Accounts/tree/d4d93bcfccb1dc2e85bbdd462ac960af2152e344)

### Release contract record

The shipped [Ethlabs release manifest](../mobile/assets/ethlabs-release.json) records the upstream commit, network, factory and proof verifier addresses and runtime Keccak-256 hashes. It also records the implementation and proxy hashes. The app checks the factory, implementation and verifier before accepting a new address. For a deployed account, it checks the proxy, active implementation, verifier and owner against the pinned profile.

Each release tag retains the manifest bundled with that release. If the deployment or build changes, update the manifest with the exact address and runtime hash pairs and run the smoke against that build. The current record is for the deterministic **local Prague chain, chain ID 31337**. Its addresses identify the disposable fixtures installed by the test harness.

### Receiving and checking a transfer

Unlock the wallet to see its ETH balance and receive address. **Copy address** copies the public address. **Show receive QR** displays an Ethereum payment URI with the local chain ID. After funding the wallet, tap **Refresh balance**. Before the first send, the approval dialog explains that the maximum network fee includes account creation.

The wallet stores the signed operation before contacting the configured bundler. **Submitted. Awaiting confirmation.** means the bundler returned the expected operation hash. **Submission unconfirmed** means the app could not establish that the bundler accepted it. Check the receipt after reconnecting. If the nonce is still available, **Resubmit same transfer** sends the saved fields and signature to the same bundler. The app checks chain status on unlock and before retrying. A successful EntryPoint event is what confirms payment.

The Android smoke creates and restores an unfunded Ethlabs wallet, checks the receive controls, and sends twice on a disposable chain. It drops the second submission response after stock Rundler accepts it, recreates the wallet screen with the same secure storage, and retries. The test checks that both requests were identical, the recipient received exactly two transfers and the wallet nonce advanced twice.

### Rotate the signing key on Android

After the first transfer deploys the wallet, unlock it and tap **Rotate signing key**. Write down the new phrase and the existing wallet address. Enter all 12 replacement words to verify the backup. Review the maximum network fee, then confirm with your PIN. The current key signs an Ethlabs self-call to rotate the owner.

The app saves the signed operation and replacement phrase together in Android secure storage before submission. The current backup stays available until confirmation. After reconnecting or unlocking, the app checks the EntryPoint receipt and the account's onchain owner. Once both match the rotation, the replacement phrase becomes the current backup. Keep the address with the new phrase for a fresh restore.

The Android smoke verifies that a wrong backup cannot advance to approval. It drops the rotation response after Rundler accepts it and reopens the wallet before and after the receipt is visible. It then restores the replacement phrase and original address in fresh secure storage and sends ETH. The retired signer must fail at that same unused nonce.
