import 'package:pqc_wallet/pq/pending_transfer.dart';
import 'dart:io';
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
  test('pending transfers retain the exact signed fields and submission state',
      () {
    final signed = Operation({...op.fields, 'signature': '0x01'});
    final sent = PendingTransfer.decode(
        PendingTransfer(signed, acknowledged: true).encode());
    expect(sent.operation.fields, signed.fields);
    expect(sent.operation.digest, signed.digest);
    expect(sent.acknowledged, isTrue);
    final old = PendingTransfer.decode(jsonEncode(signed.fields));
    expect(old.operation.fields, signed.fields);
    expect(old.acknowledged, isFalse);
  });

  test('rotation journal preserves the proposed backup when acknowledged', () {
    final signed = Operation({...op.fields, 'signature': '0x01'});
    final pending = PendingTransfer(signed, replacementPhrase: 'test backup');
    final reopened = PendingTransfer.decode(pending.acknowledge().encode());
    expect(reopened.operation.fields, signed.fields);
    expect(reopened.isRotation, isTrue);
    expect(reopened.replacementPhrase, pending.replacementPhrase);
    expect(reopened.acknowledged, isTrue);
  });
  test('ETH formatting preserves exact wei without trailing zeros', () {
    expect(formatEth(BigInt.zero), '0');
    expect(formatEth(BigInt.one), '0.000000000000000001');
    expect(formatEth(parseEth('10.005')), '10.005');
  });
  final partial = {
    'sender': op.fields['sender']!,
    'nonce': '0x0',
    'callData': '0x1234',
    'maxFeePerGas': '0x3',
    'maxPriorityFeePerGas': '0x1',
  };
  final quote = {
    'verificationGasLimit': '0x186a0',
    'preVerificationGas': '0x100',
    'callGasLimit': '0x200',
  };
  test('Ethlabs new wallet fails closed when the factory bytecode differs',
      () async {
    final release =
        EthlabsRelease(File(ethlabsReleaseAsset).readAsStringSync());
    final net = EthlabsTransfer(
        (method, args) async => switch (method) {
              'eth_chainId' => '0x7a69',
              'eth_blockNumber' => '0x1',
              'eth_getCode' => '0x',
              _ => fail(method)
            },
        (method, args) async => fail(method),
        release);
    await expectLater(
        net.open('0x${'01' * 32}'), throwsA(isA<GasQuoteException>()));
  });
  test('Ethlabs gas estimate includes the type byte and full proof', () async {
    await estimateTransferGas((method, args) async {
      expect(args.first['signature'], '0x00${'ff' * 7740}');
      return quote;
    }, partial, signaturePrefix: '00');
  });
  test('estimate the exact transfer and bind the final gas and fee to approval',
      () async {
    for (final deploy in [true, false]) {
      final fields = {
        ...partial,
        if (deploy) ...{'factory': partial['sender']!, 'factoryData': '0xabcd'}
      };
      final gas = await estimateTransferGas((method, params) async {
        expect(method, 'eth_estimateUserOperationGas');
        expect(params, [
          {...fields, 'signature': '0x${'ff' * 7740}'},
          entryPoint
        ]);
        return {
          ...quote,
          'verificationGasLimit': deploy ? '0x70000' : '0x186a0',
          'sender': 'untrusted'
        };
      }, fields);
      final verification = deploy ? 499999 : 168000;
      expect(gas.fields, {
        ...fields,
        ...quote,
        'verificationGasLimit': '0x${verification.toRadixString(16)}'
      });
      expect(gas.maximumFee, BigInt.from((verification + 0x100 + 0x200) * 3));
      final other = Operation({...gas.fields, 'callGasLimit': '0x201'});
      expect(gas.digest, isNot(other.digest));
    }
  });
  test('unusable quotes stop preparation without sending', () async {
    final badQuotes = [
      null,
      [],
      {},
      {...quote, 'callGasLimit': '0x0'},
      {...quote, 'callGasLimit': '200'},
      {...quote, 'callGasLimit': '0x-1'},
      {...quote, 'preVerificationGas': 2},
      {...quote, 'preVerificationGas': '0x1${'0' * 30}'},
      {...quote, 'verificationGasLimit': '0x${496000.toRadixString(16)}'},
    ];
    for (final invalid in badQuotes) {
      var requests = 0;
      await expectLater(
          estimateTransferGas((method, params) async {
            expect(method, 'eth_estimateUserOperationGas');
            requests++;
            return invalid;
          }, partial),
          throwsA(isA<GasQuoteException>()));
      expect(requests, 1);
    }
    await expectLater(
        estimateTransferGas((method, params) async {
          throw RpcRejected(method, -32500);
        }, partial),
        throwsA(isA<RpcRejected>()));
    await expectLater(
        estimateTransferGas((method, params) async => fail('Unexpected RPC'),
            {...partial, 'maxPriorityFeePerGas': '0x4'}),
        throwsA(isA<GasQuoteException>()));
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
