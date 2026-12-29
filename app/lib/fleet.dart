import 'dart:async';
import 'dart:math';

import 'package:flutter/foundation.dart';

import 'metrics.dart';
import 'src/rust/api.dart';

/// Every machine's numbers at once, for the overview, as in
/// dashboard/src/analytics/fleet.ts. The machines send them end to end
/// encrypted, capture nothing for it, and only while a page asks.
class Numbers extends ChangeNotifier {
  Numbers(this._client);

  final Client _client;
  final _metrics = <String, Metrics>{};
  final _refused = <String, String>{};

  /// The machines that answer.
  final _ready = <String>{};
  HistoryRange? _range;
  Timer? _refresh, _telling;

  /// Whether the relay can pass them on.
  bool able = true;

  Metrics? operator [](String machine) => _metrics[machine];

  /// Why there are no numbers from a machine that should have some.
  String? refusal(String machine) => _refused[machine];

  /// The range on the page, or null while no page shows them.
  void watch(HistoryRange? range) {
    if (range == _range) return;
    final before = _range;
    _range = range;
    _refresh?.cancel();
    _refresh = null;
    if (range == null) {
      _ready.clear();
      _client.watchNumbers(wanted: false);
      return;
    }
    if (before == null) _client.watchNumbers(wanted: true);
    _ready.forEach(_askHistory);
    _refresh = Timer.periodic(_every(range), (_) => _ready.forEach(_askHistory));
  }

  /// Live, the samples add to it by themselves.
  static Duration _every(HistoryRange range) => switch (range) {
    HistoryRange.last5m => const Duration(minutes: 1),
    HistoryRange.last1h => const Duration(seconds: 30),
    HistoryRange.last24h => const Duration(minutes: 2),
    _ => const Duration(minutes: 15),
  };

  void _askHistory(String machine) => _client.askNumbers(machine: machine, op: MetricsOp.history, range: _range!.id);

  void onEvent(AppEvent event) {
    switch (event) {
      case AppEvent_Connected():
        // The connection may be a new one, which was told nothing yet.
        if (_range != null) _client.watchNumbers(wanted: true);
      case AppEvent_Reconnecting():
        _ready.clear();
      case AppEvent_Machines(:final machines):
        final there = {for (final machine in machines) machine.id};
        _metrics.removeWhere((id, _) => !there.contains(id));
        _refused.removeWhere((id, _) => !there.contains(id));
        _ready.removeWhere((id) => !there.contains(id));
      case AppEvent_NumbersReady(:final machine) when _range != null:
        able = true;
        _refused.remove(machine);
        _ready.add(machine);
        _client.askNumbers(machine: machine, op: MetricsOp.subscribe);
        _askHistory(machine);
        _tell();
      case AppEvent_Numbers(:final machine, :final op, :final data):
        // What was there stays until there's something newer.
        (_metrics[machine] ??= Metrics()).handle(op, data);
        _tell();
      case AppEvent_NoNumbers(:final machine, :final reason):
        _ready.remove(machine);
        _metrics.remove(machine);
        if (reason == null) {
          able = false;
        } else {
          _refused[machine] = reason;
        }
        _tell();
      default:
        break;
    }
  }

  /// A few times a second at most: many machines each say something every
  /// second.
  void _tell() => _telling ??= Timer(const Duration(milliseconds: 300), () {
    _telling = null;
    notifyListeners();
  });

  @override
  void dispose() {
    watch(null);
    _telling?.cancel();
    super.dispose();
  }
}

/// How many slices of time a lane shows.
const slicesShown = 120;

/// What a lane has a chart of, one value per slice; NaN where there's none.
typedef Lane = ({List<double> cpu, List<double> memory, List<double> network});

const Lane noLane = (cpu: [], memory: [], network: []);

/// The mean of the values in each of [count] equal slices from [start] to
/// [end], NaN where the machine has none: it was off then. [step] is the
/// seconds between points.
List<double> slices(
  List<int> times,
  List<double> values, {
  required int start,
  required int end,
  required int step,
  int count = slicesShown,
}) {
  final sums = List.filled(count, 0.0);
  final seen = List.filled(count, 0);
  final width = (end - start) / count;
  for (var i = 0; i < min(times.length, values.length); i++) {
    if (times[i] < start || times[i] > end) continue;
    final slot = min(count - 1, ((times[i] - start) / width).floor());
    sums[slot] += values[i];
    seen[slot]++;
  }
  final out = [for (var i = 0; i < count; i++) seen[i] > 0 ? sums[i] / seen[i] : double.nan];
  // Points further apart than a slice leave empty ones between them, which
  // isn't the machine being off: that takes more than a few steps.
  final reach = max(1, (step * 3 / width).ceil());
  var last = -1;
  for (var i = 0; i < count; i++) {
    if (seen[i] == 0) continue;
    if (last >= 0 && i - last <= reach) {
      for (var j = last + 1; j < i; j++) {
        out[j] = out[last] + (out[i] - out[last]) * (j - last) / (i - last);
      }
    }
    last = i;
  }
  return out;
}

/// The last [range] of a machine, up to [now] in Unix seconds.
Lane laneOf(Metrics? metrics, HistoryRange range, int now) {
  if (metrics == null) return noLane;
  final latest = metrics.latest;
  final live = range == HistoryRange.last5m;
  // The machine's clock, not this one's, says when its last samples were.
  final end = live ? latest?.at ?? now : now;
  final series = live ? Series.live(metrics.history[range], metrics.samples, end) : metrics.history[range];
  if (series == null || series.times.isEmpty) return noLane;
  List<double> cut(List<double> values) =>
      slices(series.times, values, start: end - range.seconds, end: end, step: series.step);
  final (received, sent) = (series.of(Measure.received), series.of(Measure.sent));
  final total = latest?.memoryTotal ?? 0;
  return (
    cpu: cut(series.of(Measure.cpu)),
    memory: total > 0 ? cut([for (final used in series.of(Measure.memory)) used / total * 100]) : const [],
    network: cut([for (final (i, rate) in received.indexed) rate + (i < sent.length ? sent[i] : 0)]),
  );
}

/// 3.2 MB/s -> 5 MB/s: a round top for an axis in bytes.
double roundBytes(double value) {
  var unit = 1.0;
  while (value / unit >= 1000) {
    unit *= 1024;
  }
  for (final step in const [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000]) {
    if (value <= step * unit) return step * unit;
  }
  return 1024 * unit;
}

typedef Disk = ({Machine machine, Volume volume, double used, double part});

/// All the machines together. Only those online count: after that, a
/// machine's last numbers are what it was doing before it left.
class Totals {
  Totals(List<Machine> machines, Sample? Function(Machine) now) {
    for (final machine in machines) {
      final sample = machine.online ? now(machine) : null;
      if (sample == null) continue;
      reporting++;
      _load += sample.cpu;
      if (busiest == null || sample.cpu > busiest!.cpu) busiest = (machine: machine, cpu: sample.cpu);
      memoryUsed += sample.memoryUsed;
      memoryTotal += sample.memoryTotal;
      received += sample.received;
      sent += sample.sent;
      for (final volume in sample.volumes) {
        if (volume.total <= 0) continue;
        final used = volume.total - volume.free;
        storageUsed += used;
        storageTotal += volume.total;
        disks.add((machine: machine, volume: volume, used: used, part: used / volume.total));
      }
    }
    disks.sort((a, b) => b.part.compareTo(a.part));
  }

  double _load = 0;

  /// How many machines these are from.
  int reporting = 0;
  ({Machine machine, double cpu})? busiest;
  double memoryUsed = 0, memoryTotal = 0, storageUsed = 0, storageTotal = 0, received = 0, sent = 0;

  /// Every disk of every machine, the fullest first.
  final disks = <Disk>[];

  double get cpu => reporting > 0 ? _load / reporting : 0;
  double get memory => memoryTotal > 0 ? memoryUsed / memoryTotal : 0;
  double get storage => storageTotal > 0 ? storageUsed / storageTotal : 0;
}
