import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/recommended.dart';

void main() {
  final examples = jsonDecode(File('../client/tests/recommended.json').readAsStringSync()) as Map<String, dynamic>;

  test('the table is as setup and the machines have it', () {
    expect([
      for (final (:key, :label, :values, :hawk) in recommendations)
        {
          'key': key,
          'label': label,
          'hawk': hawk,
          'values': [
            for (final (value, name, opens) in values) [value, name, opens],
          ],
        },
    ], examples['choices']);
  });

  test('a relay can only pick what is stricter', () {
    expect(
      {for (final one in canBeStricter) one.key: one.values.map((value) => value.$1).join(' ')},
      {'displays.shareable': 'primary', 'clipboard.mode': 'off', 'remote.access': 'wait accept'},
    );
    expect(readRecommended({'remote.access': 'wait', 'shell.enabled': 'true', 'clipboard.mode': 3}), {
      'remote.access': 'wait',
    });
    expect(readRecommended(null), isEmpty);
  });

  for (final Map<String, dynamic> example in (examples['cases'] as List).cast()) {
    test('recommended: ${example['name']}', () {
      final relay = (example['relay'] as Map).cast<String, String>();
      expect(stricter(relay), example['counts']);
      final now = {...recommended(const {}), ...(example['now'] as Map).cast<String, String>()};
      expect([
        for (final one in looserThan(now, relay)) [one.key, one.recommended, one.byRelay],
      ], example['looser']);
    });
  }
}
