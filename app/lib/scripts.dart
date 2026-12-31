import 'dart:async';
import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'package:flutter/foundation.dart';

import 'accounts.dart';
import 'schedules.dart';
import 'script_results.dart';
import 'permissions.dart';
import 'src/rust/api.dart';

/// The numbers of agent/linux/src/scripts.rs, which has the table of messages.
abstract final class ScriptOp {
  static const run = 32, part = 33, watch = 34, ack = 35, stop = 36, runs = 37;
  static const schedule = 38, schedules = 39, unschedule = 40, pause = 41, script = 42;
  static const signIn = 64, signedIn = 65;
  static const state = 48, output = 49, listed = 50, error = 51, scheduled = 52, text = 53;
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
    required this.account,
    required this.script,
    required this.machines,
    this.wait,
    this.plan,
    this.password,
  });

  final String name, language, script;
  final int minutes;

  /// As whom it runs.
  final String account;

  /// That account's, for the machines that take it. Forgotten once they've all
  /// answered.
  final String? password;
  final List<Machine> machines;

  /// How long it waits for those that are off now. Without it, they get it if
  /// they're back while the app is open.
  final Duration? wait;

  /// For one that's to run by itself.
  final SchedulePlan? plan;
}

class SchedulePlan {
  const SchedulePlan({required this.when, required this.catchUp, this.id, this.paused = false, this.remove = const []});

  final When when;
  final bool catchUp;

  /// Of the one it replaces, and whether that was.
  final String? id;
  final bool paused;

  /// Which have that one, and shouldn't any more.
  final List<Machine> remove;
}

/// Why a machine can't be sent this kind of script; null if it can. [takes] is
/// what it can be left while it's off.
String? unable(
  Machine machine, {
  required String language,
  required String account,
  String? password,
  bool scheduled = false,
  List<String> takes = const [],
}) {
  if (machine.singleView) return 'a share for one visit';
  if (!machine.online && (scheduled || takes.isEmpty || !machine.may('scripts.wait'))) return 'offline';
  final runs = machine.online ? machine.scripts : takes;
  if (runs.isEmpty) return 'scripts are off, or its Hawk is too old';
  if (!runs.contains(language)) return 'no ${languageLabel(language)}';
  if (scheduled && !machine.may('scripts.schedule')) return 'you may not schedule on it';
  if (takesPassword(machine.permissions, 'scripts.run', account)) {
    if (scheduled) return 'it takes the password each time, so no schedules';
    if (!machine.online) return 'off, and it takes the password';
    return password == null ? 'it takes the password' : null;
  }
  if (machine.may('scripts.run@$account')) return null;
  return account == 'user' ? 'you may only use other accounts' : 'you may not run them${asWhom(account, language)}';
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

  /// The relay's, and what it says of the run.
  ResultCopy? copy;
  Map<String, Object?> copied = const {};

  /// The machine hasn't said anything of it.
  bool onlyCopy = false;
  bool reading = false;

  /// Not worth asking for a code.
  bool quiet = false;

  /// The relay still says it came to nothing.
  bool listed = false;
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

/// Something asked about schedules, until the machine answers. Each can be
/// asked twice and comes to the same.
class _Task {
  _Task(this.machine, this.id, {required this.say, required this.done, this.text});

  final String machine;

  /// The schedule's, or [list].
  final String id;
  final VoidCallback say;
  final void Function(String? error) done;

  /// Of its script, as it comes.
  final BytesBuilder? text;

  /// Too short for a schedule's own id.
  static const list = 'schedules';
}

/// How far it's got with one machine.
class _Link {
  bool accepted = false, elevated = false;

  /// For its copy of the results; null for none.
  HandedKey? handed;

  /// For a fresh code, since it was accepted.
  bool asked = false;
  bool ready = false;

  /// Part of its schedules came, and there are more.
  bool listing = false;

  /// The accounts signed in to with a password, by what they're to be called.
  final signedIn = <String, String>{};
}

/// Why a machine didn't take one that was left for it.
const _problems = {
  'expired': 'It wasn\'t back in time.',
  'refused': 'The machine refused it: your access may have changed since.',
  'unreadable': 'The machine couldn\'t open it: it has a new key. Send it again.',
};

String _messageOf(Object error) => error is RelayError ? error.message : '$error';

/// Sends a script to several machines and collects what each says, as in
/// dashboard/src/scripts/runner.ts: on a connection of its own, only there
/// while there's something to wait for.
///
/// Every machine is asked again after anything drops, for as long as it owes
/// an answer. That's safe: a machine runs an id once, however often it's sent.
class ScriptRunner extends ChangeNotifier {
  ScriptRunner(
    this._client, {
    required this.owners,
    required this.onOwnerSeen,
    required this.lists,
    required this.onListSeen,
    required this.stepUp,
  });

  final Client _client;

  /// The keys seen for owners before, by email, and a new one.
  final Map<String, String> Function() owners;
  final void Function(String email, String key) onOwnerSeen;

  /// The newest changes seen in fleets' lists, by id, and a newer one.
  final Map<String, int> Function() lists;
  final void Function(String fleet, int number) onListSeen;

  /// Asks for a fresh second factor; false if they'd rather not.
  final Future<bool> Function() stepUp;

  final _sent = <SentScript>[];
  final _jobs = <_Job>[];

  /// By the script's id.
  final _passwords = <String, String>{};
  final _links = <String, _Link>{};
  final _looking = <String>{};

  /// Runs to read as soon as they're listed.
  final _finding = <String>{};
  final _tasks = <_Task>[];

  /// By the schedule's id: the machines that have it, and what it is as it was
  /// sent from here.
  final _planned = <String, List<Planned>>{};
  final _plans = <String, Schedule>{};
  StreamSubscription<ScriptEvent>? _connection;

  /// Null until the relay has said which there are.
  Map<String, Machine>? _machines;
  Set<String>? _reached;
  Timer? _idle, _telling, _confirmed, _checking;
  Future<bool>? _steppingUp;
  Future<void> _sending = Future.value();
  DateTime _free = DateTime(0);
  bool _closed = false;

  /// Whether the relay keeps copies of results; null until it's been asked.
  bool? _keeps;

  /// Kept of a machine's output here, as there.
  static const _keep = 256 * 1024;

  /// Under what the relay takes from one connection, over which it drops.
  static const _bytesPerSecond = 512 * 1024;

  /// The kinds of script each machine can be left while it's off.
  Map<String, List<String>> get takes => _takes;
  Map<String, List<String>> _takes = const {};

  /// The newest first.
  List<SentScript> get sent => _sent;

  /// Asking the machines for earlier ones.
  bool get looking => _looking.isNotEmpty || _tasks.any((task) => task.id == _Task.list);

  /// Whether the machines were asked for their schedules.
  bool get askedForSchedules => _askedForSchedules;
  bool _askedForSchedules = false;

  /// By name.
  List<ScheduleGroup> get schedules {
    final groups = <ScheduleGroup>[];
    for (final MapEntry(key: id, value: machines) in _planned.entries) {
      final schedule = machines.map((one) => one.schedule).nonNulls.firstOrNull ?? _plans[id];
      if (schedule == null) continue;
      final byName = [...machines]..sort((a, b) => a.machine.compareTo(b.machine));
      groups.add(ScheduleGroup(schedule: schedule, machines: byName));
    }
    return groups..sort((a, b) => a.schedule.name.compareTo(b.schedule.name));
  }

  /// With [first], only that one gets it for now. Gives back its id.
  String run(ScriptOrder order, {Machine? first}) {
    final now = first == null ? order.machines : [first];
    final sent = SentScript(
      id: _newId(),
      name: order.name,
      language: order.language,
      minutes: order.minutes,
      account: order.account,
      at: DateTime.now(),
      mine: true,
      script: order.script,
      wait: order.wait,
      rest: [
        if (first != null)
          for (final machine in order.machines)
            if (machine.id != first.id) machine.id,
      ],
    );
    _add(sent);
    if (order.password case final password?) _passwords[sent.id] = password;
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
      if (job.result.phase == Phase.left) unawaited(_takeBack(job));
      if (!job.result.phase.isGoing) continue;
      job
        ..quiet = false
        ..stopping = true
        ..wanted = true;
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

  /// Fetches the output of an earlier one: the relay's copy of it if there is
  /// one, or else what the machines still have.
  void read(SentScript sent) {
    for (final job in _of(sent)) {
      if (job.result.loaded || job.wanted) continue;
      if (job.copy case final copy?) {
        unawaited(_readCopy(job, copy, otherwise: true));
        continue;
      }
      job
        ..wanted = true
        ..quiet = false;
      if (_ready(job.result.machineId)) _ask(job);
    }
    _settle();
  }

  /// One that the machines ran by themselves, with its output.
  void find(String id, List<Machine> machines) {
    _finding.add(id);
    _sent.where((sent) => sent.id == id).forEach(read);
    lookBack(machines);
  }

  // --- Waiting on the relay --------------------------------------------------

  /// Whether something is about to have run: a machine it waits for is back,
  /// or has had it.
  bool isExpecting(Iterable<Machine> machines) {
    final online = {
      for (final machine in machines)
        if (machine.online) machine.id,
    };
    return _jobs.any(
      (job) =>
          job.result.phase == Phase.taken || (job.result.phase == Phase.left && online.contains(job.result.machineId)),
    );
  }

  /// Has what waits for machines that are off among what was sent. What was
  /// left from here and isn't there any more, its machine has.
  Future<void> loadWaiting(Iterable<Machine> machines) async {
    // One that's left while this is asked isn't gone for not being in it.
    final before = [
      for (final job in _jobs)
        if (job.result.phase == Phase.left) job,
    ];
    final all = await _client.waitingScripts(owners: owners());
    if (_closed || all == null) return;
    all.ownersSeen.forEach((email, key) => onOwnerSeen(email, key));
    _takes = all.takes;
    final byId = {for (final machine in machines) machine.id: machine};
    final listed = {for (final one in all.scripts) (one.machine, one.run): one};
    for (final job in _jobs) {
      final one = listed.remove((job.result.machineId, job.sent.id));
      if (one != null) {
        _settleLeft(job, one);
      } else if (job.result.phase == Phase.left && before.contains(job)) {
        // It may tell more, if that takes no code.
        final online = byId[job.result.machineId]?.online ?? false;
        job
          ..known = true
          ..quiet = online
          ..wanted = online;
        job.result
          ..phase = Phase.taken
          ..loaded = false;
        if (online && _ready(job.result.machineId)) _ask(job);
      }
    }
    for (final one in listed.values) {
      final machine = byId[one.machine];
      if (machine == null) continue;
      final job = _job(_sentAs(one), machine)
        ..wanted = false
        ..result.phase = Phase.left;
      _settleLeft(job, one);
    }
    _sent.sort((a, b) => b.at.compareTo(a.at));
    _tell();
    _settle();
  }

  SentScript _sentAs(WaitingScript one) {
    final known = _sent.where((sent) => sent.id == one.run).firstOrNull;
    if (known != null) return known;
    final run = switch (one.about) {
      final about? => jsonDecode(about),
      null => null,
    };
    final sent = _sentOf(run is Map<String, Object?> ? run : const {}, one.run);
    _add(sent);
    return sent;
  }

  void _settleLeft(_Job job, WaitingScript one) {
    if (job.result.phase != Phase.left) return;
    job.result.until = DateTime.fromMillisecondsSinceEpoch(one.until * 1000);
    if (one.problem == null) return;
    job.listed = true;
    job.result
      ..phase = Phase.refused
      ..message = _problems[one.problem] ?? 'The machine refused it.';
  }

  Future<void> _leaveFor(_Job job) async {
    final sent = job.sent;
    final until = DateTime.now().add(sent.wait!);
    final script = LeftScript(
      name: sent.name,
      language: sent.language,
      minutes: sent.minutes,
      account: sent.account,
      script: sent.script!,
    );
    Future<void> leave() => _client.leaveScript(
      machine: job.result.machineId,
      run: sent.id,
      script: script,
      until: until.millisecondsSinceEpoch ~/ 1000,
    );
    try {
      try {
        await leave();
      } on RelayError catch (error) {
        if (!error.stepUp) rethrow;
        if (_closed) return;
        if (!await (_steppingUp ??= _askOnce())) throw 'It wasn\'t confirmed with a code.';
        await leave();
      }
      if (_closed || job.result.phase != Phase.sending) return;
      job.result
        ..phase = Phase.left
        ..until = until;
      if (job.stopping) await _takeBack(job);
    } catch (error) {
      job.result
        ..phase = Phase.refused
        ..message = _messageOf(error);
    }
    job.stopping = false;
    _tell();
  }

  Future<void> _removeWaiting(_Job job) =>
      _client.ask(method: 'DELETE', path: '/api/machines/${job.result.machineId}/waiting/${job.sent.id}');

  Future<void> _takeBack(_Job job) async {
    try {
      await _removeWaiting(job);
      if (job.result.phase != Phase.left) return;
      job.result
        ..phase = Phase.stopped
        ..message = 'It was taken back before the machine had it.';
    } catch (error) {
      job.result.message = 'It couldn\'t be taken back: ${_messageOf(error)}';
    }
    _tell();
  }

  // --- Copies on the relay ---------------------------------------------------

  /// Has what the relay kept of these machines' results among what was sent.
  /// It's only read when it's asked for, or when the machine can't say the
  /// rest itself.
  Future<void> loadCopies(Iterable<Machine> machines) async {
    final copies = await _client.scriptResults();
    if (_closed) return;
    _keeps = copies != null;
    final byId = {for (final machine in machines) machine.id: machine};
    final known = {for (final job in _jobs) (job.result.machineId, job.sent.id): job};
    for (final copy in copies ?? const <ResultCopy>[]) {
      final machine = byId[copy.machine];
      final Object? run;
      try {
        run = jsonDecode(copy.about);
      } on FormatException {
        continue;
      }
      if (machine == null || run is! Map<String, Object?> || run['id'] != copy.run) continue;
      if (Phase.of(run['state']) == null) continue;
      if (known[(machine.id, copy.run)] case final job?) {
        job
          ..copy = copy
          ..copied = run;
        final phase = job.result.phase;
        final unheard = phase == Phase.left || (phase == Phase.taken && (!job.wanted || job.quiet));
        if (unheard || (job.wanted && job.result.away) || (phase.isGoing && !machine.online)) {
          _take(job, run);
          unawaited(_readCopy(job, copy));
        }
        continue;
      }
      final job = _found(run, machine)
        ..copy = copy
        ..copied = run
        ..onlyCopy = true;
      if (!job.result.loaded && _finding.contains(copy.run)) unawaited(_readCopy(job, copy));
    }
    _tell();
    _settle();
  }

  /// Whether the relay has a copy of some of its results.
  bool isCopied(SentScript sent) => _of(sent).any((job) => job.copy != null || job.listed);

  /// As much of it as takes no machine, and so no code either.
  void readCopies(SentScript sent) {
    for (final job in _of(sent)) {
      if (job.copy case final copy? when !job.result.loaded && !job.wanted) unawaited(_readCopy(job, copy));
    }
  }

  /// What was only known from there goes.
  Future<void> removeCopies(SentScript sent) async {
    await _client.ask(method: 'DELETE', path: '/api/account/results/${sent.id}');
    if (_closed) return;
    for (final job in [..._of(sent)]) {
      job.copy = null;
      if (!job.onlyCopy && !job.listed) continue;
      // What the relay only listed as having come to nothing.
      if (job.listed) unawaited(_removeWaiting(job).catchError((Object _) {}));
      _jobs.remove(job);
      sent.results.remove(job.result);
    }
    if (sent.script == null && sent.results.isEmpty) _sent.remove(sent);
    _tell();
  }

  /// With [otherwise], the machine is asked if it can't be.
  Future<void> _readCopy(_Job job, ResultCopy copy, {bool otherwise = false}) async {
    if (job.reading) return;
    job
      ..reading = true
      ..wanted = false;
    try {
      final output = await _client.scriptResult(copy: copy);
      // Asked of the machine meanwhile, or removed.
      if (_closed || job.wanted || job.copy != copy) return;
      final (length, from) = (job.copied['length'], job.copied['from']);
      job
        ..received = length is int ? length : output.length
        ..stopping = false;
      job.result
        ..output = utf8.decode(output, allowMalformed: true)
        ..cut = from is int && from > 0
        ..loaded = true
        ..away = false;
    } catch (error) {
      if (_closed || job.copy != copy) return;
      job.copy = null;
      job.result.loaded = false;
      if (_machines?[job.result.machineId]?.online == false) {
        job.result.message = 'The relay\'s copy couldn\'t be read: ${_messageOf(error)}';
      } else if (otherwise) {
        read(job.sent); // the machine may have it still
      }
    } finally {
      job.reading = false;
    }
    _tell();
    _settle();
  }

  /// It may have been done before the machine went.
  void _checkCopies() => _checking ??= Timer(const Duration(seconds: 1), () {
    _checking = null;
    final machines = _machines?.values;
    // It's tried again with the next one, or by hand.
    if (machines != null) unawaited(loadCopies(machines).catchError((Object _) {}));
  });

  /// Without a copy, rather than not at all.
  Future<HandedKey?> _hand(String machine) async {
    try {
      final keeps = _keeps ??= await _client.scriptResults() != null;
      return keeps ? _client.handKey(machine: machine) : null;
    } catch (_) {
      return null;
    }
  }

  // --- Schedules -------------------------------------------------------------

  /// Has the machines this account may schedule on say what runs by itself.
  void findSchedules(List<Machine> machines) {
    _askedForSchedules = true;
    for (final machine in machines) {
      if (!machine.online || machine.scripts.isEmpty || !machine.may('scripts.schedule')) continue;
      void say() => _say(machine.id, ScriptOp.schedules, const {'id': _Task.list});
      _do(_Task(machine.id, _Task.list, say: say, done: (_) {}));
    }
    _tell();
    _settle();
  }

  /// For an order with a plan.
  void schedule(ScriptOrder order) {
    final plan = order.plan!;
    // Short enough to have the turn's time after it, in the id of a run.
    final id = plan.id ?? _newId().substring(0, 20);
    final script = utf8.encode(order.script);
    final header = {
      'id': id,
      'name': order.name,
      'language': order.language,
      'minutes': order.minutes,
      'length': script.length,
      'when': plan.when.toJson(),
      'catch_up': plan.catchUp,
      'paused': plan.paused,
      'account': order.account,
    };
    _askedForSchedules = true;
    _plans[id] = Schedule(
      id: id,
      name: order.name,
      language: order.language,
      minutes: order.minutes,
      account: order.account,
      when: plan.when,
      catchUp: plan.catchUp,
      paused: plan.paused,
    );
    _change(id, order.machines, (machine) => _sayScript(machine, ScriptOp.schedule, header, script));
    _remove(id, plan.remove);
    _settle();
  }

  void unschedule(String id, List<Machine> machines) {
    _remove(id, machines);
    _settle();
  }

  void pause(String id, List<Machine> machines, {required bool paused}) {
    _change(id, machines, (machine) => _say(machine, ScriptOp.pause, {'id': id, 'paused': paused}));
    _settle();
  }

  void _remove(String id, List<Machine> machines) =>
      _change(id, machines, (machine) => _say(machine, ScriptOp.unschedule, {'id': id}));

  /// A schedule's script, from a machine that has it. Throws why not.
  Future<String> scriptOf(String id, Machine machine) {
    final script = Completer<String>();
    final text = BytesBuilder();
    _do(
      _Task(
        machine.id,
        id,
        text: text,
        say: () {
          text.clear();
          _say(machine.id, ScriptOp.script, {'id': id});
        },
        done: (error) => error == null
            ? script.complete(utf8.decode(text.takeBytes(), allowMalformed: true))
            : script.completeError(error),
      ),
    );
    _settle();
    return script.future;
  }

  void _change(String id, List<Machine> machines, void Function(String machine) say) {
    for (final machine in machines) {
      final planned = _plannedOn(id, machine)
        ..busy = true
        ..message = null;
      _do(
        _Task(
          machine.id,
          id,
          say: () => say(machine.id),
          done: (error) => planned
            ..busy = false
            ..message = error,
        ),
      );
    }
    _tell();
  }

  Planned _plannedOn(String id, Machine machine) {
    final all = _planned.putIfAbsent(id, () => []);
    final known = all.where((one) => one.machineId == machine.id).firstOrNull;
    if (known != null) return known..machine = machine.name;
    final planned = Planned(machineId: machine.id, machine: machine.name);
    all.add(planned);
    return planned;
  }

  /// The last thing asked of a schedule is what counts.
  void _do(_Task task) {
    for (final other in [..._tasks]) {
      if (other.machine != task.machine || other.id != task.id) continue;
      _tasks.remove(other);
      if (other.text != null) other.done('It was changed meanwhile.');
    }
    _tasks.add(task);
    if (_ready(task.machine)) task.say();
  }

  /// With no [id], everything asked of it.
  void _finish(String machine, String? id, String? error) {
    final over = [
      for (final task in _tasks)
        if (task.machine == machine && (id == null || task.id == id)) task,
    ];
    _tasks.removeWhere(over.contains);
    for (final task in over) {
      task.done(error);
    }
    if (over.isNotEmpty) _tell();
  }

  /// All a machine has, or how one of them is now that it was changed.
  void _hearSchedules(String machineId, Map<String, Object?> header, List<int> data) {
    final machine = _machines?[machineId];
    final link = _link(machineId);
    final Object? parsed;
    try {
      parsed = jsonDecode(utf8.decode(data));
    } on FormatException {
      return;
    }
    final (id, last) = (header['id'], header['last'] == true);
    if (parsed is! List || machine == null || id is! String) return;
    // It says all of those it has after this, unless one is on its way.
    if (id == _Task.list && !link.listing) _forget(machineId, (_, one) => !one.busy);
    link.listing = id == _Task.list && !last;
    if (id != _Task.list && parsed.isEmpty) _forget(machineId, (other, _) => other == id);
    for (final raw in parsed) {
      final schedule = Schedule.parse(raw, machineId: machineId, machine: machine.name);
      if (schedule != null) _plannedOn(schedule.id, machine).schedule = schedule;
    }
    if (last) _finish(machineId, id, null);
  }

  void _forget(String machine, bool Function(String id, Planned planned) which) {
    _planned.forEach((id, all) => all.removeWhere((one) => one.machineId == machine && which(id, one)));
    _planned.removeWhere((_, all) => all.isEmpty);
  }

  /// Machines go on with what they have.
  @override
  void dispose() {
    _closed = true;
    _idle?.cancel();
    _telling?.cancel();
    _confirmed?.cancel();
    _checking?.cancel();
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
    final leaving = <_Job>[];
    for (final machine in machines) {
      final job = _job(sent, machine);
      if (!machine.online && takesPassword(machine.permissions, 'scripts.run', sent.account)) {
        job.wanted = false;
        job.result
          ..phase = Phase.refused
          ..message = 'It\'s off, and the password isn\'t kept until it\'s back.';
      } else if (!machine.online && sent.wait != null) {
        job.wanted = false;
        leaving.add(job);
      } else if (_ready(machine.id)) {
        _ask(job);
      }
    }
    _tell();
    _settle();
    unawaited(_leaveAll(leaving));
  }

  /// One after the other: the first may ask for a code.
  Future<void> _leaveAll(List<_Job> jobs) async {
    for (final job in jobs) {
      await _leaveFor(job);
    }
  }

  // --- The connection --------------------------------------------------------

  Set<String> get _wanted => {
    ..._looking,
    for (final job in _jobs)
      if (job.wanted) job.result.machineId,
    for (final task in _tasks) task.machine,
  };

  /// Has a connection, which reaches every machine that owes something and no
  /// other.
  void _settle() {
    if (_closed) return;
    _passwords.removeWhere(
      (id, _) =>
          !_jobs.any((job) => job.sent.id == id && job.wanted && !job.known) &&
          !_sent.any((sent) => sent.id == id && sent.rest.isNotEmpty),
    );
    final wanted = _wanted;
    if (wanted.isEmpty) {
      if (_connection != null) _idle ??= Timer(const Duration(seconds: 5), _hangUp);
      return;
    }
    _idle?.cancel();
    _idle = null;
    if (_connection == null) {
      _connection = _client.runScripts(owners: owners(), lists: lists()).listen(_onEvent, onDone: _hangUp);
      return;
    }
    final machines = _machines;
    if (machines == null) return;
    for (final id in wanted) {
      if (machines[id]?.online ?? false) continue;
      if (_looking.remove(id)) _tell();
      if (machines[id] != null) _finish(id, null, 'It went offline before it answered.');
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
        unawaited(_accept(machine, _link(machine)));
      case ScriptEvent_Elevated(:final machine, :final elevated):
        final link = _link(machine)..elevated = elevated;
        if (elevated) {
          _checkReady(machine);
        } else if (_onlyQuiet(machine)) {
          _letBe(machine);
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
      case ScriptEvent_ListSeen(:final fleet, :final number):
        onListSeen(fleet, number);
    }
  }

  Future<void> _accept(String machine, _Link link) async {
    link.handed = await _hand(machine);
    if (_closed || _links[machine] != link) return;
    link.accepted = true;
    _checkReady(machine);
  }

  void _leave(String machine) => _setAway(machine, true);

  _Link _link(String machine) => _links.putIfAbsent(machine, _Link.new);

  bool _ready(String machine) => _links[machine]?.ready ?? false;

  /// Whether nobody asked for anything of this machine just now.
  bool _onlyQuiet(String machine) =>
      !_looking.contains(machine) &&
      _tasks.every((task) => task.machine != machine) &&
      _jobs.every((job) => job.result.machineId != machine || !job.wanted || job.quiet);

  /// Asked again, it says again whether it needs a code.
  void _letBe(String machine) {
    for (final job in _jobs) {
      if (job.result.machineId == machine) job.wanted = false;
    }
    _links.remove(machine);
    final reach = _reached = {...?_reached}..remove(machine);
    _client.reachScripts(machines: reach.toList());
    _settle();
  }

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
    for (final task in _tasks) {
      if (task.machine == machine) task.say();
    }
  }

  // --- Messages --------------------------------------------------------------

  /// For the rest of its output, or first to run it at all.
  void _ask(_Job job) {
    final (sent, machine) = (job.sent, job.result.machineId);
    final id = sent.id;
    if (sent.script case final script? when !job.known) {
      final account = _links[machine]?.signedIn[sent.account];
      final takes = takesPassword(_machines?[machine]?.permissions ?? const [], 'scripts.run', sent.account);
      if (_passwords[id] case final password? when takes && account == null) {
        // It's sent once that's answered.
        return _say(machine, ScriptOp.signIn, {'id': id, 'account': sent.account}, utf8.encode(password));
      }
      final bytes = utf8.encode(script);
      final header = {
        'id': id,
        'name': sent.name,
        'language': sent.language,
        'minutes': sent.minutes,
        'length': bytes.length,
        'account': account ?? sent.account,
      };
      _sayScript(machine, ScriptOp.run, header, bytes);
    } else {
      _say(machine, ScriptOp.watch, {'id': id, 'offset': job.received});
    }
    if (job.stopping) _say(machine, ScriptOp.stop, {'id': id});
  }

  /// With its start, and then the rest of it.
  void _sayScript(String machine, int op, Map<String, Object> header, Uint8List script) {
    Uint8List part(int from) => Uint8List.sublistView(script, from, min(from + _partBytes, script.length));
    final handed = _links[machine]?.handed;
    final copy = {
      if (handed != null) 'copy': {'key': handed.key, 'sealed': handed.sealed},
    };
    _say(machine, op, {...header, ...copy}, part(0));
    for (var offset = _partBytes; offset < script.length; offset += _partBytes) {
      _say(machine, ScriptOp.part, {'id': header['id']!, 'offset': offset}, part(offset));
    }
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
    final task = _tasks.where((task) => task.id == header['id'] && task.machine == machine).firstOrNull;
    if (op == ScriptOp.scheduled) {
      _hearSchedules(machine, header, data);
      _tell();
      return _settle();
    }
    if (task != null && op == ScriptOp.error) {
      final message = header['message'];
      _finish(machine, task.id, message is String ? message : 'The machine refused.');
      return _settle();
    }
    if (task?.text case final text? when op == ScriptOp.text) {
      text.add(data);
      final length = header['length'];
      if (length is int && text.length < length) return;
      _finish(machine, task!.id, null);
      return _settle();
    }
    final job = _jobs.where((job) => job.sent.id == header['id'] && job.result.machineId == machine).firstOrNull;
    if (job == null) return;
    switch (op) {
      case ScriptOp.signedIn:
        final (account, problem) = (header['account'], header['problem']);
        if (!job.wanted || job.known || account is! String) return;
        if (problem is! String) {
          _links[machine]?.signedIn[job.sent.account] = account;
          return _ask(job);
        }
        job.result
          ..phase = Phase.refused
          ..message = sentence(problem);
        job.wanted = false;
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
        if (!job.known || job.result.phase == Phase.taken) job.result.phase = Phase.refused;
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
      final id = run['id'];
      if (id is! String || Phase.of(run['state']) == null) continue;
      final known = _jobs.where((job) => job.sent.id == id && job.result.machineId == machineId).firstOrNull;
      if (known != null) {
        known.onlyCopy = false;
        continue;
      }
      final job = _found(run, machine);
      if (!job.result.loaded && _finding.contains(id)) {
        job.wanted = true;
        _ask(job);
      }
    }
  }

  /// One that wasn't sent from here, or not since the app was opened.
  _Job _found(Map<String, Object?> run, Machine machine) {
    final (id, length) = (run['id']! as String, run['length']);
    var sent = _sent.where((sent) => sent.id == id).firstOrNull;
    if (sent == null) {
      sent = _sentOf(run, id);
      _add(sent);
    }
    final job = _job(sent, machine);
    _take(job, run);
    return job
      ..wanted = false
      ..result.loaded = !job.result.phase.isGoing && length == 0;
  }

  SentScript _sentOf(Map<String, Object?> run, String id) {
    final (name, language, minutes, schedule) = (run['name'], run['language'], run['minutes'], run['schedule']);
    final at = run['sent'];
    return SentScript(
      id: id,
      name: name is String ? name : 'Script',
      language: language is String ? language : '',
      minutes: minutes is int ? minutes : 0,
      account: accountOf(run['account']),
      at: DateTime.fromMillisecondsSinceEpoch(at is int ? at : 0),
      mine: run['mine'] != false,
      schedule: schedule is String ? schedule : null,
    );
  }

  void _refuse(String machine, String reason) {
    _looking.remove(machine);
    _finish(machine, null, reason);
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
      if (away && (_keeps ?? false)) _checkCopies();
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
