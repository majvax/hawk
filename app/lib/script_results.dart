import 'dart:math';

/// What many machines said, made short enough to read: the ones that failed
/// first, and machines that said the same thing as one entry.
/// dashboard/src/scripts/results.ts does the same: change them together.

/// How it's going on one machine.
enum Phase {
  /// It hasn't said yet that it has it.
  sending,

  /// It never will run it.
  refused,

  /// It's off or not ready, and the script waits for it on the relay.
  left,

  /// It has had it from there, and hasn't said more.
  taken,
  waiting,
  running,

  /// By itself, well or not: the exit code says.
  done,
  timedOut,
  stopped,

  /// It couldn't be started.
  failed,

  /// The machine went down meanwhile.
  interrupted;

  /// As the machine calls it; null for something else.
  static Phase? of(Object? state) => switch (state) {
    'waiting' => waiting,
    'running' => running,
    'done' => done,
    'timed_out' => timedOut,
    'stopped' => stopped,
    'failed' => failed,
    'interrupted' => interrupted,
    _ => null,
  };

  bool get isGoing => this == sending || this == taken || this == waiting || this == running;
}

/// How one machine did.
class ScriptResult {
  ScriptResult({required this.machineId, required this.machine, required this.hostname});

  final String machineId, machine, hostname;
  Phase phase = Phase.sending;

  /// Not reachable just now: the script goes on there regardless.
  bool away = false;
  int? code;
  String? message;
  DateTime? started, ended;

  /// How long it waits on the relay.
  DateTime? until;
  String output = '';

  /// The start of its output is gone.
  bool cut = false;

  /// False when there's output that wasn't asked for.
  bool loaded = true;

  Bucket get bucket => switch (phase) {
    Phase.sending || Phase.taken || Phase.waiting || Phase.running => Bucket.running,
    Phase.left => Bucket.waiting,
    Phase.done when code == 0 => Bucket.done,
    _ => Bucket.failed,
  };

  /// How it's going, in a few words.
  String get outcome => switch (phase) {
    Phase.sending => away ? 'Out of reach, sent once it\'s back' : 'Sending',
    Phase.left => 'Not picked up yet, waits until ${until?.toLocal().toString().substring(0, 16)}',
    Phase.taken => 'The machine has it',
    Phase.waiting => 'Waiting for another script',
    Phase.running => away ? 'Running, out of reach' : 'Running',
    Phase.done => code == 0 ? 'Done' : 'Exit code ${code ?? 'unknown'}',
    Phase.timedOut => 'Out of time',
    Phase.stopped => 'Stopped',
    Phase.failed => 'Didn\'t start',
    Phase.interrupted => 'Cut off by a restart',
    Phase.refused => 'Not sent',
  };

  /// How long it took, once it's over.
  String? get took {
    final (started, ended) = (this.started, this.ended);
    if (started == null || ended == null) return null;
    final seconds = max(0, ended.difference(started).inMilliseconds) / 1000;
    if (seconds < 10) return '${seconds.toStringAsFixed(1)} s';
    return seconds < 90 ? '${seconds.round()} s' : '${(seconds / 60).round()} min';
  }
}

/// A script, and how it did on each machine it went to.
class SentScript {
  SentScript({
    required this.id,
    required this.name,
    required this.language,
    required this.minutes,
    required this.account,
    required this.at,
    required this.mine,
    this.script,
    this.schedule,
    this.wait,
    this.rest = const [],
  });

  final String id, name, language;
  final int minutes;

  /// As SYSTEM, or root on Linux, rather than whoever is signed in.
  /// As whom it ran.
  final String account;
  final DateTime at;
  final bool mine;

  /// Null for one that was only found on the machines.
  final String? script;

  /// Whose turn it was, if nobody sent it just then.
  final String? schedule;

  /// How long it waits for a machine that's off; null for not at all.
  final Duration? wait;

  /// The ids of machines it was meant for too, once it's been seen on the
  /// first.
  List<String> rest;
  final results = <ScriptResult>[];
}

enum Bucket { failed, running, waiting, done }

// Colours and cursor moves, which only mean something to a terminal.
final _escapes = RegExp('\x1b(?:\\[[0-?]*[ -/]*[@-~]|\\][^\x07\x1b]*(?:\x07|\x1b\\\\)|[@-_])');
final _controls = RegExp('[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]');

/// As it would look on paper: a line that was drawn over and over (a
/// progress bar) as it was in the end.
String plain(String output) => output
    .replaceAll(_escapes, '')
    .replaceAll(RegExp(r'\r+\n'), '\n')
    .replaceAll(RegExp(r'[^\n]*\r(?=[^\n])'), '')
    .replaceAll('\r', '')
    .replaceAll(_controls, '');

/// What's left once the machine's own name, and every number, time, address
/// and id, is taken for the same.
String gist(ScriptResult result) {
  var text = plain(result.output);
  for (final name in [result.hostname, result.machine]) {
    if (name.length < 2) continue;
    text = text.replaceAll(RegExp('(?<![\\w-])${RegExp.escape(name)}(?![\\w-])', caseSensitive: false), '@');
  }
  return text
      .replaceAll(RegExp(r'\b(?=[0-9a-f-]*\d)[0-9a-f]{6,}(?:-[0-9a-f]{4,})*\b', caseSensitive: false), '#')
      .replaceAll(RegExp(r'\d+(?:[.,:]\d+)*'), '#')
      .replaceAll(RegExp(r'[ \t]+'), ' ')
      .trim();
}

typedef ResultGroup = ({Bucket bucket, String title, List<ScriptResult> results});

List<ResultGroup> grouped(Iterable<ScriptResult> results) {
  final groups = <String, ResultGroup>{};
  for (final result in results) {
    final (bucket, title) = (result.bucket, result.outcome);
    // One that's still going says something else every moment.
    final said = bucket == Bucket.running || bucket == Bucket.waiting
        ? ''
        : '${result.message ?? ''}\n${result.loaded ? gist(result) : '?'}';
    final entry = groups.putIfAbsent(
      '${bucket.name}\n$title\n$said',
      () => (bucket: bucket, title: title, results: []),
    );
    entry.results.add(result);
  }
  for (final entry in groups.values) {
    entry.results.sort((a, b) => a.machine.toLowerCase().compareTo(b.machine.toLowerCase()));
  }
  return groups.values.toList()..sort((a, b) {
    final order = a.bucket.index - b.bucket.index;
    if (order != 0) return order;
    final size = b.results.length - a.results.length;
    return size != 0 ? size : a.results.first.machine.compareTo(b.results.first.machine);
  });
}

int countOf(Iterable<ScriptResult> results, Bucket bucket) => results.where((result) => result.bucket == bucket).length;

String summary(Iterable<ScriptResult> results) {
  final parts = [
    for (final bucket in Bucket.values)
      if (countOf(results, bucket) case final count when count > 0) '$count ${bucket.name}',
  ];
  return parts.isEmpty ? 'Not sent to any machine' : parts.join(', ');
}

/// The end of it, where an error usually is, and how many lines are before.
(List<String>, int) lastLines(String output, int count) {
  final text = plain(output).trimRight();
  if (text.isEmpty) return (const [], 0);
  final lines = text.split('\n');
  final before = max(0, lines.length - count);
  return (lines.sublist(before), before);
}

/// The lines that have [text] in them.
List<String> matching(String output, String text) {
  final wanted = text.trim().toLowerCase();
  if (wanted.isEmpty) return const [];
  return [
    for (final line in plain(output).split('\n'))
      if (line.toLowerCase().contains(wanted)) line,
  ];
}

/// Those with [text] in their name, how they went, or their output.
List<ScriptResult> search(List<ScriptResult> results, String text) {
  final wanted = text.trim().toLowerCase();
  if (wanted.isEmpty) return results;
  return [
    for (final result in results)
      if ([
        result.machine,
        result.hostname,
        result.outcome,
        result.message ?? '',
        plain(result.output),
      ].any((said) => said.toLowerCase().contains(wanted)))
        result,
  ];
}

/// All of it as one file.
String report(SentScript sent) {
  final parts = ['${sent.name}, ${sent.at.toLocal().toString().split('.').first}\n${summary(sent.results)}\n'];
  for (final result in grouped(sent.results).expand((entry) => entry.results)) {
    final output = plain(result.output).trimRight();
    final said = [
      ?result.message,
      if (result.cut) '(the start of the output wasn\'t kept)',
      if (!result.loaded) '(the output is still on the machine)' else if (output.isEmpty) '(no output)' else output,
    ];
    parts.add('=== ${result.machine}: ${result.outcome} ===\n${said.join('\n')}\n');
  }
  return parts.join('\n');
}

final _comment = RegExp(r'^(#|::|rem\b|@echo off|set -)', caseSensitive: false);

/// What to call a script that wasn't given a name: its first line that isn't
/// a comment.
String nameOf(String script) {
  final lines = script.split('\n').map((line) => line.trim());
  final line = lines.where((line) => line.isNotEmpty && !_comment.hasMatch(line)).firstOrNull ?? 'Script';
  return String.fromCharCodes(line.runes.take(60));
}
