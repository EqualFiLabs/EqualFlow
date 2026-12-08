import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pqc_wallet/main.dart';
import 'package:pqc_wallet/services/key_value_store.dart';
import 'package:pqc_wallet/services/secure_storage.dart';

class _Store implements KeyValueStore {
  final String prefix;
  _Store(this.prefix);
  @override
  Future<String?> read(String k) => SecureStorage.instance.read('$prefix/$k');
  @override
  Future<void> write(String k, String? v) =>
      SecureStorage.instance.write('$prefix/$k', v);
  @override
  Future<void> delete(String k) => SecureStorage.instance.delete('$prefix/$k');
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  testWidgets(
      'create a new Ethlabs wallet and restore a rotated one',
      (t) async {
    const address = String.fromEnvironment('WALLET_ADDRESS');
    final network = await localNetwork();
    final ns = 'ethlabs-test/${DateTime.now().microsecondsSinceEpoch}';
    Future<void> boot(String profile) async {
      await t.pumpWidget(MaterialApp(
          home: WalletPage(
              key: ValueKey(profile),
              store: _Store('$ns/$profile'),
              network: network,
              factory: '')));
      await t.pumpAndSettle();
    }

    Future<void> wait(Finder f) async {
      final end = DateTime.now().add(const Duration(seconds: 90));
      while (f.evaluate().isEmpty) {
        if (DateTime.now().isAfter(end)) {
          throw StateError('Wallet screen timed out: $f');
        }
        await t.pump(const Duration(milliseconds: 200));
      }
    }

    Future<void> tap(String label) async {
      final f = find.text(label).last;
      await wait(f);
      await t.ensureVisible(f);
      await t.tap(f);
      await t.pump(const Duration(milliseconds: 350));
    }

    final dialogFields = find.descendant(
        of: find.byType(AlertDialog), matching: find.byType(TextField));
    Future<void> pin() async {
      await wait(find.text('Set wallet PIN'));
      await t.enterText(dialogFields.at(0), '735192');
      await t.enterText(dialogFields.at(1), '735192');
      await tap('Save');
    }

    await boot('backup');
    await tap('Prepare replacement key');
    await pin();
    await wait(find.byKey(const Key('backup-words')));
    final words = t.widget<Text>(find.byKey(const Key('backup-words'))).data!;
    await tap('I saved the words');
    await wait(find.byKey(const Key('replacement-key')));
    final pk = t
        .widget<SelectableText>(find.byKey(const Key('replacement-key')))
        .data!;
    debugPrint('ROTATION_PUBLIC_KEY=$pk');
    await tap('Done');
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
    // Fresh app state and a separate Android secure-storage namespace.
    await boot('restore');
    await tap('Restore wallet');
    await pin();
    await wait(find.byKey(const Key('phrase')));
    await t.enterText(find.byKey(const Key('phrase')), words);
    await tap('Restore');
    await wait(find.byKey(const Key('restore-address')));
    await t.enterText(find.byKey(const Key('restore-address')), address);
    await tap('Open account');
    await wait(find.byKey(const Key('receive-address')));
    expect(
        t.widget<SelectableText>(find.byKey(const Key('receive-address'))).data,
        address);
    Future<void> send() async {
      await t.enterText(find.byType(TextField).at(0),
          const String.fromEnvironment('RECIPIENT'));
      await t.enterText(find.byType(TextField).at(1), '0.001');
      await tap('Send ETH');
      await tap('Confirm');
      await wait(find.text('Enter wallet PIN'));
      await t.enterText(dialogFields, '735192');
      await tap('Unlock');
      for (var i = 0; i < 180; i++) {
        if (find.text('Transfer confirmed.').evaluate().isNotEmpty) break;
        if (find
            .text('Awaiting inclusion. Check the receipt before sending again.')
            .evaluate()
            .isNotEmpty) {
          await tap('Check receipt');
        }
        await t.pump(const Duration(milliseconds: 350));
      }
      expect(find.text('Transfer confirmed.'), findsOneWidget);
    }

    await send();
    await boot('new');
    await tap('Create wallet');
    await pin();
    await wait(find.byKey(const Key('backup-words')));
    final initialWords =
        t.widget<Text>(find.byKey(const Key('backup-words'))).data!;
    await tap('I saved the words');
    final addressWidget = find.byKey(const Key('receive-address'));
    await wait(addressWidget);
    final created = t.widget<SelectableText>(addressWidget).data!;
    expect(created, isNot(address));
    expect(await network.chain('eth_getCode', [created, 'latest']), '0x');
    await boot('new-restore');
    await tap('Restore wallet');
    await pin();
    await wait(find.byKey(const Key('phrase')));
    await t.enterText(find.byKey(const Key('phrase')), initialWords);
    await tap('Restore');
    await tap('Open account');
    await wait(addressWidget);
    expect(t.widget<SelectableText>(addressWidget).data, created);
    const recipient = String.fromEnvironment('RECIPIENT');
    Future<BigInt> balance() async => BigInt.parse(
        await network.chain('eth_getBalance', [recipient, 'latest']));
    final before = await balance();
    await network.chain('anvil_setBalance', [created, '0xde0b6b3a7640000']);
    await send();
    expect(
        await network.chain('eth_getCode', [created, 'latest']), isNot('0x'));
    expect(await balance() - before, BigInt.from(1000000000000000));
    debugPrint('NEW_ETHLABS_WALLET_CONFIRMED');
    for (final profile in ['backup', 'restore', 'new', 'new-restore']) {
      final store = _Store('$ns/$profile');
      await store.delete('equalflow/ethlabs/v1/backup');
      await store.delete('pqcwallet/pin-sha256');
    }
  }, timeout: const Timeout(Duration(minutes: 8)));
}
