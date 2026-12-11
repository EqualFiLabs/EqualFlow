import 'dart:convert';
import 'package:bip39/bip39.dart' as bip39;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:qr_flutter/qr_flutter.dart';

import 'pq/pending_transfer.dart';
import 'pq/restore_existing.dart';

import 'pq/signer.dart';
import 'pq/transfer.dart';
import 'services/key_value_store.dart';
import 'services/pin_service.dart';
import 'services/secure_storage.dart';
import 'theme/theme.dart';
import 'ui/dialogs/pin_dialog.dart';

const _originalBackup = 'equalflow/pq/v1/phrase';
const _ethlabsBackup = 'equalflow/ethlabs/v1/backup';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final store = SecureStorage.instance;
  final legacy = !const bool.fromEnvironment('ETHLABS', defaultValue: true) ||
      (await store.read(_ethlabsBackup) == null &&
          await store.read(_originalBackup) != null);
  runApp(MaterialApp(
      theme: cyberpunkTheme(),
      home: WalletPage(
        store: store,
        network: await localNetwork(legacy: legacy),
        factory: const String.fromEnvironment('PQ_FACTORY'),
      )));
}

Future<Transfer> localNetwork({bool legacy = false}) async {
  final chain =
      localRpc(const int.fromEnvironment('CHAIN_PORT', defaultValue: 8545));
  final bundler = localRpc(const int.fromEnvironment('BUNDLER_PORT',
      defaultValue: int.fromEnvironment('ALTO_PORT', defaultValue: 4337)));
  if (legacy) return Transfer(chain, bundler);
  return EthlabsTransfer(chain, bundler,
      EthlabsRelease(await rootBundle.loadString(ethlabsReleaseAsset)));
}

class WalletPage extends StatefulWidget {
  final KeyValueStore store;
  final Transfer network;
  final String factory;
  const WalletPage(
      {super.key,
      required this.store,
      required this.network,
      required this.factory});
  @override
  State<WalletPage> createState() => _WalletPageState();
}

class _WalletPageState extends State<WalletPage> {
  bool get _ethlabs => widget.network is EthlabsTransfer;
  String get backupKey => _ethlabs ? _ethlabsBackup : _originalBackup;
  final _recipient = TextEditingController(), _amount = TextEditingController();
  Account? _account;
  PqSigner? _keys;
  PendingTransfer? _pending;
  BigInt? _balance;
  String _status = '';
  bool _busy = false;

  @override
  void dispose() {
    _recipient.dispose();
    _amount.dispose();
    super.dispose();
  }

  Future<void> _run(Future<void> Function() action) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _status = '';
    });
    try {
      await action();
    } on FormatException {
      _status = 'Check the recovery phrase, address, or amount and try again.';
    } on GasQuoteException catch (e) {
      _status = e.message;
    } on RpcRejected catch (e) {
      _status = e.toString();
    } catch (_) {
      _status = 'Wallet action incomplete. Check the local network and signer.';
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<bool> _authenticate({bool allowSetup = false}) async {
    final pins = PinService(store: widget.store);
    final exists = await pins.hasPin();
    if (!mounted) return false;
    if (!exists) {
      if (!allowSetup) return false;
      if (await widget.store.read(_originalBackup) != null ||
          await widget.store.read(_ethlabsBackup) != null) {
        _status =
            'Wallet PIN unavailable. Restore your backup on a fresh installation.';
        return false;
      }
      if (!mounted) return false;
      final pin = await showPinSetupDialog(context);
      if (pin == null) return false;
      await pins.setPin(pin);
      return true;
    }
    final pin = await showPinEntryDialog(context);
    if (pin == null) return false;
    final allowed = await pins.verify(pin);
    if (!allowed) _status = 'Incorrect PIN.';
    return allowed;
  }

  Future<String?> _phraseDialog(String? generated) async {
    String entered = '';
    final accepted = await showDialog<bool>(
        context: context,
        barrierDismissible: false,
        builder: (ctx) => AlertDialog(
              title: Text(
                  generated == null ? 'Restore wallet' : 'Back up your wallet'),
              content: SingleChildScrollView(
                  child: Column(mainAxisSize: MainAxisSize.min, children: [
                if (generated != null) ...[
                  const Text(
                      'Write these 12 words in order and store them privately.'),
                  const SizedBox(height: 12),
                  Text(generated, key: const Key('backup-words')),
                ] else
                  TextField(
                      key: const Key('phrase'),
                      obscureText: true,
                      autocorrect: false,
                      enableSuggestions: false,
                      enableIMEPersonalizedLearning: false,
                      onChanged: (v) => entered = v,
                      decoration: const InputDecoration(
                          labelText: '12-word recovery phrase')),
              ])),
              actions: [
                TextButton(
                    onPressed: () => Navigator.pop(ctx),
                    child: const Text('Cancel')),
                FilledButton(
                    onPressed: () => Navigator.pop(ctx, true),
                    child: Text(
                        generated == null ? 'Restore' : 'I saved the words')),
              ],
            ));
    return accepted == true ? generated ?? entered.trim() : null;
  }

  Future<void> _replacementKey() async {
    if (!await _authenticate(allowSetup: true) || !mounted) return;
    final words = await _phraseDialog(bip39.generateMnemonic());
    if (words == null) return;
    final keys = await PqKeys.restore(words);
    if (!mounted) return;
    await showDialog<void>(
        context: context,
        builder: (ctx) => AlertDialog(
                scrollable: true,
                title: const Text('Replacement public key'),
                content: Column(mainAxisSize: MainAxisSize.min, children: [
                  const Text(
                      'Keep the original account address with your saved words. Give only this public key to the current owner for rotation.'),
                  SelectableText(keys.publicKey,
                      key: const Key('replacement-key')),
                ]),
                actions: [
                  TextButton(
                      onPressed: () => Navigator.pop(ctx),
                      child: const Text('Done'))
                ]));
  }

  Future<void> _open(String action) async {
    if (!_ethlabs && !RegExp(r'^0x[0-9a-fA-F]{40}$').hasMatch(widget.factory)) {
      _status = 'Open this wallet with the original EqualFlow local launcher.';
      return;
    }
    if (!await _authenticate(allowSetup: action != 'Unlock') || !mounted) {
      return;
    }
    final existing = await widget.store.read(backupKey);
    if (!mounted) return;
    final backup =
        _ethlabs && existing != null ? jsonDecode(existing) as Map : null;
    final replacing =
        _ethlabs && action == 'Restore wallet' && existing != null;
    String? phrase = backup == null ? existing : backup['phrase'] as String;
    String? address = backup?['address'] as String?;
    if (_ethlabs && existing != null && address != null) {
      final clear = await reconcilePendingForRestore(
        store: widget.store,
        pendingKey: _pendingKey(address),
        address: address,
        receipt: (operation) => widget.network.receipt(operation),
      );
      if (replacing && !clear) {
        _status = 'Resolve the pending operation before replacing this backup.';
        return;
      }
    }
    if (action == 'Unlock') {
      if (phrase == null) {
        _status = 'Create or restore a wallet first.';
        return;
      }
    } else {
      if (existing != null && !replacing) {
        _status = 'This device already has a wallet. Choose Unlock.';
        return;
      }
      phrase = await _phraseDialog(
          action == 'Create wallet' ? bip39.generateMnemonic() : null);
      if (phrase == null || !mounted) return;
      if (_ethlabs && action == 'Restore wallet') {
        String entered = '';
        address = await showDialog<String>(
            context: context,
            builder: (ctx) => AlertDialog(
                    title: const Text('Restore account address'),
                    content: TextField(
                        key: const Key('restore-address'),
                        onChanged: (v) => entered = v.trim(),
                        decoration: InputDecoration(
                            labelText:
                                'Original address (required after rotation)',
                            helperText: replacing
                                ? 'Enter the address already saved on this device.'
                                : 'Leave blank to derive the initial address.')),
                    actions: [
                      TextButton(
                          onPressed: () => Navigator.pop(ctx),
                          child: const Text('Cancel')),
                      FilledButton(
                          onPressed: () => Navigator.pop(ctx, entered),
                          child: const Text('Open account'))
                    ]));
        if (address == null) return;
        if (address.isEmpty) address = null;
      }
    }
    if (replacing) {
      final restored = await restoreExistingEthlabsWallet(
        store: widget.store,
        backupKey: backupKey,
        pendingKey: _pendingKey(backup!['address'] as String),
        phrase: phrase,
        address: address ?? '',
        deriveKeys: PqKeys.restore,
        openAccount: (owner, originalAddress) =>
            (widget.network as EthlabsTransfer)
                .open(owner, originalAddress: originalAddress),
      );
      _keys = restored.keys;
      _account = restored.account;
      _pending = null;
      await _refreshBalance();
      _status = 'Wallet restored.';
      return;
    }
    var keys = await PqKeys.restore(phrase);
    final network = widget.network;
    final storedPending = address == null ? null : await _readPending(address);
    String? rotationBlock;
    if (storedPending != null && storedPending.isRotation) {
      // The old phrase can fail the owner check after inclusion, even if
      // the app has yet to write the replacement backup.
      final replacement = await _rotationKeys(storedPending);
      rotationBlock = await network.chain('eth_blockNumber', []) as String;
      if (await network.receipt(storedPending.operation,
              atBlock: rotationBlock) ==
          Settlement.confirmed) {
        keys = replacement;
      }
    }
    final account = network is EthlabsTransfer
        ? await network.open(keys.publicKey,
            originalAddress: address, atBlock: rotationBlock)
        : Account.predict(keys, widget.factory,
            await rootBundle.loadString('assets/pq-account.hex'));
    if (!_ethlabs) await network.checkAccount(account);
    if (existing == null) await _writeBackup(phrase, account.address);
    final pending = storedPending ?? await _readPending(account.address);
    _keys = keys;
    _account = account;
    _pending = pending;
    await _refreshBalance();
    if (pending != null) await _checkReceipt();
  }

  Future<void> _writeBackup(String phrase, String address) =>
      widget.store.write(
          backupKey,
          _ethlabs
              ? jsonEncode({'phrase': phrase, 'address': address})
              : phrase);

  String _pendingKey(String address) =>
      'equalflow/${_ethlabs ? 'ethlabs' : 'pq'}/v1/pending/$address';

  Future<PendingTransfer?> _readPending(String address) async {
    final saved = await widget.store.read(_pendingKey(address));
    if (saved == null) return null;
    final pending = PendingTransfer.decode(saved);
    if (pending.operation.fields['sender'] != address) {
      throw StateError('Stored operation belongs to another account.');
    }
    return pending;
  }

  Future<PqKeys> _rotationKeys(PendingTransfer pending) async {
    final keys = await PqKeys.restore(pending.replacementPhrase!);
    if (!(widget.network as EthlabsTransfer)
        .matchesRotation(pending.operation, keys.publicKey)) {
      throw StateError(
          'Replacement backup does not match the signed rotation.');
    }
    return keys;
  }

  Future<void> _refreshBalance() async {
    try {
      _balance = BigInt.parse(await widget.network
          .chain('eth_getBalance', [_account!.address, 'latest']));
    } catch (_) {
      _balance = null;
    }
  }

  Future<void> _savePending(PendingTransfer pending) async {
    await widget.store.write(_pendingKey(_account!.address), pending.encode());
    _pending = pending;
  }

  Future<void> _checkReceipt() async {
    final pending = _pending!;
    final Settlement result;
    try {
      result = await widget.network.receipt(pending.operation);
    } catch (_) {
      _status = 'Could not check confirmation. Try again when connected.';
      return;
    }
    if (result == Settlement.pending) return;
    if (pending.isRotation) {
      if (result == Settlement.confirmed) {
        final replacement = await _rotationKeys(pending);
        final next = await (widget.network as EthlabsTransfer)
            .open(replacement.publicKey, originalAddress: _account!.address);
        // Reopening after the backup write and before journal deletion is safe.
        await _writeBackup(pending.replacementPhrase!, next.address);
        _account = next;
        _keys = replacement;
      } else {
        await widget.network.checkAccount(_account!);
      }
    }
    await widget.store.delete(_pendingKey(_account!.address));
    _pending = null;
    _status = switch (result) {
      Settlement.confirmed =>
        pending.isRotation ? 'Signing key rotated.' : 'Transfer confirmed.',
      Settlement.reverted => pending.isRotation
          ? 'Rotation failed onchain. Your current key is still active.'
          : 'Transfer failed onchain. A network fee may have been charged.',
      Settlement.superseded => 'Another operation used this nonce.',
      Settlement.pending => throw StateError('Transfer still pending.'),
    };
    await _refreshBalance();
  }

  Future<void> _resubmit() async {
    if (!await _authenticate()) return;
    await _checkReceipt();
    final pending = _pending;
    // A fresh receipt check prevents retrying an already resolved operation.
    if (pending == null || _status.isNotEmpty) return;
    try {
      await widget.network.broadcast(pending.operation);
      await _savePending(pending.acknowledge());
    } catch (_) {
      // A retry may race an earlier inclusion or receive an already-known
      // response. Preserve the signed operation until the chain resolves it.
      await _checkReceipt();
      if (_pending != null && _status.isEmpty) {
        _status =
            'Retry was not acknowledged. Check confirmation before retrying again.';
      }
      return;
    }
    await _checkReceipt();
  }

  Future<void> _receiveQr(Account account) async {
    await showDialog<void>(
        context: context,
        builder: (ctx) => AlertDialog(
                title: const Text('Receive ETH'),
                scrollable: true,
                content: Center(
                    child: QrImageView(
                        key: const Key('receive-qr'),
                        data: 'ethereum:${account.address}@$localChain',
                        size: 220,
                        backgroundColor: Colors.white,
                        semanticsLabel: 'Wallet receive address')),
                actions: [
                  TextButton(
                      onPressed: () => Navigator.pop(ctx),
                      child: const Text('Done'))
                ]));
  }

  Future<void> _send() async {
    final account = _account!;
    final recipient = _recipient.text.trim(), amount = _amount.text.trim();
    final op =
        await widget.network.prepare(account, recipient, parseEth(amount));
    if (!mounted) return;
    final approved = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
              scrollable: true,
              title: const Text('Confirm transfer'),
              content: Text('$amount ETH to $recipient\n\n'
                  '${op.fields.containsKey('factory') ? 'Your first send deploys the wallet. The fee below includes deployment.\n\n' : ''}'
                  'Maximum network fee: ${formatEth(op.maximumFee)} ETH\n'
                  'Submission via the configured bundler'),
              actions: [
                TextButton(
                    onPressed: () => Navigator.pop(ctx),
                    child: const Text('Cancel')),
                FilledButton(
                    onPressed: () => Navigator.pop(ctx, true),
                    child: const Text('Confirm')),
              ],
            ));
    if (approved != true || !mounted || !await _authenticate()) return;
    await _submitOperation(op);
  }

  Future<void> _rotate() async {
    final account = _account! as EthlabsAccount;
    final network = widget.network as EthlabsTransfer;
    if (await network.chain('eth_getCode', [account.address, 'latest']) ==
        '0x') {
      _status =
          'Send a transfer to deploy this wallet before rotating its key.';
      return;
    }
    if (!mounted) return;
    final words = await _phraseDialog(bip39.generateMnemonic());
    if (words == null || !mounted) return;
    String entered = '';
    final verified = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
              title: const Text('Verify replacement backup'),
              scrollable: true,
              content: Column(mainAxisSize: MainAxisSize.min, children: [
                const Text(
                    'Keep this wallet address with the replacement phrase. Enter the 12 words you saved.'),
                SelectableText(account.address),
                TextField(
                    key: const Key('rotation-backup-input'),
                    obscureText: true,
                    autocorrect: false,
                    enableSuggestions: false,
                    enableIMEPersonalizedLearning: false,
                    onChanged: (value) => entered = value,
                    decoration:
                        const InputDecoration(labelText: 'Replacement phrase')),
              ]),
              actions: [
                TextButton(
                    onPressed: () => Navigator.pop(ctx),
                    child: const Text('Cancel')),
                FilledButton(
                    onPressed: () => Navigator.pop(ctx, true),
                    child: const Text('Verify backup')),
              ],
            ));
    if (verified != true || !mounted) return;
    if (entered.trim().split(RegExp(r'\s+')).join(' ') != words) {
      _status =
          'The replacement phrase did not match. Your current key is still active.';
      return;
    }
    final replacement = await PqKeys.restore(words);
    final op = await network.prepareRotation(account, replacement.publicKey);
    if (!mounted) return;
    final approved = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
              title: const Text('Confirm key rotation'),
              scrollable: true,
              content: Text(
                  'Your wallet address stays the same. The current key stops authorizing transactions after confirmation.\n\n'
                  'Maximum network fee: ${formatEth(op.maximumFee)} ETH'),
              actions: [
                TextButton(
                    onPressed: () => Navigator.pop(ctx),
                    child: const Text('Cancel')),
                FilledButton(
                    onPressed: () => Navigator.pop(ctx, true),
                    child: const Text('Confirm rotation')),
              ],
            ));
    if (approved != true || !mounted || !await _authenticate()) return;
    await _submitOperation(op, replacementPhrase: words);
  }

  Future<void> _submitOperation(Operation op,
      {String? replacementPhrase}) async {
    try {
      await widget.network.submit(
          op,
          _keys!,
          (signed) => _savePending(
              PendingTransfer(signed, replacementPhrase: replacementPhrase)));
    } on RpcRejected catch (e) {
      if ([-32500, -32502, -32507, -32602].contains(e.code)) {
        await widget.store.delete(_pendingKey(_account!.address));
        _pending = null;
        _status = 'Bundler declined the operation (code ${e.code}).';
        return;
      }
      if (_pending == null) rethrow;
      return;
    } catch (_) {
      if (_pending == null) rethrow;
      return;
    }
    await _savePending(_pending!.acknowledge());
    await _checkReceipt();
  }

  @override
  Widget build(BuildContext context) {
    final account = _account;
    final pending = _pending;
    return Scaffold(
        appBar: AppBar(title: const Text('EqualFlow')),
        body: SafeArea(
          child: SingleChildScrollView(
              padding: const EdgeInsets.all(24),
              child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Text('Local ETH wallet',
                        style: Theme.of(context).textTheme.headlineMedium),
                    const SizedBox(height: 20),
                    if (_status.isNotEmpty) ...[
                      Text(_status, key: const Key('status')),
                      const SizedBox(height: 12),
                    ],
                    if (account == null) ...[
                      if (_ethlabs)
                        OutlinedButton(
                            onPressed:
                                _busy ? null : () => _run(_replacementKey),
                            child: const Text('Prepare replacement key')),
                      for (final action in [
                        'Unlock',
                        'Create wallet',
                        'Restore wallet'
                      ])
                        OutlinedButton(
                            onPressed:
                                _busy ? null : () => _run(() => _open(action)),
                            child: Text(action)),
                    ] else ...[
                      Text('Balance',
                          style: Theme.of(context).textTheme.titleMedium),
                      Text(
                          _balance == null
                              ? 'Unavailable'
                              : '${formatEth(_balance!)} ETH',
                          key: const Key('eth-balance'),
                          style: Theme.of(context).textTheme.headlineMedium),
                      const SizedBox(height: 12),
                      Text('Receive ETH',
                          style: Theme.of(context).textTheme.titleLarge),
                      SelectableText(account.address,
                          key: const Key('receive-address')),
                      Wrap(spacing: 8, children: [
                        OutlinedButton(
                            onPressed: _busy
                                ? null
                                : () => _run(() async {
                                      await Clipboard.setData(
                                          ClipboardData(text: account.address));
                                      _status = 'Address copied.';
                                    }),
                            child: const Text('Copy address')),
                        OutlinedButton(
                            onPressed: _busy ? null : () => _receiveQr(account),
                            child: const Text('Show receive QR')),
                        TextButton(
                            onPressed:
                                _busy ? null : () => _run(_refreshBalance),
                            child: const Text('Refresh balance')),
                      ]),
                      const SizedBox(height: 24),
                      if (pending == null) ...[
                        TextField(
                            controller: _recipient,
                            enabled: !_busy,
                            autocorrect: false,
                            decoration: const InputDecoration(
                                labelText: 'Recipient address')),
                        const SizedBox(height: 12),
                        TextField(
                            controller: _amount,
                            enabled: !_busy,
                            keyboardType: const TextInputType.numberWithOptions(
                                decimal: true),
                            decoration: const InputDecoration(
                                labelText: 'Amount in ETH')),
                        FilledButton(
                            onPressed: _busy ? null : () => _run(_send),
                            child: const Text('Send ETH')),
                        if (_ethlabs)
                          TextButton(
                              onPressed: _busy ? null : () => _run(_rotate),
                              child: const Text('Rotate signing key')),
                      ] else ...[
                        Text(
                            pending.isRotation
                                ? (pending.acknowledged
                                    ? 'Rotation submitted. Awaiting confirmation.'
                                    : 'Rotation submission unconfirmed. Check the receipt or retry.')
                                : (pending.acknowledged
                                    ? 'Submitted. Awaiting confirmation.'
                                    : 'Submission unconfirmed. Check the receipt or retry.'),
                            key: const Key('transfer-state')),
                        SelectableText(pending.operation.digest),
                        OutlinedButton(
                            onPressed: _busy ? null : () => _run(_checkReceipt),
                            child: const Text('Check receipt')),
                        TextButton(
                            onPressed: _busy ? null : () => _run(_resubmit),
                            child: Text(pending.isRotation
                                ? 'Resubmit same rotation'
                                : 'Resubmit same transfer')),
                      ],
                      TextButton(
                          onPressed: _busy
                              ? null
                              : () => setState(() {
                                    _keys = null;
                                    _account = null;
                                    _pending = null;
                                    _balance = null;
                                    _status = '';
                                    _recipient.clear();
                                    _amount.clear();
                                  }),
                          child: const Text('Lock')),
                    ],
                    if (_busy) const LinearProgressIndicator(),
                  ])),
        ));
  }
}
