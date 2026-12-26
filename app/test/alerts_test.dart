import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/alerts.dart';
import 'package:hawk/metrics.dart';

// The same cases as dashboard/src/analytics/alerts.test.ts.

Rules only(AlertKind kind, int limit, [int seconds = cpuSeconds]) =>
    Rules({kind: (on: true, limit: limit, seconds: seconds)});

Reading reading({
  double cpu = 10,
  double memory = 40,
  double free = 50,
  String drive = 'C:',
  double? temperature = 50,
}) => Reading(cpu: cpu, memory: memory, disk: (name: drive, free: free), temperature: temperature);

/// Checks once a second until [seconds]: when each rule fired (true) or cleared,
/// and what was said.
List<(int, bool, String)> run(
  Rules rules,
  int seconds,
  Reading? Function(int second) at, {
  bool Function(int second)? online,
  AlertState? state,
  int from = 0,
}) {
  final all = state ?? AlertState();
  return [
    for (var second = from; second <= seconds; second++)
      for (final change in all.check(
        rules,
        online: online?.call(second) ?? true,
        reading: at(second),
        now: DateTime.utc(2026).add(Duration(seconds: second)),
      ))
        (second, change.fired, change.message),
  ];
}

void main() {
  group('CPU', () {
    final rules = only(AlertKind.cpu, 90, 30);

    test('fires once, over the line for the whole time', () {
      expect(run(rules, 60, (_) => reading(cpu: 95)), [(30, true, 'CPU over 90% for 30 s (now 95%)')]);
    });

    test('a dip starts the wait over', () {
      expect(run(rules, 80, (second) => reading(cpu: second == 20 ? 50 : 95)).map((change) => change.$1), [51]);
    });

    test('hovering at the line doesn\'t flap', () {
      final state = AlertState();
      final changes = run(
        rules,
        300,
        (second) => reading(cpu: second < 40 ? 95 : (second.isEven ? 81 : 99)),
        state: state,
      );
      expect(changes, hasLength(1));
      expect(state.active, [AlertKind.cpu]);
    });

    test('clears only back by the margin, for long enough', () {
      expect(run(rules, 120, (second) => reading(cpu: second < 40 ? 95 : (second < 60 ? 85 : 70))).last, (
        70,
        false,
        'CPU back under 90%',
      ));
    });
  });

  test('memory holds ten seconds before firing', () {
    expect(run(only(AlertKind.memory, 80), 30, (_) => reading(memory: 85)), [(10, true, 'Memory over 80% (now 85%)')]);
  });

  test('a full drive fires at once, by name, and clears two points above', () {
    final free = run(
      only(AlertKind.disk, 10),
      40,
      (second) => reading(drive: 'D:', free: second < 5 ? 8 : (second < 20 ? 11 : 12.5)),
    );
    expect(free, [(0, true, 'D: has 8% free (under 10%)'), (30, false, 'Every drive has 10% free again')]);
  });

  test('no temperature is no alert', () {
    final rules = only(AlertKind.temperature, 80);
    expect(run(rules, 60, (_) => reading(temperature: null)), isEmpty);
    expect(run(rules, 60, (_) => reading(temperature: 91)), [(10, true, '91 °C, over 80 °C')]);
  });

  test('offline: not for a short drop, once for a long one, and back', () {
    final rules = only(AlertKind.offline, 60);
    expect(run(rules, 120, (_) => null, online: (second) => second <= 10 || second >= 40), isEmpty);
    expect(run(rules, 200, (_) => null, online: (second) => second < 10 || second >= 100), [
      (70, true, 'Offline for 1 min'),
      (110, false, 'Back online'),
    ]);
  });

  test('extreme limits still clear', () {
    List<(int, bool)> of(AlertKind kind, int limit, Reading before, Reading after) => [
      for (final (at, fired, _) in run(only(kind, limit, 5), 60, (second) => second < 20 ? before : after)) (at, fired),
    ];
    expect(of(AlertKind.cpu, 1, reading(cpu: 50), reading(cpu: 0)), [(5, true), (30, false)]);
    expect(of(AlertKind.memory, 1, reading(), reading(memory: 0)), [(10, true), (30, false)]);
    expect(of(AlertKind.disk, 99, reading(free: 98), reading(free: 100)), [(0, true), (30, false)]);
  });

  test('without readings a rule settles quietly, and one that\'s off never fires', () {
    final state = AlertState();
    run(only(AlertKind.cpu, 50, 1), 5, (_) => reading(cpu: 90), state: state);
    expect(state.active, [AlertKind.cpu]);
    expect(run(only(AlertKind.cpu, 50, 1), 7, (_) => null, state: state, from: 6), isEmpty);
    expect(state.active, isEmpty);
    expect(run(Rules.none, 600, (_) => reading(cpu: 100, memory: 100, free: 0), online: (_) => false), isEmpty);
  });

  test('the fullest drive and the hottest sensor', () {
    final value = Reading.of(
      Sample.parse(
        jsonEncode({
          'cpu': 33,
          'mem_used': 75,
          'mem_total': 100,
          'volumes': [
            {'name': 'C:', 'total': 1000, 'free': 300},
            {'name': 'D:', 'total': 1000, 'free': 50},
            {'name': 'E:', 'total': 0, 'free': 0},
          ],
          'cpu_temp': 55,
          'gpus': [
            {'temp': 71},
          ],
        }),
      )!,
    );
    expect((value.cpu, value.memory, value.disk, value.temperature), (33, 75, (name: 'D:', free: 5.0), 71));
    final bare = Reading.of(Sample.parse('{}')!);
    expect((bare.disk, bare.temperature), (null, null));
    expect(Sample.parse('nonsense'), isNull);
  });

  test('kept rules: what\'s missing or out of range is the usual', () {
    expect(Rules.parse(null).any, isFalse);
    final rules = Rules.parse({
      'cpu': {'on': true, 'limit': 250, 'seconds': 'soon'},
      'memory': {'on': 'yes', 'limit': 85},
      'disk': {'on': true, 'limit': -3},
      'offline': {'on': true, 'limit': 5},
    });
    expect(rules[AlertKind.cpu], (on: true, limit: 100, seconds: 60));
    expect(rules[AlertKind.memory], (on: false, limit: 85, seconds: 60));
    expect(rules[AlertKind.disk].limit, 1);
    expect(rules[AlertKind.temperature], (on: false, limit: 90, seconds: 60));
    expect(rules[AlertKind.offline].limit, 10);
    expect(Rules.parse(jsonDecode(jsonEncode(rules))).toJson(), rules.toJson());
    expect((only(AlertKind.offline, 60).any, only(AlertKind.offline, 60).needSamples), (true, false));
    expect(only(AlertKind.disk, 5).needSamples, isTrue);
  });
}
