import 'dart:typed_data';
import 'package:flutter/services.dart' show rootBundle;
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pqc_wallet/hybrid/signer.dart';
import 'package:pqc_wallet/hybrid/transfer.dart';
import 'package:pqc_wallet/main.dart';
import 'package:pqc_wallet/services/key_value_store.dart';
import 'package:pqc_wallet/services/secure_storage.dart';
import 'package:web3dart/web3dart.dart';

// Exercise Android secure storage without touching an installed wallet's keys.
class _TestStorage implements KeyValueStore {
  final String prefix;
  _TestStorage(this.prefix);
  @override
  Future<String?> read(String key) =>
      SecureStorage.instance.read('$prefix/$key');
  @override
  Future<void> write(String key, String? value) =>
      SecureStorage.instance.write('$prefix/$key', value);
  @override
  Future<void> delete(String key) =>
      SecureStorage.instance.delete('$prefix/$key');
}

class _DamagedProof implements HybridSigner {
  final HybridKeys keys;
  _DamagedProof(this.keys);
  @override
  EthereumAddress get owner => keys.owner;
  @override
  String get publicKey => keys.publicKey;
  @override
  Future<String> sign(Uint8List digest) async {
    final proof = bytes(await keys.sign(digest));
    proof[proof.length - 1] ^= 1;
    return hex(proof);
  }
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  testWidgets(
      'create, restore and send from the recovered account via strict Alto',
      (tester) async {
    final network = Transfer(localRpc(const int.fromEnvironment('CHAIN_PORT')),
        localRpc(const int.fromEnvironment('ALTO_PORT')));
    final id = DateTime.now().microsecondsSinceEpoch;
    const factory = String.fromEnvironment('HYBRID_FACTORY');
    var bundlerOffline = false;
    final deviceNetwork = Transfer(network.chain, (method, params) async {
      if (bundlerOffline) throw StateError('Bundler offline');
      final result = await network.bundler(method, params);
      if (method == 'eth_sendUserOperation') {
        // Simulate loss of the response after the real bundler accepted the operation.
        bundlerOffline = true;
        throw StateError('Submission response lost');
      }
      return result;
    });
    Future<void> boot(String namespace) async {
      await tester.pumpWidget(MaterialApp(
          home: WalletPage(
              key: ValueKey(namespace),
              store: _TestStorage(namespace),
              network: deviceNetwork,
              factory: factory)));
      await tester.pumpAndSettle();
    }

    Future<void> waitFor(Finder finder) async {
      final end = DateTime.now().add(const Duration(seconds: 100));
      while (finder.evaluate().isEmpty) {
        if (DateTime.now().isAfter(end)) {
          throw StateError('Wallet did not reach the expected screen.');
        }
        await tester.pump(const Duration(milliseconds: 150));
      }
    }

    Future<void> tap(String label) async {
      final target = find.text(label).last;
      await waitFor(target);
      await tester.ensureVisible(target);
      await tester.tap(target);
      await tester.pump(const Duration(milliseconds: 350));
    }

    Future<void> setPin() async {
      await waitFor(find.text('Set wallet PIN'));
      final fields = find.descendant(
          of: find.byType(AlertDialog), matching: find.byType(TextField));
      await tester.enterText(fields.at(0), '735192');
      await tester.enterText(fields.at(1), '735192');
      await tap('Save');
    }

    String address() => tester
        .widget<SelectableText>(find.byKey(const Key('receive-address')))
        .data!;
    await boot('smoke/$id/create');
    await tap('Create wallet');
    await setPin();
    await waitFor(find.byKey(const Key('backup-words')));
    final phrase =
        tester.widget<Text>(find.byKey(const Key('backup-words'))).data!;
    await tap('I saved the words');
    await waitFor(find.byKey(const Key('receive-address')));
    final original = address();
    await boot('smoke/$id/restore');
    await tap('Restore wallet');
    await setPin();
    await waitFor(find.byKey(const Key('phrase')));
    await tester.enterText(find.byKey(const Key('phrase')), phrase);
    await tap('Restore');
    await waitFor(find.byKey(const Key('receive-address')));
    expect(address(), original);
    final chain = network.chain;
    final recipient = (await chain('eth_accounts', []) as List).last as String;
    Future<BigInt> balance() async =>
        BigInt.parse(await chain('eth_getBalance', [recipient, 'latest']));
    final before = await balance();
    expect(await chain('eth_getCode', [original, 'latest']), '0x');
    await chain('anvil_setBalance', [original, '0xde0b6b3a7640000']);
    await tester.enterText(find.byType(TextField).at(0), recipient);
    await tester.enterText(find.byType(TextField).at(1), '0.001');
    await tap('Send ETH');
    await waitFor(find.text('Confirm transfer'));
    await tap('Confirm');
    await waitFor(find.text('Enter wallet PIN'));
    await tester.enterText(
        find.descendant(
            of: find.byType(AlertDialog), matching: find.byType(TextField)),
        '735192');
    await tap('Unlock');
    await waitFor(find
        .text('Wallet action incomplete. Check the local network and signer.'));
    await tap('Lock');
    await tap('Unlock');
    await waitFor(find.text('Enter wallet PIN'));
    await tester.enterText(
        find.descendant(
            of: find.byType(AlertDialog), matching: find.byType(TextField)),
        '735192');
    await tap('Unlock');
    await waitFor(find.byKey(const Key('receive-address')));
    expect(address(), original);
    await tap('Check receipt');
    for (var i = 0; i < 240; i++) {
      await tester.pump(const Duration(milliseconds: 250));
      if (find.text('Transfer confirmed.').evaluate().isNotEmpty) break;
      if (find
          .text('Awaiting inclusion. Check the receipt before sending again.')
          .evaluate()
          .isNotEmpty) {
        await tap('Check receipt');
      }
    }
    expect(find.text('Transfer confirmed.'), findsOneWidget);
    expect(await balance() - before, parseEth('0.001'));
    expect(await chain('eth_getCode', [original, 'latest']), isNot('0x'));
    final next = await network.prepare(
        Account.predict(await HybridKeys.restore(phrase), factory,
            await rootBundle.loadString('assets/hybrid-account.hex')),
        recipient,
        parseEth('0.001'));
    expect(next.fields['nonce'], '0x1');
    var broadcasts = 0, pendingWrites = 0;
    final guarded = Transfer(chain, (method, params) async {
      broadcasts++;
      return network.bundler(method, params);
    });
    await expectLater(
        guarded.submit(next, _DamagedProof(await HybridKeys.restore(phrase)),
            (_) async => pendingWrites++),
        throwsStateError);
    expect(broadcasts, 0);
    expect(pendingWrites, 0);
    expect(await balance() - before, parseEth('0.001'));
    for (final store in [
      _TestStorage('smoke/$id/create'),
      _TestStorage('smoke/$id/restore')
    ]) {
      await store.delete('equalflow/hybrid/v1/phrase');
      await store.delete('pqcwallet/pin-sha256');
    }
  }, timeout: const Timeout(Duration(minutes: 9)));
}
