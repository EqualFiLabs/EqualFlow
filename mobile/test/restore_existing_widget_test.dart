import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pqc_wallet/main.dart';
import 'package:pqc_wallet/pq/pending_transfer.dart';
import 'package:pqc_wallet/pq/transfer.dart';
import 'package:pqc_wallet/services/pin_service.dart';

import 'support/memory_store.dart';

void main() {
  testWidgets('in-place restore requires PIN and a clear operation journal', (
    tester,
  ) async {
    const backupKey = 'equalflow/ethlabs/v1/backup';
    const address = '0x1234567890123456789012345678901234567890';
    final saved = jsonEncode({'phrase': 'retired phrase', 'address': address});
    final pending = PendingTransfer(Operation({
      'sender': address,
      'nonce': '0x0',
      'callData': '0x',
      'verificationGasLimit': '0x1',
      'preVerificationGas': '0x1',
      'callGasLimit': '0x1',
      'maxFeePerGas': '0x1',
      'maxPriorityFeePerGas': '0x1',
    }));
    final store = MemoryStore({
      backupKey: saved,
      'equalflow/ethlabs/v1/pending/$address': pending.encode(),
    });
    await PinService(store: store).setPin('1234');
    var nonce = '0x0';
    final network = EthlabsTransfer(
      (method, __) async => switch (method) {
        'eth_blockNumber' => '0x1',
        'eth_call' => nonce,
        'eth_getLogs' => <dynamic>[],
        _ => fail('Unexpected chain request: $method'),
      },
      (_, __) async => fail('A pending restore must not contact the bundler'),
      EthlabsRelease(File(ethlabsReleaseAsset).readAsStringSync()),
    );
    await tester.pumpWidget(
      MaterialApp(
        home: WalletPage(store: store, network: network, factory: ''),
      ),
    );

    await tester.tap(find.text('Restore wallet'));
    await tester.pump(const Duration(milliseconds: 300));
    expect(find.text('Enter wallet PIN'), findsOneWidget);
    await tester.enterText(find.byType(TextField), '0000');
    await tester.tap(find.descendant(
        of: find.byType(AlertDialog), matching: find.text('Unlock')));
    await tester.pumpAndSettle();
    expect(find.text('Incorrect PIN.'), findsOneWidget);
    expect(await store.read(backupKey), saved);

    await tester.tap(find.text('Restore wallet'));
    await tester.pump(const Duration(milliseconds: 300));
    expect(find.text('Enter wallet PIN'), findsOneWidget);
    await tester.enterText(find.byType(TextField), '1234');
    await tester.tap(find.descendant(
        of: find.byType(AlertDialog), matching: find.text('Unlock')));
    await tester.pumpAndSettle();
    expect(
      find.text('Resolve the pending operation before replacing this backup.'),
      findsOneWidget,
    );
    expect(find.byKey(const Key('phrase')), findsNothing);
    expect(await store.read(backupKey), saved);

    // Another device used the nonce; the retired signer must not be required
    // just to clear this settled transfer record.
    nonce = '0x1';
    await tester.tap(find.text('Restore wallet'));
    await tester.pump(const Duration(milliseconds: 300));
    await tester.enterText(find.byType(TextField), '1234');
    await tester.tap(find.descendant(
        of: find.byType(AlertDialog), matching: find.text('Unlock')));
    await tester.pump(const Duration(milliseconds: 350));
    expect(find.byKey(const Key('phrase')), findsOneWidget);
    expect(await store.read('equalflow/ethlabs/v1/pending/$address'), isNull);
  });
}
