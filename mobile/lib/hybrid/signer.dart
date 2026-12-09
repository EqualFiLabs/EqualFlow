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

abstract interface class HybridSigner {
  EthereumAddress get owner;
  String get publicKey;
  Future<String> sign(Uint8List digest);
}

// web3dart returns a minimally encoded public key; Ethereum hashes both 32-byte coordinates.
bool matchesOwner(EthereumAddress owner, Uint8List digest, Uint8List raw) {
  if (raw.length < 65 ||
      digest.length != 32 ||
      (raw[64] != 27 && raw[64] != 28)) {
    return false;
  }
  final r = eth.bytesToUnsignedInt(raw.sublist(0, 32)),
      s = eth.bytesToUnsignedInt(raw.sublist(32, 64));
  if (s <= BigInt.zero ||
      s >
          BigInt.parse(
              '7fffffffffffffffffffffffffffffff5d576e7357a4501ddfe92f46681b20a0',
              radix: 16)) {
    return false;
  }
  final recovered = eth.ecRecover(digest, eth.MsgSignature(r, s, raw[64]));
  final padded = Uint8List(64)..setRange(64 - recovered.length, 64, recovered);
  return EthereumAddress.fromPublicKey(padded) == owner;
}

Future<bool> verifyHybrid(EthereumAddress owner, String publicKey,
        Uint8List digest, String signature) =>
    Isolate.run(() {
      if (digest.length != 32 ||
          !RegExp(r'^0x[0-9a-fA-F]{15610}$').hasMatch(signature)) {
        return false;
      }
      final raw = bytes(signature), pk = bytes(publicKey);
      if (pk.length != 32 || (raw[64] != 27 && raw[64] != 28)) return false;
      if (!matchesOwner(owner, digest, raw)) return false;
      final check = DynamicLibrary.open('libequalflow_mobile.so')
          .lookupFunction<_SignNative, _Sign>('equalflow_verify');
      return using((arena) {
        final key = arena<Uint8>(32),
            message = arena<Uint8>(32),
            sig = arena<Uint8>(7740);
        key.asTypedList(32).setAll(0, pk);
        message.asTypedList(32).setAll(0, digest);
        sig.asTypedList(7740).setAll(0, raw.sublist(65));
        return check(key, message, sig) == 0;
      });
    });

class HybridKeys implements HybridSigner {
  @override
  final EthereumAddress owner;
  @override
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

  @override
  Future<String> sign(Uint8List digest) => Isolate.run(() {
        final pq = _native(_pq, digest);
        final ec = eth.sign(digest, _ec);
        return '0x${word(ec.r)}${word(ec.s)}${ec.v.toRadixString(16)}${hex(pq).substring(2)}';
      });
}
