import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pqc_wallet/main.dart';
import 'package:pqc_wallet/pq/pending_transfer.dart';
import 'package:pqc_wallet/pq/signer.dart';
import 'package:pqc_wallet/pq/transfer.dart';
import 'package:qr_flutter/qr_flutter.dart';
import 'package:pqc_wallet/services/key_value_store.dart';
import 'package:pqc_wallet/services/secure_storage.dart';

class _Store implements KeyValueStore {
  final String prefix;
  final void Function(String)? beforeWrite;
  final void Function(String)? beforeDelete;
  _Store(this.prefix, {this.beforeWrite, this.beforeDelete});
  @override
  Future<String?> read(String k) => SecureStorage.instance.read('$prefix/$k');
  @override
  Future<void> write(String k, String? v) async {
    beforeWrite?.call(k);
    await SecureStorage.instance.write('$prefix/$k', v);
  }

  @override
  Future<void> delete(String k) async {
    beforeDelete?.call(k);
    await SecureStorage.instance.delete('$prefix/$k');
  }
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  testWidgets('create a new Ethlabs wallet and restore a rotated one',
      (t) async {
    const address = String.fromEnvironment('WALLET_ADDRESS');
    final network = await localNetwork() as EthlabsTransfer;
    var dropAcknowledgement = false;
    String? frozenBlock;
    final wireSubmissions = <Map<String, String>>[];
    final walletNetwork = EthlabsTransfer((method, params) async {
      if (method == 'eth_blockNumber' && frozenBlock != null) {
        return frozenBlock;
      }
      return network.chain(method, params);
    }, (method, params) async {
      if (method != 'eth_sendUserOperation' || frozenBlock == null) {
        return network.bundler(method, params);
      }
      wireSubmissions.add(Map<String, String>.from(params.first as Map));
      if (dropAcknowledgement) {
        dropAcknowledgement = false;
        await network.bundler(method, params);
        throw StateError(
            'Simulated loss of the bundler response after acceptance.');
      }
      try {
        return await network.bundler(method, params);
      } finally {
        // Restore live chain reads after the app resubmits the saved bytes.
        frozenBlock = null;
      }
    }, network.release);
    final ns = 'ethlabs-test/${DateTime.now().microsecondsSinceEpoch}';
    Future<void> boot(String profile,
        {String? session,
        void Function(String)? beforeWrite,
        void Function(String)? beforeDelete}) async {
      await t.pumpWidget(MaterialApp(
          home: WalletPage(
              key: ValueKey(session ?? profile),
              store: _Store('$ns/$profile',
                  beforeWrite: beforeWrite, beforeDelete: beforeDelete),
              network: walletNetwork,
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
    Future<void> unlock() async {
      await wait(find.text('Enter wallet PIN'));
      await t.enterText(dialogFields, '735192');
      await tap('Unlock');
    }

    Future<void> startSend({bool first = false}) async {
      await t.enterText(find.byType(TextField).at(0),
          const String.fromEnvironment('RECIPIENT'));
      await t.enterText(find.byType(TextField).at(1), '0.001');
      await tap('Send ETH');
      final deploymentNotice =
          find.textContaining('Your first send deploys the wallet.');
      await wait(find.text('Confirm transfer'));
      expect(deploymentNotice, first ? findsOneWidget : findsNothing);
      await tap('Confirm');
      await unlock();
    }

    Future<void> confirmSend() async {
      for (var i = 0; i < 180; i++) {
        if (find.text('Transfer confirmed.').evaluate().isNotEmpty) break;
        if (find.text('Check receipt').evaluate().isNotEmpty) {
          await tap('Check receipt');
        }
        await t.pump(const Duration(milliseconds: 350));
      }
      expect(find.text('Transfer confirmed.'), findsOneWidget);
    }

    await startSend();
    await confirmSend();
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
    await tap('Refresh balance');
    await wait(find.text('1 ETH'));
    await tap('Copy address');
    await wait(find.text('Address copied.'));
    expect((await Clipboard.getData(Clipboard.kTextPlain))?.text, created);
    await tap('Show receive QR');
    await wait(find.byKey(const Key('receive-qr')));
    expect(find.byType(QrImageView), findsOneWidget);
    await tap('Done');
    await startSend(first: true);
    await confirmSend();
    expect(
        await network.chain('eth_getCode', [created, 'latest']), isNot('0x'));
    expect(await balance() - before, BigInt.from(1000000000000000));
    frozenBlock = await network.chain('eth_blockNumber', []) as String;
    dropAcknowledgement = true;
    await startSend();
    const unconfirmed = 'Submission unconfirmed. Check the receipt or retry.';
    await wait(find.text(unconfirmed));
    expect(wireSubmissions, hasLength(1));
    await boot('new-restore', session: 'reopened');
    await tap('Unlock');
    await unlock();
    await wait(find.text(unconfirmed));
    expect(find.text('Send ETH'), findsNothing);
    await tap('Resubmit same transfer');
    await unlock();
    await confirmSend();
    expect(wireSubmissions, hasLength(2));
    expect(wireSubmissions.last, equals(wireSubmissions.first));
    final settledTransfer = Operation(wireSubmissions.last);
    expect(await balance() - before, BigInt.from(2000000000000000));
    final nonce = await network.chain('eth_call', [
      {
        'to': entryPoint,
        'data': '0x35567e1a${created.substring(2).padLeft(64, '0')}${'0' * 64}'
      },
      'latest'
    ]);
    expect(BigInt.parse(nonce), BigInt.two);
    expect(
        await _Store('$ns/new-restore')
            .read('equalflow/ethlabs/v1/pending/$created'),
        isNull);
    debugPrint('ETHLABS_RETRY_CONFIRMED');
    final priorKeys = await PqKeys.restore(initialWords);
    final backupStore = _Store('$ns/new-restore');
    final originalBackup =
        await backupStore.read('equalflow/ethlabs/v1/backup');
    Future<String> enterRotationBackup() async {
      await tap('Rotate signing key');
      final wordsWidget = find.byKey(const Key('backup-words'));
      await wait(wordsWidget);
      final words = t.widget<Text>(wordsWidget).data!;
      await tap('I saved the words');
      await wait(find.byKey(const Key('rotation-backup-input')));
      return words;
    }

    final backupInput = find.byKey(const Key('rotation-backup-input'));
    await enterRotationBackup();
    await t.enterText(backupInput, initialWords);
    await tap('Verify backup');
    await wait(find.text(
        'The replacement phrase did not match. Your current key is still active.'));
    expect(find.text('Confirm key rotation'), findsNothing);
    expect(await backupStore.read('equalflow/ethlabs/v1/pending/$created'),
        isNull);

    final replacementWords = await enterRotationBackup();
    final replacement = await PqKeys.restore(replacementWords);
    await t.enterText(backupInput, replacementWords);
    await tap('Verify backup');
    await wait(find.text('Confirm key rotation'));
    wireSubmissions.clear();
    frozenBlock = await network.chain('eth_blockNumber', []) as String;
    dropAcknowledgement = true;
    await tap('Confirm rotation');
    await unlock();
    const rotationUnknown =
        'Rotation submission unconfirmed. Check the receipt or retry.';
    await wait(find.text(rotationUnknown));
    expect(wireSubmissions, hasLength(1));
    expect(
        await backupStore.read('equalflow/ethlabs/v1/backup') == originalBackup,
        isTrue);
    final journal = PendingTransfer.decode(
        (await backupStore.read('equalflow/ethlabs/v1/pending/$created'))!);
    expect(journal.replacementPhrase == replacementWords, isTrue);

    await boot('new-restore', session: 'rotation-interrupted');
    await tap('Unlock');
    await unlock();
    await wait(find.text(rotationUnknown));
    expect(find.text('Send ETH'), findsNothing);
    // Let the next unlock see the receipt and new owner together.
    frozenBlock = null;
    final end = DateTime.now().add(const Duration(seconds: 45));
    while (await network.receipt(journal.operation) == Settlement.pending) {
      if (DateTime.now().isAfter(end)) {
        throw StateError('Rotation did not settle.');
      }
      await Future<void>.delayed(const Duration(milliseconds: 250));
    }
    // A failed backup write must leave the journal for a later retry.
    await boot('new-restore', session: 'rotation-write-failed',
        beforeWrite: (key) {
      if (key == 'equalflow/ethlabs/v1/backup') {
        throw StateError(
            'Simulated storage failure during backup replacement.');
      }
    });
    await tap('Unlock');
    await unlock();
    await wait(find
        .text('Wallet action incomplete. Check the local network and signer.'));
    expect(
        await backupStore.read('equalflow/ethlabs/v1/backup'), originalBackup);
    expect(await backupStore.read('equalflow/ethlabs/v1/pending/$created'),
        isNotNull);
    // Interrupt journal cleanup after the new backup has been written.
    await boot('new-restore', session: 'rotation-cleanup', beforeDelete: (key) {
      if (key == 'equalflow/ethlabs/v1/pending/$created') {
        throw StateError(
            'Simulated interruption before deleting the rotation journal.');
      }
    });
    await tap('Unlock');
    await unlock();
    await wait(find
        .text('Wallet action incomplete. Check the local network and signer.'));
    expect(
        await backupStore.read('equalflow/ethlabs/v1/backup') != originalBackup,
        isTrue);
    expect(await backupStore.read('equalflow/ethlabs/v1/pending/$created'),
        isNotNull);

    await boot('new-restore', session: 'rotation-confirmed');
    await tap('Unlock');
    await unlock();
    await wait(find.text('Signing key rotated.'));
    expect(t.widget<SelectableText>(addressWidget).data, created);
    expect(await backupStore.read('equalflow/ethlabs/v1/pending/$created'),
        isNull);
    expect(
        await backupStore.read('equalflow/ethlabs/v1/backup') != originalBackup,
        isTrue);

    // Simulate a device that kept its old backup while the owner rotated.
    final staleStore = _Store('$ns/stale');
    await staleStore.write('equalflow/ethlabs/v1/backup', originalBackup);
    await staleStore.write(
        'pqcwallet/pin-sha256', await backupStore.read('pqcwallet/pin-sha256'));
    final stalePendingKey = 'equalflow/ethlabs/v1/pending/$created';
    await staleStore.write(
        stalePendingKey, PendingTransfer(settledTransfer).encode());
    await boot('stale');
    await tap('Restore wallet');
    await unlock();
    await wait(find.byKey(const Key('phrase')));
    expect(await staleStore.read(stalePendingKey), isNull);
    await t.enterText(find.byKey(const Key('phrase')), initialWords);
    await tap('Restore');
    await wait(find.byKey(const Key('restore-address')));
    await t.enterText(find.byKey(const Key('restore-address')), created);
    await tap('Open account');
    await wait(find.text(
        'Check the active owner phrase and that ECDSA recovery is disabled.'));
    expect(
        await staleStore.read('equalflow/ethlabs/v1/backup'), originalBackup);

    await tap('Restore wallet');
    await unlock();
    await wait(find.byKey(const Key('phrase')));
    await t.enterText(find.byKey(const Key('phrase')), replacementWords);
    await tap('Restore');
    await wait(find.byKey(const Key('restore-address')));
    await t.enterText(find.byKey(const Key('restore-address')), created);
    await tap('Open account');
    await wait(find.text('Wallet restored.'));
    expect(t.widget<SelectableText>(addressWidget).data, created);
    expect(await staleStore.read('equalflow/ethlabs/v1/backup'),
        isNot(originalBackup));
    await boot('stale', session: 'restored-in-place');
    await tap('Unlock');
    await unlock();
    await wait(addressWidget);
    expect(t.widget<SelectableText>(addressWidget).data, created);
    await startSend();
    await confirmSend();
    expect(await balance() - before, BigInt.from(3000000000000000));

    await boot('after-rotation');
    await tap('Restore wallet');
    await pin();
    await wait(find.byKey(const Key('phrase')));
    await t.enterText(find.byKey(const Key('phrase')), replacementWords);
    await tap('Restore');
    await wait(find.byKey(const Key('restore-address')));
    await t.enterText(find.byKey(const Key('restore-address')), created);
    await tap('Open account');
    await wait(addressWidget);
    expect(t.widget<SelectableText>(addressWidget).data, created);
    final currentAccount =
        await network.open(replacement.publicKey, originalAddress: created);
    final retired =
        await network.prepare(currentAccount, recipient, parseEth('0.001'));
    expect(BigInt.parse(retired.fields['nonce']!), BigInt.from(4));
    await expectLater(network.submit(retired, priorKeys, (_) async {}),
        throwsA(isA<RpcRejected>().having((e) => e.code, 'code', -32507)));
    expect(await balance() - before, BigInt.from(3000000000000000));
    await startSend();
    await confirmSend();
    expect(await balance() - before, BigInt.from(4000000000000000));
    debugPrint('ETHLABS_MOBILE_ROTATION_CONFIRMED');
    debugPrint('NEW_ETHLABS_WALLET_CONFIRMED');
    for (final profile in [
      'backup',
      'restore',
      'new',
      'new-restore',
      'stale',
      'after-rotation'
    ]) {
      final store = _Store('$ns/$profile');
      await store.delete('equalflow/ethlabs/v1/backup');
      await store.delete('pqcwallet/pin-sha256');
    }
  }, timeout: const Timeout(Duration(minutes: 8)));
}
