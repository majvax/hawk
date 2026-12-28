import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';

import 'script_results.dart';
import 'src/rust/api.dart';

/// The numbers of agent/src/scripts.rs, which has the table of messages.
abstract final class ScriptOp {
  static const run = 32, part = 33, watch = 34, ack = 35, stop = 36, runs = 37;
  static const state = 48, output = 49, listed = 50, error = 51;
}

const maxScriptBytes = 64 * 1024;
const _partBytes = 16 * 1024;

typedef Language = ({String id, String label, String hint});

/// The kinds a machine can say it runs, in the order they're offered. As in
/// dashboard/src/scripts/protocol.ts.
const List<Language> languages = [
  (
    id: 'shell',
    label: 'Shell',
    hint: 'For Linux. Runs in bash, or in what the first line names: #!/usr/bin/env python3',
  ),
  (id: 'powershell', label: 'PowerShell', hint: 'For Windows, in the PowerShell it comes with'),
  (id: 'pwsh', label: 'PowerShell 7', hint: 'For Windows PCs that have it installed'),
  (id: 'cmd', label: 'Command Prompt', hint: 'For Windows, as a batch file'),
];

String languageLabel(String id) => languages.where((language) => language.id == id).firstOrNull?.label ?? id;

/// What to run, and where.
class ScriptOrder {
  const ScriptOrder({
    required this.name,
    required this.language,
    required this.minutes,
    required this.system,
    required this.script,
    required this.machines,
  });

  final String name, language, script;
  final int minutes;
  final bool system;
  final List<Machine> machines;
}

/// Why a machine can't be sent this kind of script; null if it can.
String? unable(Machine machine, {required String language, required bool system}) {
  if (machine.singleView) return 'a share for one viewing';
  if (!machine.online) return 'offline';
  if (machine.scripts.isEmpty) return 'scripts are off, or its Hawk is too old';
  if (!machine.scripts.contains(language)) return 'no ${languageLabel(language)}';
  return system && machine.role != 'owner' ? 'only its owner can use SYSTEM' : null;
}

/// One script on one machine.
class _Job {
  _Job(this.sent, Machine machine)
    : result = ScriptResult(machineId: machine.id, machine: machine.name, hostname: machine.hostname) {
    decode();
  }

  final SentScript sent;
  final ScriptResult result;

  /// The machine said it has it.
  bool known = false;

  /// There's more to hear.
  bool wanted = true;
  bool stopping = false;
  int received = 0;

  /// How much it printed in all, once it's over.
  int? length;
  final _text = StringBuffer();
  late ByteConversionSink _decoder;

  /// Starts on a letter's first byte again.
  void decode() =>
      _decoder = const Utf8Decoder(allowMalformed: true)
          .startChunkedConversion(StringConversionSink.fromStringSink(_text));

  String read(List<int> data) {
    _decoder.add(data);
    final text = _text.toString();
    _text.clear();
    return text;
  }
}

/// How far it's got with one machine.
class _Link {
  bool accepted = false, elevated = false;

  /// For a fresh code, since it was accepted.
  bool asked = false;
  bool ready = false;
}

/// Sends a script to several machines and collects what each says, as in
/// dashboard/src/scripts/runner.ts: on a connection of its own, only there
/// while there's something to wait for.
///
/// Every machine is asked again after anything drops, for as long as it owes
/// an answer. That's safe: a machine runs an id once, however often it's sent.
class ScriptRunner extends ChangeNotifier {
  ScriptRunner(this._client, {required this.owners, required this.onOwnerSeen, required this.stepUp});

  final Client _client;

  /// The keys seen for owners before, by email, and a new one.
  final Map<String, String> Function() owners;
  final void Function(String email, String key) onOwnerSeen;

  /// Asks for a fresh second factor; false if they'd rather not.
  final Future<bool> Function() stepUp;

  final _sent = <SentScript>[];
  final _jobs = <_Job>[];
  final _links = <String, _Link>{};
  final _looking = <String>{};
  StreamSubscription<ScriptEvent>? _connection;

  /// Null until the relay has said which there are.
  Map<String, Machine>? _machines;
  Set<String>? _reached;
  Timer? _idle, _telling, _confirmed;
  Future<bool>? _steppingUp;
  Future<void> _sending = Future.value();
  DateTime _free = DateTime(0);
  bool _closed = false;

  /// Kept of a machine's output here, as there.
  static const _keep = 256 * 1024;

  /// Under what the relay takes from one connection, over which it drops.
  static const _bytesPerSecond = 512 * 1024;

  /// The newest first.
  List<SentScript> get sent => _sent;

  /// Asking the machines for earlier ones.
  bool get looking => _looking.isNotEmpty;

  /// With [first], only that one gets it for now. Gives back its id.
  String run(ScriptOrder order, {Machine? first}) {
    final now = first == null ? order.machines : [first];
    final sent = SentScript(
      id: _newId(),
      name: order.name,
      language: order.language,
      minutes: order.minutes,
      system: order.system,
      at: DateTime.now(),
      mine: true,
      script: order.script,
      rest: [
        if (first != null)
          for (final machine in order.machines)
            if (machine.id != first.id) machine.id,
      ],
    );
    _add(sent);
    _start(sent, now);
    return sent.id;
  }

  /// On the machines it was held back from, now that the first has shown it.
  void runRest(SentScript sent, List<Machine> machines) {
    final rest = sent.rest;
    sent.rest = const [];
    _start(sent, [
      for (final machine in machines)
        if (rest.contains(machine.id)) machine,
    ]);
  }

  void stop(SentScript sent) {
    sent.rest = const [];
    for (final job in _of(sent)) {
      if (!job.result.phase.isGoing) continue;
      job.stopping = job.wanted = true;
      if (_ready(job.result.machineId)) _say(job.result.machineId, ScriptOp.stop, {'id': sent.id});
    }
    _tell();
    _settle();
  }

  /// Has every machine that's there say what it ran before.
  void lookBack(List<Machine> machines) {
    for (final machine in machines) {
      if (!machine.online || machine.scripts.isEmpty || machine.singleView) continue;
      _looking.add(machine.id);
      if (_ready(machine.id)) _say(machine.id, ScriptOp.runs, const {'id': 'runs'});
    }
    _tell();
    _settle();
  }

  /// Fetches the output the machines still have of an earlier one.
  void read(SentScript sent) {
    for (final job in _of(sent)) {
      if (job.result.loaded || job.wanted) continue;
      job.wanted = true;
      if (_ready(job.result.machineId)) _ask(job);
    }
    _settle();
  }

  /// Machines go on with what they have.
  @override
  void dispose() {
    _closed = true;
    _idle?.cancel();
    _telling?.cancel();
    _confirmed?.cancel();
    _hangUp();
    super.dispose();
  }

  static String _newId() {
    final random = Random.secure();
    return [for (var i = 0; i < 16; i++) random.nextInt(256).toRadixString(16).padLeft(2, '0')].join();
  }

  Iterable<_Job> _of(SentScript sent) => _jobs.where((job) => job.sent == sent);

  void _add(SentScript sent) => _sent
    ..add(sent)
    ..sort((a, b) => b.at.compareTo(a.at));

  _Job _job(SentScript sent, Machine machine) {
    final job = _Job(sent, machine);
    _jobs.add(job);
    sent.results.add(job.result);
    return job;
  }

  void _start(SentScript sent, List<Machine> machines) {
    for (final machine in machines) {
      final job = _job(sent, machine);
      if (_ready(machine.id)) _ask(job);
    }
    _tell();
    _settle();
  }

  // --- The connection --------------------------------------------------------

  Set<String> get _wanted => {
    ..._looking,
    for (final job in _jobs)
      if (job.wanted) job.result.machineId,
  };

  /// Has a connection, which reaches every machine that owes something and no
  /// other.
  void _settle() {
    if (_closed) return;
    final wanted = _wanted;
    if (wanted.isEmpty) {
      if (_connection != null) _idle ??= Timer(const Duration(seconds: 5), _hangUp);
      return;
    }
    _idle?.cancel();
    _idle = null;
    if (_connection == null) {
      _connection = _client.runScripts(owners: owners()).listen(_onEvent, onDone: _hangUp);
      return;
    }
    final machines = _machines;
    if (machines == null) return;
    for (final id in wanted) {
      if (machines[id]?.online ?? false) continue;
      if (_looking.remove(id)) _tell();
      if (machines[id] == null) {
        _refuse(id, 'You no longer have access to this machine.');
      } else {
        _links.remove(id);
        _setAway(id, true);
      }
    }
    final reach = _wanted;
    _links.removeWhere((id, _) => !reach.contains(id));
    if (!setEquals(reach, _reached)) {
      _reached = reach;
      _client.reachScripts(machines: reach.toList());
    }
  }

  void _hangUp() {
    _idle?.cancel();
    _idle = null;
    unawaited(_connection?.cancel());
    if (_connection != null) _client.stopScripts();
    _connection = null;
    _machines = null;
    _reached = null;
    _links.clear();
  }

  void _onEvent(ScriptEvent event) {
    switch (event) {
      case ScriptEvent_Machines(:final machines):
        _machines = {for (final machine in machines) machine.id: machine};
        _settle();
      case ScriptEvent_Reconnecting():
        _links.clear();
        _wanted.forEach(_leave);
      case ScriptEvent_Ended(:final machine):
        _links.remove(machine);
        _leave(machine);
      case ScriptEvent_Ready(:final machine):
        _link(machine).accepted = true;
        _checkReady(machine);
      case ScriptEvent_Elevated(:final machine, :final elevated):
        final link = _link(machine)..elevated = elevated;
        if (elevated) {
          _checkReady(machine);
        } else if (link.asked) {
          _refuse(machine, 'It needs a fresh code.');
        } else {
          unawaited(_elevate(machine, link));
        }
      case ScriptEvent_Message(:final machine, :final op, :final header, :final data):
        _hear(machine, op, header, data);
      case ScriptEvent_Refused(:final machine, :final reason):
        // Without one, every machine is told of, wanted or not.
        if (_wanted.contains(machine)) _refuse(machine, reason ?? 'This relay is too old for scripts: update it.');
      case ScriptEvent_OwnerSeen(:final email, :final key):
        onOwnerSeen(email, key);
    }
  }

  void _leave(String machine) => _setAway(machine, true);

  _Link _link(String machine) => _links.putIfAbsent(machine, _Link.new);

  bool _ready(String machine) => _links[machine]?.ready ?? false;

  /// Once for all of them: each machine's view says it separately.
  Future<void> _elevate(String machine, _Link link) async {
    link.asked = true;
    final confirmed = await (_steppingUp ??= _askOnce());
    if (_closed || _links[machine] != link) return;
    if (confirmed) {
      _client.elevateScripts(machine: machine);
    } else {
      _refuse(machine, 'It wasn\'t confirmed with a code.');
    }
  }

  /// One that says so a moment later isn't worth another code.
  Future<bool> _askOnce() async {
    final confirmed = await stepUp();
    _confirmed = Timer(confirmed ? const Duration(minutes: 1) : Duration.zero, () => _steppingUp = null);
    return confirmed;
  }

  void _checkReady(String machine) {
    final link = _link(machine);
    if (link.ready || !link.accepted || !link.elevated) return;
    link.ready = true;
    _setAway(machine, false);
    for (final job in _jobs) {
      if (job.wanted && job.result.machineId == machine) _ask(job);
    }
    if (_looking.contains(machine)) _say(machine, ScriptOp.runs, const {'id': 'runs'});
  }

  // --- Messages --------------------------------------------------------------

  /// For the rest of its output, or first to run it at all.
  void _ask(_Job job) {
    final (sent, machine) = (job.sent, job.result.machineId);
    final id = sent.id;
    if (sent.script case final script? when !job.known) {
      final bytes = utf8.encode(script);
      Uint8List part(int from) => Uint8List.sublistView(bytes, from, min(from + _partBytes, bytes.length));
      final header = {
        'id': id,
        'name': sent.name,
        'language': sent.language,
        'minutes': sent.minutes,
        'length': bytes.length,
        if (sent.system) 'account': 'system',
      };
      _say(machine, ScriptOp.run, header, part(0));
      for (var offset = _partBytes; offset < bytes.length; offset += _partBytes) {
        _say(machine, ScriptOp.part, {'id': id, 'offset': offset}, part(offset));
      }
    } else {
      _say(machine, ScriptOp.watch, {'id': id, 'offset': job.received});
    }
    if (job.stopping) _say(machine, ScriptOp.stop, {'id': id});
  }

  void _say(String machine, int op, Map<String, Object> header, [List<int> data = const []]) {
    final link = _links[machine];
    _sending = _sending.then((_) async {
      final now = DateTime.now();
      final wait = _free.difference(now);
      // Sealed and as text, it's a third longer.
      final takes = Duration(microseconds: (data.length + 200) * 4 ~/ 3 * 1000000 ~/ _bytesPerSecond);
      _free = (_free.isAfter(now) ? _free : now).add(takes);
      if (wait > Duration.zero) await Future<void>.delayed(wait);
      if (_closed || _links[machine] != link) return;
      _client.sendScript(machine: machine, op: op, header: jsonEncode(header), data: data);
    });
  }

  void _hear(String machine, int op, String text, List<int> data) {
    final header = jsonDecode(text);
    if (header is! Map<String, Object?>) return;
    if (op == ScriptOp.listed) {
      _hearList(machine, data);
      if (header['last'] == true) _looking.remove(machine);
      _tell();
      return _settle();
    }
    final job = _jobs.where((job) => job.sent.id == header['id'] && job.result.machineId == machine).firstOrNull;
    if (job == null) return;
    switch (op) {
      case ScriptOp.state:
        if (!_take(job, header)) return;
        if (header['from'] case final int from when from > job.received) {
          job.received = from;
          _cut(job);
        }
      case ScriptOp.output:
        final offset = header['offset'];
        if (offset is! int || offset < job.received) return; // seen already
        if (offset > job.received) _cut(job);
        job.received = offset + data.length;
        _append(job, job.read(data));
        _say(machine, ScriptOp.ack, {'id': job.sent.id, 'received': job.received});
      case ScriptOp.error:
        if (!job.known) job.result.phase = Phase.refused;
        final message = header['message'];
        job.result.message = message is String ? message : 'The machine refused.';
        job.wanted = false;
      default:
        return;
    }
    if (job.length case final length? when job.received >= length) {
      job.wanted = job.stopping = false;
      job.result.loaded = true;
    }
    _tell();
    _settle();
  }

  bool _take(_Job job, Map<String, Object?> run) {
    final phase = Phase.of(run['state']);
    if (phase == null) return false;
    DateTime? time(Object? at) => at is int ? DateTime.fromMillisecondsSinceEpoch(at) : null;
    final (code, message, length) = (run['code'], run['message'], run['length']);
    job.known = true;
    job.result
      ..phase = phase
      ..away = false
      ..code = code is int ? code : null
      ..message = message is String ? message : null
      ..started = time(run['started'])
      ..ended = time(run['ended']);
    if (!phase.isGoing) job.length = length is int ? length : 0;
    return true;
  }

  void _cut(_Job job) {
    job.result
      ..cut = true
      ..output = '';
    job
      ..read(const [])
      ..decode();
  }

  void _append(_Job job, String text) {
    final result = job.result;
    final output = result.output + text;
    // Now and then rather than every time.
    if (output.length <= _keep * 1.25) {
      result.output = output;
      return;
    }
    final start = output.length - _keep;
    final line = output.indexOf('\n', start);
    result
      ..output = output.substring(line == -1 ? start : line + 1)
      ..cut = true;
  }

  void _hearList(String machineId, List<int> data) {
    final machine = _machines?[machineId];
    final Object? runs;
    try {
      runs = jsonDecode(utf8.decode(data));
    } on FormatException {
      return;
    }
    if (runs is! List || machine == null) return;
    for (final run in runs.whereType<Map<String, Object?>>()) {
      final (id, at, length) = (run['id'], run['sent'], run['length']);
      if (id is! String || Phase.of(run['state']) == null) continue;
      if (_jobs.any((job) => job.sent.id == id && job.result.machineId == machineId)) continue;
      var sent = _sent.where((sent) => sent.id == id).firstOrNull;
      if (sent == null) {
        final (name, language, minutes) = (run['name'], run['language'], run['minutes']);
        sent = SentScript(
          id: id,
          name: name is String ? name : 'Script',
          language: language is String ? language : '',
          minutes: minutes is int ? minutes : 0,
          system: run['account'] == 'system',
          at: DateTime.fromMillisecondsSinceEpoch(at is int ? at : 0),
          mine: run['mine'] != false,
        );
        _add(sent);
      }
      final job = _job(sent, machine);
      _take(job, run);
      job
        ..wanted = false
        ..result.loaded = !job.result.phase.isGoing && length == 0;
    }
  }

  void _refuse(String machine, String reason) {
    _looking.remove(machine);
    for (final job in _jobs) {
      if (job.result.machineId != machine || !job.wanted) continue;
      job.wanted = job.stopping = false;
      if (!job.known) job.result.phase = Phase.refused;
      job.result.message = reason;
    }
    _links.remove(machine);
    _tell();
    _settle();
  }

  void _setAway(String machine, bool away) {
    for (final job in _jobs) {
      if (job.result.machineId != machine || !job.wanted || job.result.away == away) continue;
      job.result.away = away;
      _tell();
    }
  }

  /// A few times a second at most, however many machines are talking.
  void _tell() {
    if (_closed) return;
    _telling ??= Timer(const Duration(milliseconds: 100), () {
      _telling = null;
      notifyListeners();
    });
  }
}
