import 'dart:io';
import 'package:bip39/bip39.dart' as bip39;
import 'package:pqc_wallet/pq/signer.dart';
import 'package:pqc_wallet/pq/transfer.dart';

Future<void> main() async {
  final bundler = localRpc(const int.fromEnvironment('ALTO_PORT'));
  final rawVerification = <BigInt>[];
  final network = Transfer(localRpc(const int.fromEnvironment('CHAIN_PORT')),
      (method, params) async {
    final result = await bundler(method, params);
    if (method == 'eth_estimateUserOperationGas') {
      rawVerification.add(BigInt.parse(result['verificationGasLimit']));
    }
    return result;
  });
  final code = File('assets/pq-account.hex').readAsStringSync();
  final phrase = bip39.generateMnemonic();
  final first = await PqKeys.restore(phrase);
  final restored = await PqKeys.restore(phrase);
  const factory = String.fromEnvironment('PQ_FACTORY');
  final a = Account.predict(first, factory, code),
      b = Account.predict(restored, factory, code);
  if (a.address != b.address) throw StateError('Restore mismatch');
  final recipient =
      (await network.chain('eth_accounts', []) as List).last as String;
  Future<BigInt> balance() async => BigInt.parse(
      await network.chain('eth_getBalance', [recipient, 'latest']));
  await network.chain('anvil_setBalance', [a.address, '0xde0b6b3a7640000']);
  for (var i = 0; i < 2; ++i) {
    final before = await balance();
    final op = await network.prepare(a, recipient, parseEth('0.001'));
    await network.submit(op, restored, (_) async {});
    for (var attempt = 0; attempt < 120; attempt++) {
      if (await network.receipt(op) == Settlement.confirmed) break;
      await Future<void>.delayed(const Duration(milliseconds: 500));
    }
    if (await network.receipt(op) != Settlement.confirmed) {
      throw StateError('Missing confirmed operation.');
    }
    if (await balance() - before != parseEth('0.001')) {
      throw StateError('Transfer did not settle.');
    }
    final receipt = await bundler('eth_getUserOperationReceipt', [op.digest]);
    if (rawVerification.length != i + 1 ||
        receipt['success'] != true ||
        BigInt.parse(receipt['actualGasCost']) > op.maximumFee) {
      throw StateError(
          'Gas estimate or approved fee did not match settlement.');
    }
    stdout.writeln('Confirmed nonce $i, verification gas '
        '${rawVerification.last} estimated / '
        '${BigInt.parse(op.fields['verificationGasLimit']!)} signed, '
        '${BigInt.parse(receipt['receipt']['gasUsed'])} bundle receipt gas.');
  }
}
