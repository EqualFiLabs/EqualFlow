# Base token registry

`mobile/assets/tokens.base.json` is bundled by `mobile/pubspec.yaml`. `ChainTokens.load()` validates it before returning token data; the mobile test suite loads the bundled asset in CI.

Each token needs a unique symbol, a non-empty name, an integer decimal count from 0 to 255, boolean feature flags, and at least one address. Token and Permit2 addresses must use the EIP-55 checksum and a declared chain ID. The registry declares Base mainnet (8453) and Base Sepolia (84532).

Verify token addresses against the issuer's published addresses before editing the registry. The USDC addresses here come from [Circle's USDC contract address list](https://developers.circle.com/stablecoins/usdc-contract-addresses). Run `cd mobile && flutter test test/token_model_test.dart` after changes.

This static validation does not prove that an address has contract code on-chain or that its token metadata is accurate.
