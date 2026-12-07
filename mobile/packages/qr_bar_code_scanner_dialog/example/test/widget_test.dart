import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import '../lib/main.dart';

void main() {
  testWidgets('scan button opens the scanner dialog', (tester) async {
    await tester.pumpWidget(const MyApp());
    final button = find.text('Click me');
    final navigator = Navigator.of(tester.element(button));
    expect(navigator.canPop(), isFalse);

    // Opening the route requires Material localizations from the host app.
    // Check it before the native camera view is built.
    await tester.tap(button);
    expect(tester.takeException(), isNull);
    expect(navigator.canPop(), isTrue);
    navigator.pop();
    await tester.pumpAndSettle();
  });
}
