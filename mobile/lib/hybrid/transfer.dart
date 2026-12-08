import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:http/http.dart' as http;
import 'package:web3dart/crypto.dart' as eth;
import 'package:web3dart/web3dart.dart';

import 'signer.dart';

const entryPoint = '0x433709009b8330fda32311df1c2afa402ed8d009';
const factoryCodeHash =
    '0x910836d2de5566383209bcfe33246a770994673b58ac66eb5aba15fab48d7ed9';
const localChain = 31337;
String _hash(String encoded) => hex(eth.keccak256(bytes(encoded))).substring(2);
String _textHash(String text) =>
    hex(eth.keccak256(Uint8List.fromList(utf8.encode(text)))).substring(2);
String _selector(String signature) =>
    '0x${_textHash(signature).substring(0, 8)}';
String _addr(String address) =>
    EthereumAddress.fromHex(address).hexNo0x.padLeft(64, '0');
String _qty(BigInt n) => '0x${n.toRadixString(16)}';

BigInt parseEth(String amount) {
  if (!RegExp(r'^\d{1,60}(\.\d{1,18})?$').hasMatch(amount)) {
    throw const FormatException(
        'Enter an ETH amount with up to 18 decimal places.');
  }
  final parts = amount.split('.');
  final result = BigInt.parse(
      parts.first + (parts.length == 2 ? parts.last : '').padRight(18, '0'));
  if (result <= BigInt.zero || result.bitLength > 256) {
    throw const FormatException('Invalid ETH amount.');
  }
  return result;
}

class Account {
  final String address;
  final String factory;
  final String factoryData;
  Account._(this.address, this.factory, this.factoryData);

  factory Account.predict(
      HybridKeys keys, String factory, String creationCode) {
    final owner = _addr(keys.owner.hex);
    final pk = keys.publicKey.substring(2);
    final initHash =
        _hash('${creationCode.trim()}${_addr(entryPoint)}$owner$pk');
    final predicted = _hash(
        'ff${EthereumAddress.fromHex(factory).hexNo0x}${word(BigInt.zero)}$initHash');
    return Account._('0x${predicted.substring(24)}', factory,
        '${_selector('createAccount(address,bytes32)')}$owner$pk');
  }
}

typedef Rpc = Future<dynamic> Function(String method, List<dynamic> params);

class RpcRejected implements Exception {
  final String method;
  final int? code;
  RpcRejected(this.method, this.code);
  @override
  String toString() => '$method rejected ($code).';
}

Rpc localRpc(int port) {
  // adb reverse maps only these loopback services into the Android device.
  final uri = Uri.parse('http://127.0.0.1:$port');
  return (method, params) async {
    final response = await http
        .post(uri,
            headers: {'Content-Type': 'application/json'},
            body: utf8.encode(jsonEncode({
              'jsonrpc': '2.0',
              'id': 1,
              'method': method,
              'params': params
            })))
        .timeout(const Duration(seconds: 60));
    final reply = jsonDecode(response.body) as Map<String, dynamic>;
    if (reply['id'] != 1 || reply['jsonrpc'] != '2.0') {
      throw StateError('Invalid local RPC envelope.');
    }
    if (reply['error'] != null) {
      throw RpcRejected(method, reply['error']['code'] as int?);
    }
    if (!reply.containsKey('result')) {
      throw StateError('Invalid local RPC reply.');
    }
    return reply['result'];
  };
}

enum Settlement { pending, confirmed, reverted, superseded }

class Transfer {
  final Rpc chain;
  final Rpc bundler;
  Transfer(this.chain, this.bundler);

  Future<void> checkNetwork(Account account) async {
    for (final rpc in [chain, bundler]) {
      if (BigInt.parse(await rpc('eth_chainId', [])) !=
          BigInt.from(localChain)) {
        throw StateError('Connect the local development network.');
      }
    }
    final supported = await bundler('eth_supportedEntryPoints', []) as List;
    if (!supported.any((a) => a.toString().toLowerCase() == entryPoint)) {
      throw StateError('EntryPoint v0.9 unavailable.');
    }
    final code =
        await chain('eth_getCode', [account.factory, 'latest']) as String;
    if ('0x${_hash(code)}' != factoryCodeHash) {
      throw StateError('Incorrect local account factory.');
    }
  }

  Future<Operation> prepare(
      Account account, String recipient, BigInt amount) async {
    if (amount <= BigInt.zero ||
        amount.bitLength > 256 ||
        BigInt.parse(_addr(recipient), radix: 16) == BigInt.zero) {
      throw const FormatException('Invalid transfer.');
    }
    await checkNetwork(account);
    final nonce = await _nonce(account.address, 'latest');
    final undeployed =
        await chain('eth_getCode', [account.address, 'latest']) == '0x';
    final prices =
        (await bundler('pimlico_getUserOperationGasPrice', []))['fast'];
    return Operation({
      'sender': account.address,
      'nonce': _qty(nonce),
      if (undeployed) ...{
        'factory': account.factory,
        'factoryData': account.factoryData
      },
      'callData':
          '${_selector('transfer(address,uint256)')}${_addr(recipient)}${word(amount)}',
      'verificationGasLimit': _qty(BigInt.from(undeployed ? 2000000 : 400000)),
      'preVerificationGas': _qty(BigInt.from(350000)),
      'callGasLimit': _qty(BigInt.from(100000)),
      'maxFeePerGas': prices['maxFeePerGas'],
      'maxPriorityFeePerGas': prices['maxPriorityFeePerGas'],
    });
  }

  Future<void> submit(Operation op, HybridSigner signer,
      Future<void> Function(Operation signed) beforeSubmission) async {
    final digest = op.digest;
    final signature = await signer.sign(bytes(digest));
    if (!await verifyHybrid(
        signer.owner, signer.publicKey, bytes(digest), signature)) {
      throw StateError('Both signatures are required.');
    }
    final signed = Operation({...op.fields, 'signature': signature});
    await beforeSubmission(signed);
    await broadcast(signed);
  }

  Future<void> broadcast(Operation signed) async {
    final accepted =
        await bundler('eth_sendUserOperation', [signed.fields, entryPoint]);
    if (accepted != signed.digest) {
      throw StateError('Bundler returned a different operation hash.');
    }
  }

  Future<BigInt> _nonce(String sender, String block) async =>
      BigInt.parse(await chain('eth_call', [
        {
          'to': entryPoint,
          'data':
              '${_selector('getNonce(address,uint192)')}${_addr(sender)}${word(BigInt.zero)}'
        },
        block
      ]));

  Future<Settlement> receipt(Operation op) async {
    final hash = op.digest, sender = op.fields['sender']!;
    final nonce = BigInt.parse(op.fields['nonce']!);
    final topics = [
      '0x${_textHash('UserOperationEvent(bytes32,address,address,uint256,bool,uint256,uint256)')}',
      hash,
      '0x${_addr(sender)}',
      '0x${word(BigInt.zero)}'
    ];
    final hint = await bundler('eth_getUserOperationReceipt', [hash]);
    String tx;
    if (hint == null) {
      final block = await chain('eth_blockNumber', []) as String;
      if (await _nonce(sender, block) <= nonce) return Settlement.pending;
      final logs = await chain('eth_getLogs', [
        {
          'address': entryPoint,
          'topics': topics,
          'fromBlock': 'earliest',
          'toBlock': block,
        }
      ]) as List;
      if (logs.isEmpty) return Settlement.superseded;
      tx = logs.single['transactionHash'] as String;
    } else {
      if (hint['userOpHash'] != hash ||
          hint['sender'].toString().toLowerCase() != sender ||
          hint['entryPoint'].toString().toLowerCase() != entryPoint ||
          BigInt.parse(hint['nonce']) != nonce) {
        throw StateError('Unexpected operation receipt.');
      }
      tx = hint['receipt']['transactionHash'] as String;
    }
    final receipt = await chain('eth_getTransactionReceipt', [tx]);
    if (receipt == null) return Settlement.pending;
    if (receipt['transactionHash'] != tx ||
        BigInt.parse(receipt['status']) != BigInt.one) {
      throw StateError('Unexpected bundle receipt.');
    }
    final event = (receipt['logs'] as List).singleWhere((log) =>
        log['address'].toString().toLowerCase() == entryPoint &&
        log['removed'] != true &&
        jsonEncode(log['topics']) == jsonEncode(topics));
    final data = bytes(event['data']);
    if (data.length != 128 || eth.bytesToInt(data.sublist(0, 32)) != nonce) {
      throw StateError('Unexpected EntryPoint event.');
    }
    final success = eth.bytesToInt(data.sublist(32, 64));
    if (success != BigInt.one && success != BigInt.zero) {
      throw StateError('Invalid execution result.');
    }
    return success == BigInt.one ? Settlement.confirmed : Settlement.reverted;
  }
}

class Operation {
  final Map<String, String> fields;
  Operation(Map<String, String> values) : fields = Map.unmodifiable(values);
  BigInt _number(String k) => BigInt.parse(fields[k]!);
  BigInt get maximumFee =>
      (_number('verificationGasLimit') +
          _number('preVerificationGas') +
          _number('callGasLimit')) *
      _number('maxFeePerGas');

  String _pair(String high, String low) {
    final a = _number(high), b = _number(low);
    if (a.isNegative ||
        b.isNegative ||
        a.bitLength > 128 ||
        b.bitLength > 128) {
      throw StateError('Invalid packed operation field.');
    }
    return word((a << 128) | b);
  }

  // Hash locally so an RPC cannot substitute another operation for user approval.
  String get digest {
    final domain = _hash(_textHash(
            'EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)') +
        _textHash('ERC4337') +
        _textHash('1') +
        word(BigInt.from(localChain)) +
        _addr(entryPoint));
    final type = _textHash(
        'PackedUserOperation(address sender,uint256 nonce,bytes initCode,bytes callData,bytes32 accountGasLimits,uint256 preVerificationGas,bytes32 gasFees,bytes paymasterAndData)');
    final init = fields.containsKey('factory')
        ? fields['factory']! + fields['factoryData']!.substring(2)
        : '0x';
    final op = _hash(type +
        _addr(fields['sender']!) +
        word(_number('nonce')) +
        _hash(init) +
        _hash(fields['callData']!) +
        _pair('verificationGasLimit', 'callGasLimit') +
        word(_number('preVerificationGas')) +
        _pair('maxPriorityFeePerGas', 'maxFeePerGas') +
        _hash('0x'));
    return '0x${_hash('1901$domain$op')}';
  }
}
