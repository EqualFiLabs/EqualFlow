import 'package:flutter_test/flutter_test.dart';
import 'package:pqc_wallet/hybrid/transfer.dart';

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
    await expectLater(
        net.submit(op, (_) async => throw StateError('signer unavailable'),
            (_) async => records++),
        throwsStateError);
    await expectLater(
        net.submit(op, (_) async => '0x${'aa' * 65}', (_) async => records++),
        throwsStateError);
    expect(records, 0);
    expect(requests, 0);
  });
}
