import 'dart:convert';
import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:bip39/bip39.dart' as bip39;
import 'package:crypto/crypto.dart';
import 'package:ffi/ffi.dart';
import 'package:web3dart/crypto.dart' as eth;

const pqSignatureBytes = 7740;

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
    final outputSize = digest == null ? 32 : pqSignatureBytes;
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

abstract interface class PqSigner {
  String get publicKey;
  Future<String> sign(Uint8List digest);
}

Future<bool> verifyPq(String publicKey, Uint8List digest, String signature) =>
    Isolate.run(() {
      if (digest.length != 32 ||
          signature.length != 2 + 2 * pqSignatureBytes ||
          !RegExp(r'^0x[0-9a-fA-F]+$').hasMatch(signature)) {
        return false;
      }
      final raw = bytes(signature), pk = bytes(publicKey);
      if (pk.length != 32) return false;
      final check = DynamicLibrary.open('libequalflow_mobile.so')
          .lookupFunction<_SignNative, _Sign>('equalflow_verify');
      return using((arena) {
        final key = arena<Uint8>(32),
            message = arena<Uint8>(32),
            sig = arena<Uint8>(pqSignatureBytes);
        key.asTypedList(32).setAll(0, pk);
        message.asTypedList(32).setAll(0, digest);
        sig.asTypedList(pqSignatureBytes).setAll(0, raw);
        return check(key, message, sig) == 0;
      });
    });

class PqKeys implements PqSigner {
  @override
  final String publicKey;
  final Uint8List _pq;
  PqKeys._(this.publicKey, this._pq);

  static Future<PqKeys> restore(String phrase) => Isolate.run(() {
        final words = phrase.trim().split(RegExp(r'\s+')).join(' ');
        if (words.split(' ').length != 12 || !bip39.validateMnemonic(words)) {
          throw const FormatException('Enter a valid 12-word recovery phrase.');
        }
        final root = bip39.mnemonicToSeed(words);
        try {
          final pq = Uint8List.fromList(Hmac(sha256, root)
              .convert(utf8.encode('EqualFlow/mobile/leanSPHINCS/c4474ed4/v1'))
              .bytes);
          return PqKeys._(hex(_native(pq, null)), pq);
        } finally {
          root.fillRange(0, root.length, 0);
        }
      });

  @override
  Future<String> sign(Uint8List digest) =>
      Isolate.run(() => hex(_native(_pq, digest)));
}
