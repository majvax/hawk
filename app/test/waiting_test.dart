import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/machine_config.dart';
import 'package:hawk/src/rust/api.dart';
import 'package:hawk/waiting.dart';

import 'fake_client.dart';

// As dashboard/src/waiting.test.ts has it.

WaitingChange change(
  int number, {
  int? until = 1000,
  List<String> people = const ['ana@example.com'],
  String settings = '',
}) => WaitingChange(number: number, until: until, by: 'kim@example.com', people: people, settings: settings);

void main() {
  test('a change that many machines wait with is one', () {
    final all = waitsOn([
      machine('a', waiting: [change(3), change(4)]),
      machine('b', waiting: [change(3, until: 2000)]),
      machine('c'),
      machine('d', waiting: [change(4, until: null)]),
    ]);
    expect(
      [
        for (final (:change, :machines) in all)
          (change.number, change.until, machines.map((machine) => machine.name).join()),
      ],
      [(4, null, 'ad'), (3, 2000, 'ab')],
    );
  });

  test('it says what\'s new, and from when it counts', () {
    expect(waitsText(change(1)), 'ana@example.com may do more');
    expect(
      waitsText(change(1, people: ['ana@example.com', 'sam@example.com', 'tom@example.com'])),
      'ana@example.com and 2 others may do more',
    );
    expect(
      waitsText(change(1, settings: '+files.enabled=true,+shell.enabled=true')),
      'ana@example.com may do more; Files on, Terminals on',
    );
    expect(waitsText(change(1, people: const [], settings: '+shell.enabled=true')), 'Terminals on');
    expect(countsText(change(1, until: null)), 'once accepted at the machine');
    expect(countsText(change(1)), startsWith('from 1970-01-01'));
  });

  test('what a machine waits with is its fleet\'s to turn on', () {
    Setting setting(String key, Object value) =>
        Setting(key: key, type: SettingType.choice, value: value, standard: value);
    final terminals = setting('shell.enabled', false);
    expect(terminals.byFleet([setting('remote.loosen', 'wait')]), isTrue);
    expect(terminals.byFleet([setting('remote.loosen', 'machine')]), isFalse);
    expect(setting('remote.loosen', 'wait').byFleet([setting('remote.loosen', 'wait')]), isFalse);
  });
}
