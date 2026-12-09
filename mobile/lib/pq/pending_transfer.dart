import 'dart:convert';

import 'transfer.dart';

class PendingTransfer {
  final Operation operation;
  final bool acknowledged;

  const PendingTransfer(this.operation, {this.acknowledged = false});

  factory PendingTransfer.decode(String saved) {
    final record = jsonDecode(saved) as Map<String, dynamic>;
    // Older builds stored only the raw operation and could have lost the
    // submission response. Treat those records as unacknowledged.
    final fields = record['operation'] as Map? ?? record;
    return PendingTransfer(
      Operation(Map<String, String>.from(fields)),
      acknowledged: record['acknowledged'] == true,
    );
  }

  String encode() => jsonEncode({
        'operation': operation.fields,
        'acknowledged': acknowledged,
      });
}
