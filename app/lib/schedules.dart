import 'dart:convert';

import 'accounts.dart';
import 'script_results.dart';

/// When a script runs by itself: those of the fields that [every] needs; the
/// others don't matter. As in dashboard/src/scripts/schedules.ts.
class When {
  const When({
    this.every = 'days',
    this.hours = 6,
    this.days = const [1, 2, 3, 4, 5, 6, 7],
    this.day = 1,
    this.hour = 3,
    this.minute = 0,
  });

  /// `hours`, `days` or `month`.
  final String every;

  /// How many apart, counted from midnight.
  final int hours;

  /// Of the week, Monday being 1.
  final List<int> days;

  /// Of the month, or its last if it's shorter.
  final int day;
  final int hour, minute;

  When copyWith({String? every, int? hours, List<int>? days, int? day, int? hour, int? minute}) => When(
    every: every ?? this.every,
    hours: hours ?? this.hours,
    days: days ?? this.days,
    day: day ?? this.day,
    hour: hour ?? this.hour,
    minute: minute ?? this.minute,
  );

  static When? parse(Object? raw) {
    if (raw is! Map<String, Object?>) return null;
    final every = raw['every'];
    if (every is! String || !const {'hours', 'days', 'month'}.contains(every)) return null;
    int number(String name, int otherwise) => switch (raw[name]) {
      final int value => value,
      _ => otherwise,
    };
    return When(
      every: every,
      hours: number('hours', 1),
      days: switch (raw['days']) {
        final List<Object?> days => days.whereType<int>().toList(),
        _ => const [],
      },
      day: number('day', 1),
      hour: number('hour', 0),
      minute: number('minute', 0),
    );
  }

  Map<String, Object> toJson() => {
    'every': every,
    'hours': hours,
    'days': days,
    'day': day,
    'hour': hour,
    'minute': minute,
  };

  bool get isNever => every == 'days' && days.isEmpty;

  String get time => '${_two(hour)}:${_two(minute)}';

  /// In words.
  String get described {
    if (every == 'hours') {
      return hours == 1 ? 'Every hour, at :${_two(minute)}' : 'Every $hours hours, from 00:${_two(minute)}';
    }
    if (every == 'month') return 'On day $day of the month${day > 28 ? ', or its last,' : ''} at $time';
    final on = [
      for (final (day, name) in week)
        if (days.contains(day)) (day, name),
    ];
    return switch (on.map((day) => day.$1).join()) {
      '1234567' => 'Every day at $time',
      '12345' => 'Monday to Friday at $time',
      _ => '${on.map((day) => day.$2).join(', ')} at $time',
    };
  }

  static String _two(int value) => '$value'.padLeft(2, '0');
}

const hoursApart = [1, 2, 3, 4, 6, 8, 12];
const week = [(1, 'Mon'), (2, 'Tue'), (3, 'Wed'), (4, 'Thu'), (5, 'Fri'), (6, 'Sat'), (7, 'Sun')];

/// A script that runs by itself, as a machine has it.
class Schedule {
  const Schedule({
    required this.id,
    required this.name,
    required this.language,
    required this.minutes,
    required this.account,
    required this.when,
    required this.catchUp,
    required this.paused,
    this.next,
    this.latest,
    this.latestId,
  });

  final String id, name, language;
  final int minutes;
  final String account;
  final When when;

  /// One missed while the machine was off runs once it's back.
  final bool catchUp;
  final bool paused;
  final DateTime? next;

  /// How its last turn went, and that run's id.
  final ScriptResult? latest;
  final String? latestId;

  static Schedule? parse(Object? raw, {required String machineId, required String machine}) {
    if (raw is! Map<String, Object?>) return null;
    final when = When.parse(raw['when']);
    final (id, name, language, minutes, next) = (raw['id'], raw['name'], raw['language'], raw['minutes'], raw['next']);
    if (id is! String || when == null) return null;
    ScriptResult? latest;
    String? latestId;
    if (raw['latest'] case final Map<String, Object?> run) {
      if ((run['id'], Phase.of(run['state'])) case (final String id, final Phase phase)) {
        final (code, at) = (run['code'], run['started'] ?? run['sent']);
        latestId = id;
        latest = ScriptResult(machineId: machineId, machine: machine, hostname: machine)
          ..phase = phase
          ..code = code is int ? code : null
          ..started = at is int ? DateTime.fromMillisecondsSinceEpoch(at) : null;
      }
    }
    return Schedule(
      id: id,
      name: name is String ? name : 'Script',
      language: language is String ? language : '',
      minutes: minutes is int ? minutes : 10,
      account: accountOf(raw['account']),
      when: when,
      catchUp: raw['catch_up'] == true,
      paused: raw['paused'] == true,
      next: next is int ? DateTime.fromMillisecondsSinceEpoch(next) : null,
      latest: latest,
      latestId: latestId,
    );
  }

  /// Everything but when it's next and how it went: whether two machines have
  /// the same.
  String get terms => jsonEncode([name, language, minutes, account, when.described, catchUp, paused]);
}

/// What one machine has of a schedule, or was asked to have.
class Planned {
  Planned({required this.machineId, required this.machine});

  final String machineId;
  String machine;

  /// Null until it says.
  Schedule? schedule;
  bool busy = false;

  /// Why it didn't do what it was asked.
  String? message;
}

/// A schedule, and the machines that have it together.
class ScheduleGroup {
  const ScheduleGroup({required this.schedule, required this.machines});

  final Schedule schedule;
  final List<Planned> machines;

  /// Those that said they have it.
  Iterable<String> get having => [
    for (final one in machines)
      if (one.schedule != null) one.machineId,
  ];

  /// Its newest turn, which has the same id on every machine.
  String? get latestId {
    final ran = machines.map((one) => one.schedule).nonNulls.where((schedule) => schedule.latest?.started != null);
    return ran.isEmpty ? null : ran.reduce((a, b) => b.latest!.started!.isAfter(a.latest!.started!) ? b : a).latestId;
  }
}
