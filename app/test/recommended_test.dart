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

  test('the profiles are as setup and the machines have them', () {
    expect([
      for (final (:name, :label, :about, :values) in profiles)
        {'name': name, 'label': label, 'about': about, 'values': values},
    ], examples['profiles']);
  });

  for (final Map<String, dynamic> example in (examples['profileCases'] as List).cast()) {
    test('profile: ${example['name']}', () {
      final relay = (example['relay'] as Map).cast<String, String>();
      final profile = profiles.firstWhere((one) => one.name == example['profile']);
      final settings = settingsOf(profile, relay);
      expect(settings, example['settings']);
      expect(profileOf(settings, relay), profile);
    });
  }

  test('settings of somebody\'s own are no profile\'s', () {
    expect(profileOf({...recommended(const {}), 'files.enabled': 'true'}, const {}), isNull);
    // As System says nothing without terminals, and a machine may not have all of them.
    expect(profileOf({...recommended(const {}), 'shell.system': 'true'}, const {})?.name, 'recommended');
    expect(
      profileOf({'shell.enabled': 'true', 'shell.system': 'false', 'files.enabled': 'true'}, const {})?.name,
      'personal',
    );
    expect(profileOf(const {}, const {}), isNull);
  });
}
