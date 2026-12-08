import 'dart:typed_data';
import 'dart:convert';
import 'package:pqc_wallet/pq/signer.dart';
import 'package:web3dart/crypto.dart' as eth;
import 'package:flutter_test/flutter_test.dart';
import 'package:pqc_wallet/pq/transfer.dart';

class _Unavailable implements PqSigner {
  final String? output;
  _Unavailable(this.output);
  @override
  String get publicKey => '0x${'01' * 32}';
  @override
  Future<String> sign(Uint8List digest) async =>
      output ?? (throw StateError('signer unavailable'));
}

void main() {
  final op = Operation({
    'sender': '0x1234567890123456789012345678901234567890',
    'nonce': '0x0',
    'callData': '0x',
    'verificationGasLimit': '0x1',
    'preVerificationGas': '0x1',
    'callGasLimit': '0x1',
    'maxFeePerGas': '0x1',
    'maxPriorityFeePerGas': '0x1',
  });
  test('CREATE2 prediction binds the factory as the shared verifier', () {
    final account =
        Account.predict(_Unavailable(null), '0x${'11' * 20}', '0x6000');
    expect(account.address, '0x2e64022bfa64c8a5a43f972f6639e5759eb82ced');
  });
  test('wei conversion is exact', () {
    expect(parseEth('0.000000000000000001'), BigInt.one);
    expect(() => parseEth('1.0000000000000000001'), throwsFormatException);
    expect(() => parseEth('0'), throwsFormatException);
  });
  test('unavailable PQ key and classical-only signature stop before submission',
      () async {
    var requests = 0, records = 0;
    final net = Transfer((method, params) async => requests++,
        (method, params) async => requests++);
    for (final invalid in [null, '0x${'aa' * 65}', '0x${'00' * 7805}']) {
      await expectLater(
          net.submit(op, _Unavailable(invalid), (_) async => records++),
          throwsStateError);
    }
    expect(records, 0);
    expect(requests, 0);
  });
  test('settlement uses the chain event and reconciles a consumed nonce',
      () async {
    final sender = op.fields['sender']!;
    var logs = <Map<String, dynamic>>[];
    var nonce = '0x0';
    final network = Transfer(
        (method, params) async => switch (method) {
              'eth_getTransactionReceipt' => {
                  'transactionHash': '0x01',
                  'status': '0x1',
                  'logs': logs
                },
              'eth_blockNumber' => '0x1',
              'eth_call' => nonce,
              'eth_getLogs' => logs,
              _ => throw StateError(method),
            },
        (_, params) async => throw StateError('bundler unavailable'));
    expect(await network.receipt(op), Settlement.pending);
    nonce = '0x1';
    final topics = [
      hex(eth.keccak256(Uint8List.fromList(utf8.encode(
          'UserOperationEvent(bytes32,address,address,uint256,bool,uint256,uint256)')))),
      op.digest,
      '0x${sender.substring(2).padLeft(64, '0')}',
      '0x${'00' * 32}'
    ];
    logs = [
      {
        'address': entryPoint,
        'topics': topics,
        'transactionHash': '0x01',
        'data': '0x${'00' * 128}'
      }
    ];
    expect(await network.receipt(op), Settlement.reverted);
    logs.single['data'] =
        '0x${word(BigInt.zero)}${word(BigInt.one)}${'00' * 64}';
    expect(await network.receipt(op), Settlement.confirmed);
    logs = [];
    expect(await network.receipt(op), Settlement.superseded);
  });
}
