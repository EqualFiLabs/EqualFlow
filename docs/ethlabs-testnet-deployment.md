# Ethlabs Robinhood testnet release

The checked-in `mobile/assets/ethlabs-release.json` describes a disposable local chain (`31337`). Do not change its chain ID or reuse its addresses as a public release. The scripts here deploy the pinned Ethlabs account contracts with mined transactions on Robinhood testnet (`46630`) and produce a separate manifest compatible with EqualSafe's `equalflow` destination profile.

## Prepare and rehearse

1. Initialize `integrations/ethlabs/pqai` and its `lib/account-abstraction` and `lib/openzeppelin-contracts` submodules at the checked-in commits. Install the pinned Foundry toolchain and solc `0.8.33`.
2. Independently establish the runtime Keccak-256 hash of the canonical EntryPoint at `0x433709009b8330fda32311df1c2afa402ed8d009` on chain `46630`. Compare source or a trusted release record and more than one RPC. Set `ENTRYPOINT_RUNTIME_KECCAK` to that verified hash. The deployer refuses a different runtime.
3. Start a disposable Anvil fork of Robinhood testnet with chain ID `46630` using an RPC that serves the fork block's state. Run the script without `--broadcast` first. This compiles the pinned sources, checks the compiler profile, and prints the planned components without a transaction.
4. Run with `--broadcast --local-unlocked` against a loopback Anvil RPC only. The script deploys the proof verifier, ECDSA verifier, disabled-frame helper, and account factory. The factory creates its implementation. Each receipt is saved in `<output>.partial.json` as it is mined. The final manifest is written only after read-only verification succeeds. If a partial journal remains, inspect its transaction hashes before any retry; the script refuses to overwrite it.

```sh
python3 scripts/ethlabs_testnet_deploy.py \
  --rpc http://127.0.0.1:8545 \
  --entry-point-runtime-keccak "$ENTRYPOINT_RUNTIME_KECCAK" \
  --output /tmp/ethlabs-fork-release.json \
  --local-unlocked "$ANVIL_SENDER"

python3 scripts/ethlabs_testnet_deploy.py \
  --rpc http://127.0.0.1:8545 \
  --entry-point-runtime-keccak "$ENTRYPOINT_RUNTIME_KECCAK" \
  --output /tmp/ethlabs-fork-release.json \
  --local-unlocked "$ANVIL_SENDER" --broadcast

python3 scripts/ethlabs_release_verify.py \
  --rpc http://127.0.0.1:8545 \
  --manifest /tmp/ethlabs-fork-release.json
```

The verifier reads one snapshot block and checks the EntryPoint and SenderCreator, all four deployed components and their successful deployment receipts, the implementation link and immutables, and the code hashes. With `--wallet` and `--expected-owner-key`, it also checks a deployed proxy's implementation slot, current PQ owner, and disabled ECDSA recovery. The owner key must come from an independent trusted source; a wallet's own claim alone is insufficient.

Run `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s test -p 'test_ethlabs_*.py'` before review. Acceptance is a zero exit status, `OK` for all tests, a `verified: true` result for the fork manifest, and rejection of a deliberately wrong owner key. The release artifacts are the generated manifest and its four deployment transaction receipts; `*.partial.json` is a recovery journal, not a release artifact.

## Public testnet deployment

Use a dedicated, funded Foundry keystore account. Keep its private key and keystore password out of the repository and chat. Create the `deployments/` directory before running the command. The script requires a clean committed source tree for `--account --broadcast` and refuses non-`46630` chains. After review and explicit authorization to send public transactions:

```sh
python3 scripts/ethlabs_testnet_deploy.py \
  --rpc "$ROBINHOOD_TESTNET_RPC_URL" \
  --entry-point-runtime-keccak "$ENTRYPOINT_RUNTIME_KECCAK" \
  --output deployments/robinhood-testnet-46630-ethlabs.json \
  --account "$FOUNDRY_ACCOUNT" --broadcast

python3 scripts/ethlabs_release_verify.py \
  --rpc "$INDEPENDENT_ROBINHOOD_TESTNET_RPC_URL" \
  --manifest deployments/robinhood-testnet-46630-ethlabs.json
```

Review the generated manifest and transaction receipts, then commit and publish the manifest. A different RPC for the second command reduces dependence on the deployer's provider. Neither the deployment nor this verifier creates a wallet or proves PQ signature execution. Create a test wallet with a leanSPHINCS-signed EntryPoint operation through a compatible testnet bundler, then run `ethlabs_release_verify.py` again with its address and independently known current public key. Only then use that manifest, wallet, and key in EqualSafe. The mobile app's local release configuration is a separate integration task; publishing this manifest does not reconfigure the app.

The Ethlabs contracts are unaudited in the pinned upstream profile. This process is for testnet validation, not production custody.
