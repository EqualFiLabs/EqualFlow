import 'package:flutter_test/flutter_test.dart';
import 'package:pqc_wallet/models/token.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  Map<String, dynamic> registry() => {
        'chainIds': {'base': 8453, 'baseSepolia': 84532},
        'permit2': {
          '8453': '0x000000000022D473030F116dDEE9F6B43aC78BA3',
        },
        'tokens': [
          {
            'symbol': 'USDC',
            'name': 'USD Coin',
            'decimals': 6,
            'features': {'erc2612': false, 'permit2': true},
            'addresses': {
              '8453': '0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913',
            },
          },
        ],
      };

  test('loads token registry', () async {
    final registry = await ChainTokens.load();
    expect(registry.chainIdBase(), 8453);
    expect(registry.chainIdBaseSepolia(), 84532);
    expect(registry.tokenAddress('USDC', 8453),
        '0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913');
    expect(registry.tokenAddress('USDC', 84532),
        '0x036CbD53842c5426634e7929541eC2318f3dCF7e');
  });

  test('rejects duplicate symbols regardless of case', () {
    final raw = registry();
    (raw['tokens'] as List).add({
      'symbol': 'usdc',
      'name': 'USD Coin',
      'decimals': 6,
      'features': {'erc2612': false, 'permit2': true},
      'addresses': {'8453': '0x4200000000000000000000000000000000000006'},
    });
    expect(() => ChainTokens(raw), throwsFormatException);
  });

  test('rejects missing or malformed symbols', () {
    for (final symbol in ['', ' USDC']) {
      final raw = registry();
      (raw['tokens'] as List).first['symbol'] = symbol;
      expect(() => ChainTokens(raw), throwsFormatException);
    }
    final missingSymbol = registry();
    (missingSymbol['tokens'] as List).first.remove('symbol');
    expect(() => ChainTokens(missingSymbol), throwsFormatException);
  });

  test('accepts uint8 decimals and rejects invalid values', () {
    for (final decimals in [0, 255]) {
      final raw = registry();
      (raw['tokens'] as List).first['decimals'] = decimals;
      expect(() => ChainTokens(raw), returnsNormally);
    }
    for (final decimals in [-1, 256, 6.5, '6']) {
      final raw = registry();
      (raw['tokens'] as List).first['decimals'] = decimals;
      expect(() => ChainTokens(raw), throwsFormatException);
    }
  });

  test('rejects malformed and zero token addresses', () {
    for (final address in [
      '0x1234',
      '0x${List.filled(40, 'g').join()}',
      '0x${List.filled(40, '0').join()}',
      '0x833589FCD6EDB6E08f4f06f8f219cA9a4ba62F14',
    ]) {
      final raw = registry();
      (raw['tokens'] as List).first['addresses'] = {'8453': address};
      expect(() => ChainTokens(raw), throwsFormatException);
    }
  });

  test('rejects missing token addresses or token list', () {
    final noAddresses = registry();
    (noAddresses['tokens'] as List).first.remove('addresses');
    expect(() => ChainTokens(noAddresses), throwsFormatException);
    final badChainId = registry();
    (badChainId['tokens'] as List).first['addresses'] = {
      'base': '0x4200000000000000000000000000000000000006',
    };
    expect(() => ChainTokens(badChainId), throwsFormatException);
    expect(() => ChainTokens({}), throwsFormatException);
  });

  test('rejects invalid chain IDs and Permit2 address', () {
    final badChain = registry();
    badChain['chainIds'] = {'base': '8453', 'baseSepolia': 84532};
    expect(() => ChainTokens(badChain), throwsFormatException);

    final badPermit2 = registry();
    (badPermit2['permit2'] as Map)['8453'] = '0x1234';
    expect(() => ChainTokens(badPermit2), throwsFormatException);
  });

  test('rejects invalid token name and feature values', () {
    final badName = registry();
    (badName['tokens'] as List).first['name'] = '';
    expect(() => ChainTokens(badName), throwsFormatException);

    final badFeature = registry();
    (badFeature['tokens'] as List).first['features'] = {'permit2': 'true'};
    expect(() => ChainTokens(badFeature), throwsFormatException);
  });
}
