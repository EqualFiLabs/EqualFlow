import 'dart:convert';

import '../services/key_value_store.dart';
import 'pending_transfer.dart';
import 'signer.dart';
import 'transfer.dart';

/// Clears an operation only when the chain proves it has settled. A confirmed
/// local rotation must instead finish installing its journaled backup on Unlock.
Future<bool> reconcilePendingForRestore({
  required KeyValueStore store,
  required String pendingKey,
  required String address,
  required Future<Settlement> Function(Operation) receipt,
}) async {
  final saved = await store.read(pendingKey);
  if (saved == null) return true;
  final pending = PendingTransfer.decode(saved);
  if (pending.operation.fields['sender']?.toLowerCase() !=
      address.toLowerCase()) {
    throw StateError('Stored operation belongs to another account.');
  }
  final settlement = await receipt(pending.operation);
  if (settlement == Settlement.pending ||
      (pending.isRotation && settlement == Settlement.confirmed)) {
    return false;
  }
  if (await store.read(pendingKey) != saved) {
    throw StateError('Wallet operation changed during reconciliation.');
  }
  await store.delete(pendingKey);
  return true;
}

/// Replaces only the backup for the account already stored on this device.
/// The caller authenticates the PIN before requesting the replacement phrase.
Future<({PqSigner keys, Account account})> restoreExistingEthlabsWallet({
  required KeyValueStore store,
  required String backupKey,
  required String pendingKey,
  required String phrase,
  required String address,
  required Future<PqSigner> Function(String) deriveKeys,
  required Future<Account> Function(String, String) openAccount,
}) async {
  final saved = await store.read(backupKey);
  if (saved == null) throw StateError('No existing wallet backup.');
  final currentAddress =
      (jsonDecode(saved) as Map<String, dynamic>)['address'] as String;
  if (!RegExp(r'^0x[0-9a-fA-F]{40}$').hasMatch(address) ||
      address.toLowerCase() != currentAddress.toLowerCase()) {
    throw const GasQuoteException(
      'Enter the address already stored on this device.',
    );
  }
  if (await store.read(pendingKey) != null) {
    throw const GasQuoteException(
      'Resolve the pending operation before replacing this backup.',
    );
  }

  final keys = await deriveKeys(phrase);
  // EthlabsTransfer.open checks the pinned proxy, verifier, active owner and
  // disabled ECDSA recovery before this function writes any secret.
  final account = await openAccount(keys.publicKey, currentAddress);
  if (account.address.toLowerCase() != currentAddress.toLowerCase()) {
    throw StateError('Verified account address changed.');
  }
  if (await store.read(pendingKey) != null ||
      await store.read(backupKey) != saved) {
    throw StateError('Wallet state changed during restore.');
  }
  await store.write(
    backupKey,
    jsonEncode({'phrase': phrase, 'address': account.address}),
  );
  return (keys: keys, account: account);
}
