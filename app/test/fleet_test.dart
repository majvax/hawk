import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/fleet.dart';
import 'package:hawk/metrics.dart';

import 'fake_client.dart';

void main() {
  test('time is cut into slices, with gaps where the machine was off', () {
    List<double> cut(List<int> times, List<double> values, {int step = 10}) =>
        slices(times, values, start: 0, end: 100, step: step, count: 10);
    final times = [for (var at = 0; at <= 100; at += 5) at];
    // The mean of each; what's at the very end is in the last.
    expect(cut(times, [for (final at in times) at.toDouble()]).first, 2.5);
    expect(cut(times, [for (final at in times) at.toDouble()]).last, 95);
    // Points further apart than a slice are joined, unless it was off.
    expect(cut([5, 25], [1, 3]).sublist(0, 3), [1, 2, 3]);
    final off = cut([5, 95], [1, 3]);
    expect((off.first, off.last), (1, 3));
    expect(off.sublist(1, 9).every((value) => value.isNaN), isTrue);
    expect(cut([-5, 105], [1, 3]).every((value) => value.isNaN), isTrue);
  });

  test('an axis in bytes ends at a round number', () {
    expect(roundBytes(0), 1);
    expect(roundBytes(3.2 * 1024 * 1024), 5 * 1024 * 1024);
    expect(roundBytes(1000), 1024);
    expect(roundBytes(990), 1000);
  });

  test('a lane is by the machine\'s own clock when live', () {
    final metrics = Metrics()..handle(MetricsOp.sample, '{"t": 400000, "cpu": 40, "mem_used": 1, "mem_total": 4}');
    final lane = laneOf(metrics, HistoryRange.last5m, 999999);
    expect((lane.cpu.last, lane.memory.last, lane.network.last), (40, 25, 0));
    expect(laneOf(metrics, HistoryRange.last1h, 999999), noLane);
    expect(laneOf(null, HistoryRange.last5m, 0), noLane);
  });

  test('totals are of the machines that are online', () {
    Sample sample(int cpu, int free) => Sample.parse(
      '{"t": 1000, "cpu": $cpu, "mem_used": 1, "mem_total": 4, "net_rx": 5, "net_tx": 1, '
      '"volumes": [{"name": "C:", "total": 100, "free": $free}, {"name": "X:", "total": 0, "free": 0}]}',
    )!;
    final samples = {'a': sample(10, 80), 'b': sample(50, 5), 'off': sample(99, 0)};
    final machines = [machine('a'), machine('b'), machine('off', online: false), machine('silent')];
    final totals = Totals(machines, (machine) => samples[machine.id]);
    expect((totals.reporting, totals.cpu, totals.busiest!.machine.id), (2, 30, 'b'));
    expect((totals.memory, totals.storage, totals.received, totals.sent), (.25, .575, 10, 2));
    expect([for (final disk in totals.disks) (disk.machine.id, disk.part)], [('b', .95), ('a', .2)]);
    expect(Totals(const [], (_) => null).cpu, 0);
  });
}
