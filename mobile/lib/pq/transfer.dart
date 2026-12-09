import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:http/http.dart' as http;
import 'package:web3dart/crypto.dart' as eth;
import 'package:web3dart/web3dart.dart';

import 'signer.dart';

part 'ethlabs.dart';

const entryPoint = '0x433709009b8330fda32311df1c2afa402ed8d009';
const factoryCodeHash =
    '0x73b6f64c9849f183c8c2dc86575f90d889690263716537b382744b497eaa88da';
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

String formatEth(BigInt wei) {
  final units = BigInt.from(10).pow(18);
  final whole = wei ~/ units;
  final fraction = (wei % units)
      .toString()
      .padLeft(18, '0')
      .replaceFirst(RegExp(r'0+$'), '');
  return fraction.isEmpty ? '$whole' : '$whole.$fraction';
}

class Account {
  final String address;
  final String factory;
  final String factoryData;
  Account._(this.address, this.factory, this.factoryData);

  factory Account.predict(PqSigner keys, String factory, String creationCode) {
    final pk = keys.publicKey.substring(2);
    final initHash =
        _hash('${creationCode.trim()}${_addr(entryPoint)}$pk${_addr(factory)}');
    final predicted = _hash(
        'ff${EthereumAddress.fromHex(factory).hexNo0x}${word(BigInt.zero)}$initHash');
    return Account._('0x${predicted.substring(24)}', factory,
        '${_selector('createAccount(bytes32)')}$pk');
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

class GasQuoteException implements Exception {
  final String message;
  const GasQuoteException(this.message);
}

BigInt _gasQuantity(dynamic value, String field, {bool allowZero = false}) {
  if (value is String &&
      RegExp(r'^0x(?:0|[1-9a-fA-F][0-9a-fA-F]{0,29})$').hasMatch(value)) {
    final n = BigInt.parse(value);
    if (allowZero || n > BigInt.zero) return n;
  }
  // EntryPoint v0.9 rejects gas and fee fields wider than 120 bits (AA94).
  throw GasQuoteException('Bundler returned an invalid $field.');
}

Future<Operation> estimateTransferGas(Rpc bundler, Map<String, String> fields,
    {String signaturePrefix = ''}) async {
  final maxFee = _gasQuantity(fields['maxFeePerGas'], 'maxFeePerGas');
  final priority = _gasQuantity(
      fields['maxPriorityFeePerGas'], 'maxPriorityFeePerGas',
      allowZero: true);
  if (priority > maxFee) {
    throw const GasQuoteException(
        'Priority fee exceeds the maximum gas price.');
  }
  final estimate = await bundler('eth_estimateUserOperationGas', [
    {...fields, 'signature': '0x$signaturePrefix${'ff' * pqSignatureBytes}'},
    entryPoint
  ]);
  if (estimate is! Map) {
    throw const GasQuoteException('Bundler returned an invalid gas estimate.');
  }
  final verification =
      _gasQuantity(estimate['verificationGasLimit'], 'verificationGasLimit');
  final call = _gasQuantity(estimate['callGasLimit'], 'callGasLimit');
  final pre =
      _gasQuantity(estimate['preVerificationGas'], 'preVerificationGas');

  // ERC-7562 LIM-060 is strictly below 500,000. Keep room for its 4,000 gas
  // validation slack. A full-size unsigned proof can skip the WOTS layers:
  // the measured gap is 60,204 gas on the pinned verifier (see docs/mobile.md).
  final ceiling = BigInt.from(499999);
  final withSlack = verification + BigInt.from(4000);
  if (withSlack > ceiling) {
    throw const GasQuoteException(
        'Estimated verification gas leaves too little room below the 500,000 limit.');
  }
  final withProof = withSlack + BigInt.from(64000);
  return Operation({
    ...fields,
    'verificationGasLimit': _qty(withProof > ceiling ? ceiling : withProof),
    'callGasLimit': _qty(call),
    'preVerificationGas': _qty(pre),
  });
}

enum Settlement { pending, confirmed, reverted, superseded }

class Transfer {
  final Rpc chain;
  final Rpc bundler;
  Transfer(this.chain, this.bundler);

  Future<void> checkAccount(Account account, {String? atBlock}) async {
    if (BigInt.parse(await chain('eth_chainId', [])) !=
        BigInt.from(localChain)) {
      throw StateError('Connect the local development network.');
    }
    final code =
        await chain('eth_getCode', [account.factory, atBlock ?? 'latest'])
            as String;
    if ('0x${_hash(code)}' != factoryCodeHash) {
      throw StateError('Incorrect local account factory.');
    }
  }

  Future<Map<String, String>> _fees() async {
    final quote = await bundler('pimlico_getUserOperationGasPrice', []);
    final prices = quote is Map ? quote['fast'] : null;
    if (prices is! Map ||
        prices['maxFeePerGas'] is! String ||
        prices['maxPriorityFeePerGas'] is! String) {
      throw const GasQuoteException('Bundler returned an invalid gas price.');
    }
    return {
      'maxFeePerGas': prices['maxFeePerGas'],
      'maxPriorityFeePerGas': prices['maxPriorityFeePerGas']
    };
  }

  String get _signaturePrefix => '';
  String _transferData(String recipient, BigInt amount) =>
      '${_selector('transfer(address,uint256)')}${_addr(recipient)}${word(amount)}';

  Future<Operation> prepare(
      Account account, String recipient, BigInt amount) async {
    if (amount <= BigInt.zero ||
        amount.bitLength > 256 ||
        BigInt.parse(_addr(recipient), radix: 16) == BigInt.zero) {
      throw const FormatException('Invalid transfer.');
    }
    return _prepareOperation(account, _transferData(recipient, amount));
  }

  Future<Operation> _prepareOperation(Account account, String callData,
      {bool requireDeployed = false}) async {
    final block = await chain('eth_blockNumber', []) as String;
    await checkAccount(account, atBlock: block);
    if (BigInt.parse(await bundler('eth_chainId', [])) !=
        BigInt.from(localChain)) {
      throw StateError('Connect the local bundler.');
    }
    final supported = await bundler('eth_supportedEntryPoints', []) as List;
    if (!supported.any((a) => a.toString().toLowerCase() == entryPoint)) {
      throw StateError('EntryPoint v0.9 unavailable.');
    }
    final nonce = await _nonce(account.address, block);
    final undeployed =
        await chain('eth_getCode', [account.address, block]) == '0x';
    if (requireDeployed && undeployed) {
      throw const GasQuoteException(
          'Send a transfer to deploy this wallet before rotating its key.');
    }
    final fields = <String, String>{
      'sender': account.address,
      'nonce': _qty(nonce),
      if (undeployed) ...{
        'factory': account.factory,
        'factoryData': account.factoryData
      },
      'callData': callData,
      ...await _fees(),
    };
    return estimateTransferGas(bundler, fields,
        signaturePrefix: _signaturePrefix);
  }

  Future<void> submit(Operation op, PqSigner signer,
      Future<void> Function(Operation signed) beforeSubmission) async {
    final digest = op.digest;
    final signature = await signer.sign(bytes(digest));
    if (!await verifyPq(signer.publicKey, bytes(digest), signature)) {
      throw StateError('Invalid leanSPHINCS signature.');
    }
    final signed = Operation({
      ...op.fields,
      'signature': '0x$_signaturePrefix${signature.substring(2)}'
    });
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

  Future<Settlement> receipt(Operation op, {String? atBlock}) async {
    final hash = op.digest, sender = op.fields['sender']!;
    final nonce = BigInt.parse(op.fields['nonce']!);
    final topics = [
      '0x${_textHash('UserOperationEvent(bytes32,address,address,uint256,bool,uint256,uint256)')}',
      hash,
      '0x${_addr(sender)}',
      '0x${word(BigInt.zero)}'
    ];
    // Anchor the nonce and log search to the same block. This also works after
    // Alto restarts or another restored device consumes the pending nonce.
    final block = atBlock ?? await chain('eth_blockNumber', []) as String;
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
    final tx = logs.single['transactionHash'] as String;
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
    if (data.length != 128 ||
        eth.bytesToUnsignedInt(data.sublist(0, 32)) != nonce) {
      throw StateError('Unexpected EntryPoint event.');
    }
    final success = eth.bytesToUnsignedInt(data.sublist(32, 64));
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
