import 'dart:convert';
import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:bip32/bip32.dart' as bip32;
import 'package:bip39/bip39.dart' as bip39;
import 'package:crypto/crypto.dart';
import 'package:ffi/ffi.dart';
import 'package:web3dart/crypto.dart' as eth;
import 'package:web3dart/web3dart.dart';

typedef _KeyNative = Int32 Function(Pointer<Uint8>, Pointer<Uint8>);
typedef _Key = int Function(Pointer<Uint8>, Pointer<Uint8>);
typedef _SignNative = Int32 Function(
    Pointer<Uint8>, Pointer<Uint8>, Pointer<Uint8>);
typedef _Sign = int Function(Pointer<Uint8>, Pointer<Uint8>, Pointer<Uint8>);

Uint8List _native(Uint8List seed, Uint8List? digest) {
  if (seed.length != 32 || (digest != null && digest.length != 32)) {
    throw ArgumentError('A 32-byte seed and digest are required.');
  }
  final lib = DynamicLibrary.open('libequalflow_mobile.so');
  return using((arena) {
    final key = arena<Uint8>(32);
    key.asTypedList(32).setAll(0, seed);
    final outputSize = digest == null ? 32 : 7740;
    final output = arena<Uint8>(outputSize);
    try {
      final int status;
      if (digest == null) {
        status = lib.lookupFunction<_KeyNative, _Key>('equalflow_public_key')(
            key, output);
      } else {
        final message = arena<Uint8>(32);
        message.asTypedList(32).setAll(0, digest);
        status = lib.lookupFunction<_SignNative, _Sign>('equalflow_sign')(
            key, message, output);
      }
      if (status != 0) throw StateError('Post-quantum signer failed.');
      return Uint8List.fromList(output.asTypedList(outputSize));
    } finally {
      key.asTypedList(32).fillRange(0, 32, 0);
    }
  });
}

String hex(List<int> bytes) => eth.bytesToHex(bytes, include0x: true);
Uint8List bytes(String hex) => eth.hexToBytes(hex);
String word(BigInt value) {
  if (value.isNegative || value.bitLength > 256) {
    throw RangeError('Value exceeds uint256.');
  }
  return value.toRadixString(16).padLeft(64, '0');
}

class HybridKeys {
  final EthereumAddress owner;
  final String publicKey;
  final Uint8List _ec;
  final Uint8List _pq;
  HybridKeys._(this.owner, this.publicKey, this._ec, this._pq);

  static Future<HybridKeys> restore(String phrase) => Isolate.run(() {
        final words = phrase.trim().split(RegExp(r'\s+')).join(' ');
        if (words.split(' ').length != 12 || !bip39.validateMnemonic(words)) {
          throw const FormatException('Enter a valid 12-word recovery phrase.');
        }
        final root = bip39.mnemonicToSeed(words);
        try {
          final ec = bip32.BIP32
              .fromSeed(root)
              .derivePath("m/44'/60'/0'/0/0")
              .privateKey!;
          final pq = Uint8List.fromList(Hmac(sha256, root)
              .convert(utf8.encode('EqualFlow/mobile/leanSPHINCS/c4474ed4/v1'))
              .bytes);
          return HybridKeys._(
              EthPrivateKey(ec).address, hex(_native(pq, null)), ec, pq);
        } finally {
          root.fillRange(0, root.length, 0);
        }
      });

  Future<String> sign(Uint8List digest) => Isolate.run(() {
        final pq = _native(_pq, digest);
        final ec = eth.sign(digest, _ec);
        return '0x${word(ec.r)}${word(ec.s)}${ec.v.toRadixString(16)}${hex(pq).substring(2)}';
      });
}
