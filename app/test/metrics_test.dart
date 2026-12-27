import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/chart.dart';
import 'package:hawk/inventory.dart';
import 'package:hawk/machine_config.dart';
import 'package:hawk/metrics.dart';
import 'package:hawk/processes_pane.dart';

Map<String, Object?> _setting(String key, String type, Object value, [Map<String, Object?> more = const {}]) => {
  'key': key,
  'type': type,
  'value': value,
  'default': value,
  'locked': false,
  ...more,
};

Setting _parsed(String type, Object value, [Map<String, Object?> more = const {}]) =>
    Setting.parse(_setting('table.key', type, value, more))!;

void main() {
  test('sizes, rates and how long it was up', () {
    expect([0.0, 340.0, 1536.0, 17179869184.0, 214748364800.0].map(formatSize), [
      '0 B',
      '340 B',
      '1.5 KB',
      '16.0 GB',
      '200 GB',
    ]);
    expect(formatRate(2048), '2.0 KB/s');
    expect([59, 720, 15120, 273840].map(formatUptime), ['0m', '12m', '4h 12m', '3d 4h']);
  });

  test('a chart\'s top is round, and a gap in time is a gap', () {
    expect([0.0, 0.83, 3.2, 1430.0, 2400.0, 100.0].map(niceCeiling), [1, 1, 5, 2000, 2500, 100]);
    expect(runs([10, 11, 12, 20, 21], 1, 0), [(0, 3), (3, 5)]);
    expect(runs([10, 11, 12, 20, 21], 1, 12), [(2, 3), (3, 5)]);
    expect(runs([], 1, 0), isEmpty);
  });

  test('live goes on from what the machine had', () {
    final metrics = Metrics()
      ..handle(
        MetricsOp.historyData,
        jsonEncode({
          'range': '5m',
          'step': 1,
          't': [90, 399, 400],
          'cpu': [1, 2, 3],
        }),
      )
      ..handle(MetricsOp.sample, '{"t": 400000, "cpu": 9}')
      ..handle(MetricsOp.sample, '{"t": 401500, "cpu": 4.5}');
    final live = Series.live(metrics.history[HistoryRange.last5m], metrics.samples, 401);
    expect(live.times, [399, 400, 401]);
    expect(live.of(Measure.cpu), [2, 3, 4.5]);
    // What makes no sense changes nothing.
    metrics
      ..handle(MetricsOp.sample, 'not json')
      ..handle(MetricsOp.sample, '[]')
      ..handle(MetricsOp.historyData, '{"range": "1 century"}');
    expect(metrics.samples.length, 2);
    for (var at = 500; at < 900; at++) {
      metrics.handle(MetricsOp.sample, '{"t": ${at * 1000}}');
    }
    expect(metrics.samples.length, 300);
  });

  test('processes by what they\'re sorted by, and by name', () {
    Process process(int pid, String name, double cpu) => Process({'pid': pid, 'name': name, 'cpu': cpu, 'user': 'you'});
    final all = [process(8, 'b.exe', 1), process(4, 'A.exe', 5), process(12, 'c.exe', 5)];
    List<int> pids(List<Process> processes) => [for (final process in processes) process.pid];
    expect(pids(sortProcesses(all)), [4, 12, 8]);
    expect(pids(sortProcesses(all, by: SortBy.name, descending: false)), [4, 8, 12]);
    expect(pids(sortProcesses(all, filter: ' B.ex')), [8]);
    expect(pids(sortProcesses(all, filter: '12')), [12]);
  });

  // dashboard/src/analytics/inventory.test.ts in Dart.
  test('installed programs, in order and for a spreadsheet', () {
    final all = [
      Program({'name': 'zlib', 'version': '1.10', 'from': 'pacman', 'size': 10, 'needed': true}),
      Program({
        'name': 'Firefox',
        'version': '1.9',
        'about': 'Browse the web',
        'from': 'pacman',
        'size': 300,
        'installed': 1798329600,
      }),
      Program({'name': 'notes', 'version': '2.0', 'from': 'flatpak'}),
    ];
    List<String> names(List<Program> programs) => [for (final program in programs) program.name];
    expect(names(sortPrograms(all)), ['Firefox', 'notes', 'zlib']);
    expect(names(sortPrograms(all, needed: false, descending: true)), ['notes', 'Firefox']);
    expect(names(sortPrograms(all, filter: ' WEB ')), ['Firefox']);
    expect(names(sortPrograms(all, by: ProgramKey.version)), ['Firefox', 'zlib', 'notes']);
    // Of an unknown size: last either way.
    expect(names(sortPrograms(all, by: ProgramKey.size)), ['zlib', 'Firefox', 'notes']);
    expect(names(sortPrograms(all, by: ProgramKey.size, descending: true)), ['Firefox', 'zlib', 'notes']);

    final odd = Program({'name': '=cmd("x")', 'version': '-1', 'from': 'windows', 'needed': true});
    expect(programsCsv([all[1], odd]).split('\r\n'), [
      'Name,Version,About,From,Bytes,Installed,Needed by another',
      'Firefox,1.9,Browse the web,pacman,300,2026-12-27,no',
      '"\'=cmd(""x"")",\'-1,,windows,,,yes',
      '',
    ]);
    expect(csvName('Build server / 2'), 'Build-server-2-programs.csv');
  });

  // dashboard/src/machineConfig.test.ts in Dart.
  test('a config, without what can\'t be shown', () {
    final config = MachineConfig.parse(
      jsonEncode({
        'version': 'v',
        'settings': [
          {'key': 'a.b', 'type': 'colour', 'value': 1, 'default': 1},
          {
            'key': 'a.c',
            'type': 'boolean',
            'value': {'nested': true},
            'default': false,
          },
          {'key': 'a.d', 'type': 'boolean', 'value': true, 'default': false},
          _setting('e.f', 'text', 'x'),
        ],
      }),
    )!;
    expect(config.tables.map((table, settings) => MapEntry(table, settings.map((setting) => setting.name).toList())), {
      'a': ['d'],
      'e': ['f'],
    });
    expect((config.settings.first.locked, config.settings.first.live, config.writable), (true, false, false));
    expect(
      ['', 'null', '{"settings": []}', '{"version": "v", "settings": {}}'].map(MachineConfig.parse),
      everyElement(isNull),
    );
    // Only what differs, and never a locked one.
    expect(config.changes({'a.d': false, 'e.f': 'x'}), isEmpty);
    expect(config.changes({'a.d': false, 'e.f': 'y'}), {'e.f': 'y'});
  });

  test('what a setting can be', () {
    final size = _parsed('integer', 5, {'min': 1, 'max': 262144, 'unit': 'bytes'});
    expect([1, 262144].map(size.problemWith), everyElement(isNull));
    expect([0, 262145, null, '5'].map(size.problemWith), everyElement('A whole number from 1 to 262,144.'));
    final text = _parsed('text', '');
    expect([r'C:\Drop', 'a\tb', 'é' * 512].map(text.problemWith), everyElement(isNull));
    expect(['two\nlines', 'x' * 1025, 'é' * 513].map(text.problemWith), everyElement(isNotNull));
    final choice = _parsed('choice', 'pull', {
      'choices': ['off', 'pull'],
    });
    expect((choice.problemWith('off'), choice.problemWith('all')), (null, 'One of off, pull.'));
    expect([size.describe(262144), text.describe(''), text.describe(true)], ['262,144 bytes', '(empty)', 'on']);
  });
}
