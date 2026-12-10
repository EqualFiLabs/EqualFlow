import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pqc_wallet/main.dart';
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
    final store = MemoryStore({
      backupKey: saved,
      'equalflow/ethlabs/v1/pending/$address': jsonEncode({
        'operation': {'sender': address}
      }),
    });
    await PinService(store: store).setPin('1234');
    final network = EthlabsTransfer(
      (_, __) async => fail('A pending restore must not contact the chain'),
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
  });
}
