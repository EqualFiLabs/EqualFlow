import 'dart:convert';

import 'transfer.dart';

class PendingTransfer {
  final Operation operation;
  final bool acknowledged;

  /// Present only in secure storage for an in-flight owner rotation.
  final String? replacementPhrase;

  const PendingTransfer(this.operation,
      {this.acknowledged = false, this.replacementPhrase});

  bool get isRotation => replacementPhrase != null;

  PendingTransfer acknowledge() => PendingTransfer(operation,
      acknowledged: true, replacementPhrase: replacementPhrase);

  factory PendingTransfer.decode(String saved) {
    final record = jsonDecode(saved) as Map<String, dynamic>;
    // Older builds stored only the raw operation and could have lost the
    // submission response. Treat those records as unacknowledged.
    final fields = record['operation'] as Map? ?? record;
    return PendingTransfer(
      Operation(Map<String, String>.from(fields)),
      acknowledged: record['acknowledged'] == true,
      replacementPhrase: record['replacementPhrase'] as String?,
    );
  }

  String encode() => jsonEncode({
        'operation': operation.fields,
        'acknowledged': acknowledged,
        if (replacementPhrase != null) 'replacementPhrase': replacementPhrase,
      });
}
