import 'dart:convert';
import 'dart:math';

import 'inventory.dart';
import 'machine_alerts.dart';
import 'relay.dart';
import 'src/rust/api.dart';

// How a machine is doing, as in dashboard/src/analytics/metrics.ts: change them
// together. The machine measures itself once a second and keeps its own
// history; the messages are in agent/windows/service/metrics.hpp.

abstract final class MetricsOp {
  static const subscribe = 1;
  static const unsubscribe = 2;
  static const history = 3;
  static const processes = 4;
  static const alerts = 5;
  static const inventory = 7;
  static const info = 17;
  static const sample = 18;
  static const historyData = 19;
  static const processList = 20;
  static const error = 23;
  static const alertsNow = 24;
  static const inventoryData = 25;
}

double _number(Object? value) => value is num ? value.toDouble() : 0;
int _whole(Object? value) => value is num ? value.round() : 0;
String _text(Object? value) => value is String ? value : '';
List<Json> _list(Object? value) => value is List ? value.whereType<Json>().toList() : const [];
List<double> _numbers(Object? value) => value is List ? [for (final number in value) _number(number)] : const [];

/// What the machine is made of.
class MachineInfo {
  MachineInfo(Json json)
    : hostname = _text(json['hostname']),
      os = _text(json['os']),
      cpu = _text((json['cpu'] as Json?)?['name']),
      cores = _whole((json['cpu'] as Json?)?['cores']),
      threads = _whole((json['cpu'] as Json?)?['threads']),
      alerts = json['alerts'] == true,
      inventory = json['inventory'] == true,
      ranges = [for (final name in json['ranges'] as List? ?? const []) ?HistoryRange.values.asNameMap()['last$name']];

  final String hostname;
  final String os;
  final String cpu;
  final int cores;
  final int threads;
  final List<HistoryRange> ranges;

  /// It can watch its own numbers.
  final bool alerts;

  /// It can say what's in it.
  final bool inventory;
}

/// How far back the machine tells, and how often it's asked again meanwhile.
enum HistoryRange {
  last5m('5 min', 300, Duration(seconds: 5)),
  last1h('1 h', 3600, Duration(seconds: 10)),
  last24h('24 h', 86400, Duration(minutes: 1)),
  last7d('7 d', 7 * 86400, Duration(minutes: 5)),
  last30d('30 d', 30 * 86400, Duration(minutes: 10)),
  last90d('90 d', 90 * 86400, Duration(minutes: 15));

  const HistoryRange(this.label, this.seconds, this.refresh);

  final String label;
  final int seconds;
  final Duration refresh;

  /// What the machine calls it: "5m".
  String get id => name.substring('last'.length);
}

class Gpu {
  Gpu(Json json)
    : name = _text(json['name']),
      load = _number(json['util']),
      used = _number(json['dedicated_used']),
      total = _number(json['dedicated_total']),
      temperature = json['temp'] is num ? _number(json['temp']) : null;

  final String name;
  final double load;
  final double used;
  final double total;
  final double? temperature;
}

class Volume {
  Volume(Json json)
    : name = _text(json['name']),
      label = _text(json['label']),
      total = _number(json['total']),
      free = _number(json['free']);

  final String name;
  final String label;
  final double total;
  final double free;
}

/// One second.
class Sample {
  Sample(Json json)
    : at = _whole(json['t']) ~/ 1000,
      cpu = _number(json['cpu']),
      cores = _numbers(json['cores']),
      memoryUsed = _number(json['mem_used']),
      memoryTotal = _number(json['mem_total']),
      committed = _number(json['commit_used']),
      commitLimit = _number(json['commit_limit']),
      gpus = [for (final gpu in _list(json['gpus'])) Gpu(gpu)],
      received = _number(json['net_rx']),
      sent = _number(json['net_tx']),
      adapters = [for (final adapter in _list(json['adapters'])) _text(adapter['name'])],
      read = _number(json['disk_read']),
      written = _number(json['disk_write']),
      volumes = [for (final volume in _list(json['volumes'])) Volume(volume)],
      uptime = _whole(json['uptime']),
      processes = _whole(json['processes']),
      cpuTemperature = json['cpu_temp'] is num ? _number(json['cpu_temp']) : null;

  /// Null if it makes no sense.
  static Sample? parse(String data) {
    try {
      return Sample(jsonDecode(data) as Json);
    } on FormatException {
      return null;
    } on TypeError {
      return null;
    }
  }

  /// Unix seconds.
  final int at;
  final double cpu;
  final List<double> cores;
  final double memoryUsed;
  final double memoryTotal;
  final double committed;
  final double commitLimit;
  final List<Gpu> gpus;
  final double received;
  final double sent;
  final List<String> adapters;
  final double read;
  final double written;
  final List<Volume> volumes;
  final int uptime;
  final int processes;
  final double? cpuTemperature;

  double get memory => memoryTotal > 0 ? memoryUsed / memoryTotal * 100 : 0;
  double get gpu => gpus.fold(0, (most, gpu) => max(most, gpu.load));
  double? get gpuTemperature =>
      [for (final gpu in gpus) ?gpu.temperature]
          .fold(null, (most, temperature) => most == null ? temperature : max(most, temperature));
}

/// What a chart draws a line of.
enum Measure { cpu, memory, gpu, received, sent, read, written }

/// Columns, one value per point.
class Series {
  const Series({this.step = 1, this.times = const [], this.columns = const {}});

  factory Series.fromHistory(Json json) => Series(
    step: max(1, _whole(json['step'])),
    times: [for (final time in json['t'] as List? ?? const []) _whole(time)],
    columns: {
      Measure.cpu: _numbers(json['cpu']),
      Measure.memory: _numbers(json['mem']),
      Measure.gpu: _numbers(json['gpu']),
      Measure.received: _numbers(json['rx']),
      Measure.sent: _numbers(json['tx']),
      Measure.read: _numbers(json['read']),
      Measure.written: _numbers(json['write']),
    },
  );

  /// The last five minutes: what the machine had, then every sample since.
  factory Series.live(Series? before, List<Sample> samples, int now) {
    final last = before == null || before.times.isEmpty ? 0 : before.times.last;
    final newer = samples.where((sample) => sample.at > last && sample.at >= now - 300).toList();
    final from = before?.times.indexWhere((time) => time >= now - 300) ?? -1;
    double value(Sample sample, Measure measure) => switch (measure) {
      Measure.cpu => sample.cpu,
      Measure.memory => sample.memoryUsed,
      Measure.gpu => sample.gpu,
      Measure.received => sample.received,
      Measure.sent => sample.sent,
      Measure.read => sample.read,
      Measure.written => sample.written,
    };
    return Series(
      times: [if (from >= 0) ...before!.times.skip(from), for (final sample in newer) sample.at],
      columns: {
        for (final measure in Measure.values)
          measure: [
            if (from >= 0) ...before!.of(measure).skip(from),
            for (final sample in newer) value(sample, measure),
          ],
      },
    );
  }

  /// Seconds between points.
  final int step;

  /// Unix seconds.
  final List<int> times;
  final Map<Measure, List<double>> columns;

  List<double> of(Measure measure) => columns[measure] ?? const [];
}

class Process {
  Process(Json json)
    : pid = _whole(json['pid']),
      name = _text(json['name']),
      user = _text(json['user']),
      cpu = _number(json['cpu']),
      memory = _number(json['memory']),
      threads = _whole(json['threads']),
      started = _whole(json['started']);

  final int pid;
  final String name;
  final String user;
  final double cpu;
  final double memory;
  final int threads;
  final int started;
}

/// What the machine said so far, in one view.
class Metrics {
  static const _keptSamples = 300;

  MachineInfo? info;
  final samples = <Sample>[];
  final history = <HistoryRange, Series>{};
  List<Process>? processes;

  /// Its own rules and what came of them.
  MachineAlerts? alerts;
  Inventory? inventory;
  String? error;

  Sample? get latest => samples.lastOrNull;

  /// Takes an [AppEvent_Metrics]. What makes no sense is left out.
  void handle(int op, String data) {
    final Json json;
    try {
      json = jsonDecode(data) as Json;
      switch (op) {
        case MetricsOp.info:
          info = MachineInfo(json);
          error = null;
        case MetricsOp.sample:
          samples.add(Sample(json));
          if (samples.length > _keptSamples) samples.removeAt(0);
        case MetricsOp.historyData:
          final range = HistoryRange.values.asNameMap()['last${json['range']}'];
          if (range != null) history[range] = Series.fromHistory(json);
        case MetricsOp.processList:
          processes = [for (final process in _list(json['processes'])) Process(process)];
        case MetricsOp.alertsNow:
          alerts = MachineAlerts(json);
          error = null;
        case MetricsOp.inventoryData:
          inventory = Inventory(json);
          error = null;
        case MetricsOp.error:
          error = json['message'] is String ? _text(json['message']) : 'the machine refused the request';
      }
    } on FormatException {
      return;
    } on TypeError {
      return;
    }
  }
}

// --- Words -------------------------------------------------------------------

/// "15.9 GB".
String formatSize(double bytes, {int digits = 1}) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  var (value, unit) = (bytes, 0);
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return '${value.toStringAsFixed(unit == 0 || value >= 100 ? 0 : digits)} ${units[unit]}';
}

String formatRate(double bytesPerSecond) => '${formatSize(bytesPerSecond)}/s';

String formatPercent(double value) => '${value.round()}%';

String formatCelsius(double value) => '${value.round()} °C';

/// "3d 4h", "4h 12m", "12m".
String formatUptime(int seconds) {
  final time = Duration(seconds: seconds);
  if (time.inDays > 0) return '${time.inDays}d ${time.inHours % 24}h';
  if (time.inHours > 0) return '${time.inHours}h ${time.inMinutes % 60}m';
  return '${time.inMinutes}m';
}
