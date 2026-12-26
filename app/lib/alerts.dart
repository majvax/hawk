import 'dart:math';

import 'metrics.dart';

// What's worth a warning on a machine, as in
// dashboard/src/analytics/alerts.ts: change them together. Only whoever watches
// a machine can check: its numbers are sealed for them, so the relay never sees
// one. So the rules are this device's own.
//
// A reading that hovers at the line doesn't flap: a rule fires once over it for
// long enough, and clears once back by a margin, for long enough.

enum AlertKind {
  cpu('CPU', 'CPU over', unit: '%', limit: 90, range: (1, 100), margin: 10),
  memory('Memory', 'Memory over', unit: '%', limit: 90, range: (1, 100), margin: 5, hold: 10),
  disk('Disk space', 'A drive\'s free space under', unit: '%', limit: 10, range: (1, 99), margin: 2),
  temperature('Temperature', 'Temperature over', unit: '°C', limit: 90, range: (20, 130), margin: 5, hold: 10),

  /// Its limit is how long.
  offline('Offline', 'Offline for', unit: 's', limit: 120, range: (10, 86400), margin: 0);

  const AlertKind(
    this.label,
    this.question, {
    required this.unit,
    required this.limit,
    required this.range,
    required this.margin,
    this.hold = 0,
  });

  final String label;

  /// Goes before the limit.
  final String question;
  final String unit;

  /// Unless it's changed.
  final int limit;
  final (int, int) range;

  /// How far back past the limit clears it.
  final int margin;

  /// Seconds over the limit before it fires, where that's not the user's to say.
  final int hold;

  /// Whether it goes by the machine's numbers. The relay says who's offline.
  bool get needsSamples => this != offline;
}

/// [seconds] is how long the CPU has to be busy.
typedef Rule = ({bool on, int limit, int seconds});

const cpuSeconds = 60;
const cpuSecondsRange = (1, 3600);

class Rules {
  const Rules(this._rules);

  /// Anything missing or out of range is the usual.
  factory Rules.parse(Object? json) => Rules({
    for (final kind in AlertKind.values)
      if (json is Map<String, Object?> ? json[kind.name] : null case final Map<String, Object?> rule)
        kind: (
          on: rule['on'] == true,
          limit: _within(rule['limit'], kind.range, kind.limit),
          seconds: _within(rule['seconds'], cpuSecondsRange, cpuSeconds),
        ),
  });

  static const none = Rules({});

  final Map<AlertKind, Rule> _rules;

  static int _within(Object? value, (int, int) range, int usual) =>
      value is int ? value.clamp(range.$1, range.$2) : usual;

  Rule operator [](AlertKind kind) => _rules[kind] ?? (on: false, limit: kind.limit, seconds: cpuSeconds);

  bool get any => _rules.values.any((rule) => rule.on);
  bool get needSamples => AlertKind.values.any((kind) => kind.needsSamples && this[kind].on);

  Map<String, Object?> toJson() => {
    for (final MapEntry(key: kind, value: rule) in _rules.entries)
      kind.name: {'on': rule.on, 'limit': rule.limit, 'seconds': rule.seconds},
  };
}

/// What the rules compare.
class Reading {
  const Reading({required this.cpu, required this.memory, this.disk, this.temperature});

  factory Reading.of(Sample sample) {
    ({String name, double free})? disk;
    for (final volume in sample.volumes) {
      if (volume.total <= 0) continue;
      final free = volume.free / volume.total * 100;
      if (disk == null || free < disk.free) disk = (name: volume.name, free: free);
    }
    final temperatures = [?sample.cpuTemperature, ?sample.gpuTemperature];
    return Reading(
      cpu: sample.cpu,
      memory: sample.memory,
      disk: disk,
      temperature: temperatures.isEmpty ? null : temperatures.reduce(max),
    );
  }

  final double cpu;
  final double memory;

  /// The fullest drive, and how much of it is free, in percent.
  final ({String name, double free})? disk;

  /// The hottest sensor there is.
  final double? temperature;
}

/// A rule that just fired or cleared, in words.
typedef Change = ({AlertKind kind, bool fired, String message});

/// Where a machine's rules stand.
class AlertState {
  static const clearAfter = Duration(seconds: 10);

  final _active = <AlertKind>{};

  /// Since when a rule's condition, or the way out of it, has held.
  final _since = <AlertKind, DateTime>{};

  /// Those firing now.
  List<AlertKind> get active => [
    for (final kind in AlertKind.values)
      if (_active.contains(kind)) kind,
  ];

  /// Goes on to [now]. [reading] is null with nothing recent: then nothing is
  /// known, and nothing claimed.
  List<Change> check(Rules rules, {required bool online, required Reading? reading, required DateTime now}) => [
    for (final kind in AlertKind.values)
      if (_step(kind, rules[kind], _compare(kind, rules[kind], online, reading), now))
        (
          kind: kind,
          fired: _active.contains(kind),
          message: _active.contains(kind) ? _fired(kind, rules[kind], reading) : _cleared(kind, rules[kind]),
        ),
  ];

  /// Whether that changed the rule.
  bool _step(AlertKind kind, Rule rule, ({bool over, bool back})? now, DateTime at) {
    if (!rule.on || now == null) {
      _active.remove(kind);
      _since.remove(kind);
      return false;
    }
    final active = _active.contains(kind);
    if (!(active ? now.back : now.over)) {
      _since.remove(kind);
      return false;
    }
    final hold = switch (kind) {
      _ when active => clearAfter,
      AlertKind.cpu => Duration(seconds: rule.seconds),
      AlertKind.offline => Duration(seconds: rule.limit),
      _ => Duration(seconds: kind.hold),
    };
    if (at.difference(_since[kind] ??= at) < hold) return false;
    _since.remove(kind);
    active ? _active.remove(kind) : _active.add(kind);
    return true;
  }

  static ({bool over, bool back})? _compare(AlertKind kind, Rule rule, bool online, Reading? reading) {
    if (kind == AlertKind.offline) return (over: !online, back: online);
    final value = switch (kind) {
      AlertKind.cpu => reading?.cpu,
      AlertKind.memory => reading?.memory,
      AlertKind.disk => reading?.disk?.free,
      _ => reading?.temperature,
    };
    if (value == null) return null;
    if (kind == AlertKind.disk) {
      // Held to what a reading can be, or it would never clear.
      return (over: value < rule.limit, back: value >= min(100, rule.limit + kind.margin));
    }
    return (over: value > rule.limit, back: value <= max(0, rule.limit - kind.margin));
  }

  static String _fired(AlertKind kind, Rule rule, Reading? reading) => switch (kind) {
    AlertKind.cpu => 'CPU over ${rule.limit}% for ${_time(rule.seconds)} (now ${reading!.cpu.round()}%)',
    AlertKind.memory => 'Memory over ${rule.limit}% (now ${reading!.memory.round()}%)',
    AlertKind.disk => '${reading!.disk!.name} has ${reading.disk!.free.round()}% free (under ${rule.limit}%)',
    AlertKind.temperature => '${reading!.temperature!.round()} °C, over ${rule.limit} °C',
    AlertKind.offline => 'Offline for ${_time(rule.limit)}',
  };

  static String _cleared(AlertKind kind, Rule rule) => switch (kind) {
    AlertKind.cpu || AlertKind.memory => '${kind.label} back under ${rule.limit}%',
    AlertKind.disk => 'Every drive has ${rule.limit}% free again',
    AlertKind.temperature => 'Temperature back under ${rule.limit} °C',
    AlertKind.offline => 'Back online',
  };

  static String _time(int seconds) => seconds < 60 ? '$seconds s' : '${(seconds / 60).round()} min';
}
