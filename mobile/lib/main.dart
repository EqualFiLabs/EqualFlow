import 'dart:convert';
import 'package:bip39/bip39.dart' as bip39;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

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
  PqKeys? _keys;
  Operation? _pending;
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
    String? phrase = backup == null ? existing : backup['phrase'] as String;
    String? address = backup?['address'] as String?;
    if (action == 'Unlock') {
      if (phrase == null) {
        _status = 'Create or restore a wallet first.';
        return;
      }
    } else {
      if (existing != null) {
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
                        decoration: const InputDecoration(
                            labelText:
                                'Original address (required after rotation)',
                            helperText:
                                'Leave blank to derive the initial address.')),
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
    final keys = await PqKeys.restore(phrase);
    final account = _ethlabs
        ? await (widget.network as EthlabsTransfer)
            .open(keys.publicKey, originalAddress: address)
        : Account.predict(keys, widget.factory,
            await rootBundle.loadString('assets/pq-account.hex'));
    if (!_ethlabs) await widget.network.checkAccount(account);
    if (existing == null) {
      await widget.store.write(
          backupKey,
          _ethlabs
              ? jsonEncode({'phrase': phrase, 'address': account.address})
              : phrase);
    }
    final saved = await widget.store.read(_pendingKey(account));
    _pending = saved == null
        ? null
        : Operation(Map<String, String>.from(jsonDecode(saved) as Map));
    if (_pending != null && _pending!.fields['sender'] != account.address) {
      throw StateError('Stored transfer belongs to another account.');
    }
    _keys = keys;
    _account = account;
  }

  String _pendingKey(Account account) =>
      'equalflow/${_ethlabs ? 'ethlabs' : 'pq'}/v1/pending/${account.address}';

  Future<void> _checkReceipt() async {
    final account = _account!;
    final result = await widget.network.receipt(_pending!);
    if (result == Settlement.pending) {
      _status = 'Awaiting inclusion. Check the receipt before sending again.';
      return;
    }
    await widget.store.delete(_pendingKey(account));
    _pending = null;
    _status = switch (result) {
      Settlement.confirmed => 'Transfer confirmed.',
      Settlement.reverted => 'Transfer reverted.',
      _ => 'Another operation used this nonce.',
    };
  }

  Future<void> _send() async {
    final account = _account!, keys = _keys!;
    final recipient = _recipient.text.trim(), amount = _amount.text.trim();
    final op =
        await widget.network.prepare(account, recipient, parseEth(amount));
    if (!mounted) return;
    final approved = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
              scrollable: true,
              title: const Text('Confirm transfer'),
              content: Text(
                  '$amount ETH to $recipient\n\nMaximum network fee: ${op.maximumFee} wei'),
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
    try {
      await widget.network.submit(op, keys, (signed) async {
        await widget.store
            .write(_pendingKey(account), jsonEncode(signed.fields));
        _pending = signed;
      });
    } on RpcRejected catch (e) {
      if ([-32500, -32502, -32507, -32602].contains(e.code)) {
        await widget.store.delete(_pendingKey(account));
        _pending = null;
      }
      rethrow;
    }
    await _checkReceipt();
  }

  @override
  Widget build(BuildContext context) {
    final account = _account;
    return Scaffold(
        appBar: AppBar(title: const Text('EqualFlow')),
        body: SafeArea(
          child: ListView(padding: const EdgeInsets.all(24), children: [
            Text('Local ETH wallet',
                style: Theme.of(context).textTheme.headlineMedium),
            const SizedBox(height: 20),
            if (account == null) ...[
              if (_ethlabs)
                OutlinedButton(
                    onPressed: _busy ? null : () => _run(_replacementKey),
                    child: const Text('Prepare replacement key')),
              for (final action in [
                'Unlock',
                'Create wallet',
                'Restore wallet'
              ])
                OutlinedButton(
                    onPressed: _busy ? null : () => _run(() => _open(action)),
                    child: Text(action)),
            ] else ...[
              Text('Receive ETH',
                  style: Theme.of(context).textTheme.titleLarge),
              SelectableText(account.address,
                  key: const Key('receive-address')),
              const SizedBox(height: 24),
              TextField(
                  controller: _recipient,
                  enabled: !_busy,
                  autocorrect: false,
                  decoration:
                      const InputDecoration(labelText: 'Recipient address')),
              const SizedBox(height: 12),
              TextField(
                  controller: _amount,
                  enabled: !_busy,
                  keyboardType:
                      const TextInputType.numberWithOptions(decimal: true),
                  decoration:
                      const InputDecoration(labelText: 'Amount in ETH')),
              if (_pending == null)
                FilledButton(
                    onPressed: _busy ? null : () => _run(_send),
                    child: const Text('Send ETH'))
              else ...[
                SelectableText(_pending!.digest),
                OutlinedButton(
                    onPressed: _busy ? null : () => _run(_checkReceipt),
                    child: const Text('Check receipt')),
                TextButton(
                    onPressed: _busy
                        ? null
                        : () => _run(() async {
                              if (!await _authenticate()) return;
                              await _checkReceipt();
                              if (_pending != null) {
                                await widget.network.broadcast(_pending!);
                                await _checkReceipt();
                              }
                            }),
                    child: const Text('Resubmit same transfer')),
              ],
              TextButton(
                  onPressed: _busy
                      ? null
                      : () => setState(() {
                            _keys = null;
                            _account = null;
                            _pending = null;
                            _status = '';
                            _recipient.clear();
                            _amount.clear();
                          }),
                  child: const Text('Lock')),
            ],
            if (_busy) const LinearProgressIndicator(),
            if (_status.isNotEmpty) Text(_status, key: const Key('status')),
          ]),
        ));
  }
}
