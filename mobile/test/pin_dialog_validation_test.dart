import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pqc_wallet/ui/dialogs/pin_dialog.dart';

void main() {
  testWidgets('new PIN requires at least four matching digits', (tester) async {
    String? savedPin;
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () async => savedPin = await showPinSetupDialog(context),
            child: const Text('Set PIN'),
          ),
        ),
      ),
    ));
    await tester.tap(find.text('Set PIN'));
    await tester.pumpAndSettle();

    for (final invalid in ['123', 'abcd', '12a4', ' 1234 ']) {
      await tester.enterText(find.byType(TextField).at(0), invalid);
      await tester.enterText(find.byType(TextField).at(1), invalid);
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(find.textContaining('Use at least 4 digits'), findsOneWidget);
      expect(find.byType(AlertDialog), findsOneWidget);
      expect(savedPin, isNull);
    }

    await tester.enterText(find.byType(TextField).at(0), '1234');
    await tester.enterText(find.byType(TextField).at(1), '4321');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('PINs do not match.'), findsOneWidget);
    expect(savedPin, isNull);

    await tester.enterText(find.byType(TextField).at(1), '1234');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(savedPin, '1234');
    expect(find.byType(AlertDialog), findsNothing);
  });

  testWidgets('unlock still accepts an existing non-numeric PIN',
      (tester) async {
    String? enteredPin;
    await tester.pumpWidget(MaterialApp(
      home: Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () async =>
                enteredPin = await showPinEntryDialog(context),
            child: const Text('Unlock wallet'),
          ),
        ),
      ),
    ));
    await tester.tap(find.text('Unlock wallet'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'abcd');
    await tester.tap(find.text('Unlock'));
    await tester.pumpAndSettle();
    expect(enteredPin, 'abcd');
  });
}
