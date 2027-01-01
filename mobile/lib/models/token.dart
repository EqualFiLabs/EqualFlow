import 'dart:convert';
import 'package:flutter/services.dart' show rootBundle;
import 'package:web3dart/web3dart.dart';

final _addressPattern = RegExp(r'^0x[0-9a-fA-F]{40}$');
final _zeroAddressPattern = RegExp(r'^0x0{40}$');

void _validateAddresses(Object? value, Set<String> chainIds, String label,
    {bool requireOne = false}) {
  if (value is! Map || (requireOne && value.isEmpty)) {
    throw FormatException('Missing addresses for $label.');
  }
  for (final entry in value.entries) {
    if (!chainIds.contains(entry.key)) {
      throw FormatException('Unknown chain ID for $label: ${entry.key}.');
    }
    final address = entry.value;
    if (address is! String ||
        !_addressPattern.hasMatch(address) ||
        _zeroAddressPattern.hasMatch(address)) {
      throw FormatException('Invalid address for $label on ${entry.key}.');
    }
    try {
      if (address != EthereumAddress.fromHex(address).hexEip55) {
        throw FormatException('Invalid address for $label on ${entry.key}.');
      }
    } on ArgumentError {
      throw FormatException('Invalid address for $label on ${entry.key}.');
    }
  }
}

class ChainTokens {
  final Map<String, dynamic> raw;
  ChainTokens(this.raw) {
    final chains = raw['chainIds'];
    if (chains is! Map<String, dynamic> ||
        !chains.containsKey('base') ||
        !chains.containsKey('baseSepolia')) {
      throw const FormatException('Missing Base chain IDs.');
    }
    final chainIds = <String>{};
    for (final entry in chains.entries) {
      if (entry.key.isEmpty ||
          entry.value is! int ||
          entry.value <= 0 ||
          !chainIds.add(entry.value.toString())) {
        throw FormatException('Invalid chain ID: ${entry.key}.');
      }
    }
    _validateAddresses(raw['permit2'], chainIds, 'Permit2');

    final tokens = raw['tokens'];
    if (tokens is! List || tokens.isEmpty) {
      throw const FormatException('Token registry must contain a tokens list.');
    }

    final symbols = <String>{};
    for (final entry in tokens) {
      if (entry is! Map<String, dynamic>) {
        throw const FormatException('Token entry must be an object.');
      }
      final symbol = entry['symbol'];
      if (symbol is! String || symbol.isEmpty || symbol != symbol.trim()) {
        throw const FormatException('Token symbol must be non-empty.');
      }
      if (!symbols.add(symbol.toUpperCase())) {
        throw FormatException('Duplicate token symbol: $symbol');
      }
      final name = entry['name'];
      if (name is! String || name.trim().isEmpty) {
        throw FormatException('Invalid name for $symbol.');
      }
      final decimals = entry['decimals'];
      if (decimals is! int || decimals < 0 || decimals > 255) {
        throw FormatException('Invalid decimals for $symbol.');
      }
      _validateAddresses(entry['addresses'], chainIds, symbol,
          requireOne: true);
      final features = entry['features'];
      if (features is! Map<String, dynamic> ||
          features.values.any((value) => value is! bool)) {
        throw FormatException('Invalid features for $symbol.');
      }
    }
  }

  String? tokenAddress(String symbol, int chainId) {
    final t = (raw['tokens'] as List).firstWhere(
      (e) => e['symbol'] == symbol,
      orElse: () => null,
    );
    if (t == null) return null;
    return (t['addresses'] as Map)[chainId.toString()] as String?;
  }

  Map<String, dynamic>? token(String symbol) {
    return (raw['tokens'] as List)
        .cast<Map<String, dynamic>?>()
        .firstWhere((e) => e?['symbol'] == symbol, orElse: () => null);
  }

  bool feature(String symbol, String name) {
    final t = token(symbol);
    if (t == null) return false;
    return (t['features']?[name] ?? false) as bool;
  }

  String? permit2Address(int chainId) {
    return (raw['permit2'] as Map)[chainId.toString()] as String?;
  }

  int chainIdBase() => (raw['chainIds']['base'] as num).toInt();
  int chainIdBaseSepolia() => (raw['chainIds']['baseSepolia'] as num).toInt();

  static Future<ChainTokens> load() async {
    final source = await rootBundle.loadString('assets/tokens.base.json');
    return ChainTokens(jsonDecode(source) as Map<String, dynamic>);
  }
}
