import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:pqc_wallet/pq/restore_existing.dart';
import 'package:pqc_wallet/pq/pending_transfer.dart';
import 'package:pqc_wallet/pq/signer.dart';
import 'package:pqc_wallet/pq/transfer.dart';

import 'support/memory_store.dart';

class _Keys implements PqSigner {
  @override
  final String publicKey;
  _Keys(this.publicKey);

  @override
  Future<String> sign(Uint8List digest) async => '0x';
}

class _WriteControlledStore extends MemoryStore {
  _WriteControlledStore(super.initial);

  Completer<void>? backupCommit;
  final backupWriteStarted = Completer<void>();
  bool failBackup = false;

  @override
  Future<void> write(String key, String? value) async {
    if (key == 'equalflow/ethlabs/v1/backup') {
      if (failBackup) throw StateError('Storage commit failed');
      if (!backupWriteStarted.isCompleted) backupWriteStarted.complete();
      await backupCommit?.future;
    }
    await super.write(key, value);
  }
}

void main() {
  const backupKey = 'equalflow/ethlabs/v1/backup';
  final oldKeys = _Keys('0x${'01' * 32}');
  final newKeys = _Keys('0x${'02' * 32}');
  final oldAccount = Account.predict(oldKeys, '0x${'11' * 20}', '0x6000');
  final address = oldAccount.address;
  final pendingKey = 'equalflow/ethlabs/v1/pending/$address';
  const oldPhrase = 'retired phrase';
  const newPhrase = 'replacement phrase';

  MemoryStore savedWallet() => MemoryStore({
        backupKey: jsonEncode({'phrase': oldPhrase, 'address': address}),
      });

  Future<({PqSigner keys, Account account})> replace(
    MemoryStore store, {
    String? enteredAddress,
    Future<Account> Function(String, String)? openAccount,
  }) =>
      restoreExistingEthlabsWallet(
        store: store,
        backupKey: backupKey,
        pendingKey: pendingKey,
        phrase: newPhrase,
        address: enteredAddress ?? address,
        deriveKeys: (phrase) async {
          expect(phrase, newPhrase);
          return newKeys;
        },
        openAccount: openAccount ??
            (owner, originalAddress) async {
              expect(owner, newKeys.publicKey);
              expect(originalAddress, address);
              return oldAccount;
            },
      );

  test('replaces the backup only after checking the active owner', () async {
    final store = savedWallet();
    var checked = false;
    final restored = await replace(
      store,
      openAccount: (owner, originalAddress) async {
        expect(owner, newKeys.publicKey);
        expect(originalAddress, address);
        expect(jsonDecode((await store.read(backupKey))!)['phrase'], oldPhrase);
        checked = true;
        return oldAccount;
      },
    );
    expect(checked, isTrue);
    expect(restored.keys, same(newKeys));
    expect(restored.account.address, address);
    expect(jsonDecode((await store.read(backupKey))!)['phrase'], newPhrase);
  });

  test('wrong original address leaves the retired backup intact', () async {
    final store = savedWallet();
    await expectLater(
      replace(
        store,
        enteredAddress: '0x${'ff' * 20}',
        openAccount: (_, __) async => fail('Must not check another wallet'),
      ),
      throwsA(isA<GasQuoteException>()),
    );
    expect(jsonDecode((await store.read(backupKey))!)['phrase'], oldPhrase);
  });

  test('pending operation blocks replacement', () async {
    final store = savedWallet();
    await store.write(pendingKey, 'pending');
    await expectLater(
      replace(store, openAccount: (_, __) async => fail('Must not open')),
      throwsA(isA<GasQuoteException>()),
    );
    expect(jsonDecode((await store.read(backupKey))!)['phrase'], oldPhrase);
  });

  test('rejected active owner leaves the retired backup intact', () async {
    final store = savedWallet();
    await expectLater(
      replace(
        store,
        openAccount: (_, __) async =>
            throw const GasQuoteException('Check the active owner phrase.'),
      ),
      throwsA(isA<GasQuoteException>()),
    );
    expect(jsonDecode((await store.read(backupKey))!)['phrase'], oldPhrase);
  });

  test('operation appearing during verification prevents overwrite', () async {
    final store = savedWallet();
    await expectLater(
      replace(
        store,
        openAccount: (_, __) async {
          await store.write(pendingKey, 'pending');
          return oldAccount;
        },
      ),
      throwsStateError,
    );
    expect(jsonDecode((await store.read(backupKey))!)['phrase'], oldPhrase);
  });

  test('restore reports success only after the backup write completes',
      () async {
    final store = _WriteControlledStore({
      backupKey: jsonEncode({'phrase': oldPhrase, 'address': address}),
    });
    store.backupCommit = Completer<void>();
    var completed = false;
    final restoring = replace(store).then((_) => completed = true);
    await store.backupWriteStarted.future;
    expect(completed, isFalse);
    expect(jsonDecode((await store.read(backupKey))!)['phrase'], oldPhrase);
    store.backupCommit!.complete();
    await restoring;
    expect(completed, isTrue);
    expect(jsonDecode((await store.read(backupKey))!)['phrase'], newPhrase);
  });

  test('storage failure leaves the retired backup intact', () async {
    final store = _WriteControlledStore({
      backupKey: jsonEncode({'phrase': oldPhrase, 'address': address}),
    })
      ..failBackup = true;
    await expectLater(replace(store), throwsStateError);
    expect(jsonDecode((await store.read(backupKey))!)['phrase'], oldPhrase);
  });

  final operation = Operation({'sender': address, 'nonce': '0x0'});

  for (final result in [
    Settlement.confirmed,
    Settlement.reverted,
    Settlement.superseded,
  ]) {
    test('settled $result journal clears without opening retired owner',
        () async {
      final store = savedWallet();
      await store.write(pendingKey, PendingTransfer(operation).encode());
      expect(
          await reconcilePendingForRestore(
            store: store,
            pendingKey: pendingKey,
            address: address,
            receipt: (seen) async {
              expect(seen.fields, operation.fields);
              return result;
            },
          ),
          isTrue);
      expect(await store.read(pendingKey), isNull);
      expect(await store.read(backupKey), isNotNull);
    });
  }

  test('unresolved operation still blocks backup replacement', () async {
    final store = savedWallet();
    final journal = PendingTransfer(operation).encode();
    await store.write(pendingKey, journal);
    expect(
        await reconcilePendingForRestore(
          store: store,
          pendingKey: pendingKey,
          address: address,
          receipt: (_) async => Settlement.pending,
        ),
        isFalse);
    expect(await store.read(pendingKey), journal);
  });

  test('confirmed local rotation retains its replacement journal', () async {
    final store = savedWallet();
    final journal =
        PendingTransfer(operation, replacementPhrase: newPhrase).encode();
    await store.write(pendingKey, journal);
    expect(
        await reconcilePendingForRestore(
          store: store,
          pendingKey: pendingKey,
          address: address,
          receipt: (_) async => Settlement.confirmed,
        ),
        isFalse);
    expect(await store.read(pendingKey), journal);
  });

  test('failed chain check leaves operation journal intact', () async {
    final store = savedWallet();
    final journal = PendingTransfer(operation).encode();
    await store.write(pendingKey, journal);
    await expectLater(
        reconcilePendingForRestore(
          store: store,
          pendingKey: pendingKey,
          address: address,
          receipt: (_) async => throw StateError('network unavailable'),
        ),
        throwsStateError);
    expect(await store.read(pendingKey), journal);
  });
}
