import 'dart:io';
import 'package:bip39/bip39.dart' as bip39;
import 'package:pqc_wallet/pq/signer.dart';
import 'package:pqc_wallet/pq/transfer.dart';

Future<void> main() async {
  final words = bip39.generateMnemonic();
  final pk = (await PqKeys.restore(words)).publicKey;
  stdout.writeln('ROTATION_PUBLIC_KEY=$pk');
  final network = EthlabsTransfer(
      localRpc(const int.fromEnvironment('CHAIN_PORT')),
      localRpc(const int.fromEnvironment('BUNDLER_PORT')),
      EthlabsRelease(File(ethlabsReleaseAsset).readAsStringSync()));
  const address = String.fromEnvironment('WALLET_ADDRESS');
  // owner() selector. Wait for the independent CLI's settled rotation.
  for (var i = 0; i < 120; i++) {
    if (await network.chain('eth_call', [
          {'to': address, 'data': '0x8da5cb5b'},
          'latest'
        ]) ==
        pk) {
      break;
    }
    await Future<void>.delayed(const Duration(milliseconds: 500));
  }
  final restored = await PqKeys.restore(words);
  await send(
      network,
      await network.open(restored.publicKey, originalAddress: address),
      restored);
  final fresh = await PqKeys.restore(bip39.generateMnemonic());
  final account = await network.open(fresh.publicKey);
  if (await network.chain('eth_getCode', [account.address, 'latest']) != '0x') {
    throw StateError('Expected a counterfactual Ethlabs account.');
  }
  await network
      .chain('anvil_setBalance', [account.address, '0xde0b6b3a7640000']);
  await send(network, account, fresh);
  await send(network, account, fresh);
  final current = await PqKeys.restore(bip39.generateMnemonic());
  final rotation = await network.prepareRotation(account, current.publicKey);
  await submitAndConfirm(network, rotation, fresh);
  await send(
      network,
      await network.open(current.publicKey, originalAddress: account.address),
      current);
  stdout.writeln('ETHLABS_MOBILE_ROTATION_CONFIRMED');
  stdout.writeln('NEW_ETHLABS_WALLET_CONFIRMED');
}

Future<void> send(
    EthlabsTransfer network, EthlabsAccount account, PqKeys keys) async {
  final op = await network.prepare(
      account, const String.fromEnvironment('RECIPIENT'), parseEth('0.001'));
  await submitAndConfirm(network, op, keys);
}

Future<void> submitAndConfirm(
    EthlabsTransfer network, Operation op, PqKeys keys) async {
  await network.submit(op, keys, (_) async {});
  for (var i = 0; i < 120; i++) {
    if (await network.receipt(op) == Settlement.confirmed) return;
    await Future<void>.delayed(const Duration(milliseconds: 500));
  }
  throw StateError('Missing mobile transfer receipt.');
}
