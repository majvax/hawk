import 'dart:async';
import 'dart:convert';

import 'package:fake_async/fake_async.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/schedules.dart';
import 'package:hawk/script_results.dart';
import 'package:hawk/scripts.dart';
import 'package:hawk/src/rust/api.dart';

import 'fake_client.dart';

ScriptResult result(
  String machine,
  String output, {
  Phase phase = Phase.done,
  int? code = 0,
  String? message,
  bool cut = false,
}) => ScriptResult(machineId: machine, machine: machine, hostname: machine)
  ..phase = phase
  ..code = code
  ..message = message
  ..output = output
  ..cut = cut;

/// A runner, and the machines at the other end.
class Setting {
  Setting(this.clock, List<String> names, {List<Machine>? machines})
    : machines = machines ?? [for (final name in names) linux(name)] {
    runner = ScriptRunner(
      client,
      owners: () => const {'friend@example.com': 'a key'},
      onOwnerSeen: (email, key) => seen.add((email, key)),
      lists: () => const {'home': 3},
      onListSeen: (fleet, number) => seen.add((fleet, '$number')),
      stepUp: () async {
        asked++;
        return confirms;
      },
    );
  }

  static Machine linux(String name, {bool online = true}) => machine(name, online: online, scripts: const ['shell']);

  final FakeAsync clock;
  final client = FakeClient();
  final List<Machine> machines;
  late final ScriptRunner runner;
  final seen = <(String, String)>[];
  int asked = 0;
  bool confirms = true;

  void pass([Duration time = const Duration(milliseconds: 200)]) => clock.elapse(time);

  void tell(ScriptEvent event) {
    client.scripts!.add(event);
    pass();
  }

  void letIn(String machine, {bool elevated = true}) {
    tell(ScriptEvent.elevated(machine: machine, elevated: elevated));
    tell(ScriptEvent.ready(machine: machine));
  }

  void say(String machine, int op, Map<String, Object?> header, [String data = '']) =>
      tell(ScriptEvent.message(machine: machine, op: op, header: jsonEncode(header), data: utf8.encode(data)));

  List<(String, int, Map<String, Object?>, List<int>)> heard() {
    pass();
    final heard = [...client.scriptsSaid];
    client.scriptsSaid.clear();
    return heard;
  }

  SentScript run({
    String script = 'echo hi',
    Machine? first,
    String account = 'user',
    String? password,
    Duration? wait,
  }) {
    final order = ScriptOrder(
      name: 'Try',
      language: 'shell',
      minutes: 10,
      account: account,
      password: password,
      script: script,
      machines: machines,
      wait: wait,
    );
    final id = runner.run(order, first: first);
    return runner.sent.firstWhere((sent) => sent.id == id);
  }
}

void main() {
  test('the same output is one entry, and what failed goes first', () {
    final groups = grouped([
      result('web-1', 'Updated web-1 in 3.2s\n'),
      result('db', 'tar: /srv: no space left on device\n', code: 2),
      result('web-2', 'Updated web-2 in 14.75s\n'),
      result('nas', 'still going 41%', phase: Phase.running, code: null),
      result('web-3', 'Updated WEB-3 in 9s\n'),
      result('mail', 'permission denied\n', code: 2),
      result('old', '', phase: Phase.refused, code: null, message: 'too old'),
    ]);
    expect(
      [for (final entry in groups) '${entry.title}: ${entry.results.map((result) => result.machine).join(' ')}'],
      ['Exit code 2: db', 'Exit code 2: mail', 'Not sent: old', 'Running: nas', 'Done: web-1 web-2 web-3'],
    );
    expect(groups.first.bucket, Bucket.failed);
  });

  test('times, addresses and ids don\'t tell two apart, and words do', () {
    String said(String output) => gist(result('pc', output));
    expect(said('12:04:31 commit 9f1c2ab3 on 10.0.0.4'), said('08:59:02 commit 77aa01de on 192.168.1.20'));
    expect(said('3 packages updated'), isNot(said('3 packages failed')));
    expect(said('pcre is installed'), 'pcre is installed');
    expect(said('a facade'), 'a facade');
  });

  test('what\'s meant for a terminal is left out', () {
    expect(plain('\x1b[1;31merror\x1b[0m: no\r\n'), 'error: no\n');
    expect(plain('10%\r50%\r100%\ndone'), '100%\ndone');
    expect(plain('\x1b]0;title\x07text\x07'), 'text');
  });

  test('the last lines, and those searched for', () {
    const output = 'one\ntwo\nthree\nfour\n\n';
    final (lines, before) = lastLines(output, 2);
    expect((lines.join(' '), before), ('three four', 2));
    expect(lastLines('\n', 2).$1, isEmpty);
    expect(matching(output, 'T'), ['two', 'three']);
    final both = [result('a', 'disk full'), result('b', 'fine')];
    expect(search(both, 'FULL').single.machine, 'a');
    expect(search(both, ' '), hasLength(2));
  });

  test('a report has every machine, whatever came of it', () {
    final sent = SentScript(
      id: '1',
      name: 'Try',
      language: 'shell',
      minutes: 1,
      account: 'user',
      at: DateTime(2026),
      mine: true,
    )..results.addAll([result('a', 'fine\n'), result('b', '', phase: Phase.timedOut), result('c', 'x', cut: true)]);
    final text = report(sent);
    expect(text, contains('1 failed, 2 done'));
    expect(text, contains('=== b: Out of time ===\n(no output)'));
    expect(text, contains('=== a: Done ===\nfine\n'));
    expect(text.indexOf('=== b'), lessThan(text.indexOf('=== a')));
    expect(summary(const []), 'Not sent to any machine');
    expect(result('d', '', code: null).bucket, Bucket.failed);
  });

  test('a script is called after what it does', () {
    expect(nameOf('#!/bin/bash\n# updates\nset -e\n\n  apt upgrade -y\n'), 'apt upgrade -y');
    expect(nameOf('@echo off\r\nREM hello\r\nipconfig'), 'ipconfig');
    expect(nameOf('# nothing\n'), 'Script');
  });

  test('a script goes to each machine, and its output comes back', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      final sent = setting.run(script: 'x' * 20000);
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      expect(setting.client.reached, ['a', 'b']);
      expect(setting.heard(), isEmpty);
      setting.letIn('a');
      final said = setting.heard();
      expect([for (final (to, op, _, data) in said) (to, op, data.length)], [('a', 32, 16384), ('a', 33, 3616)]);
      expect(said.first.$3, {
        'id': sent.id,
        'name': 'Try',
        'language': 'shell',
        'minutes': 10,
        'length': 20000,
        'account': 'user',
      });
      expect(said.last.$3, {'id': sent.id, 'offset': 16384});

      setting.say('a', 48, {'id': sent.id, 'state': 'running', 'length': 0, 'from': 0});
      // A letter cut in two by the messages.
      final bytes = utf8.encode('é!');
      for (final (offset, data) in [(0, bytes.sublist(0, 1)), (1, bytes.sublist(1))]) {
        final header = jsonEncode({'id': sent.id, 'offset': offset});
        setting.tell(ScriptEvent.message(machine: 'a', op: 49, header: header, data: data));
      }
      expect(sent.results.first.output, 'é!');
      expect(setting.heard().last.$3, {'id': sent.id, 'received': 3});
      setting.say('a', 48, {'id': sent.id, 'state': 'done', 'code': 0, 'length': 3, 'from': 0});
      expect(sent.results.first.outcome, 'Done');
      // Nothing more to hear from that one.
      expect(setting.client.reached, ['b']);
      setting.tell(const ScriptEvent.refused(machine: 'b', reason: 'its settings keep shells off'));
      expect(summary(sent.results), '1 failed, 1 done');
      expect(setting.client.scripts, isNotNull);
      setting.pass(const Duration(seconds: 6));
      expect(setting.client.scripts, isNull);
      setting.runner.dispose();
    });
  });

  test('an account that takes its password is signed in to first, on each machine', () {
    Machine theirs(String name, {bool online = true}) => machine(
      name,
      online: online,
      scripts: const ['shell'],
      permissions: const ['scripts.run@password', 'scripts.wait'],
    );
    final all = [theirs('a'), theirs('b'), theirs('off', online: false)];
    expect(unable(all[0], language: 'shell', account: 'account:kim'), 'it takes the password');
    expect(unable(all[0], language: 'shell', account: 'account:kim', password: 'x'), isNull);
    expect(unable(all[0], language: 'shell', account: 'user', password: 'x'), 'you may only use other accounts');
    expect(unable(all[2], language: 'shell', account: 'account:kim', password: 'x', takes: ['shell']), contains('off'));
    fakeAsync((clock) {
      final setting = Setting(clock, const [], machines: all);
      final sent = setting.run(account: 'account:Kim', password: 'secret', wait: const Duration(hours: 1));
      expect([for (final result in sent.results) result.phase], [Phase.sending, Phase.sending, Phase.refused]);
      expect(setting.client.waiting ?? const {}, isEmpty);
      setting
        ..tell(ScriptEvent.machines(machines: setting.machines))
        ..letIn('a')
        ..letIn('b');
      expect(
        [for (final (to, op, header, data) in setting.heard()) (to, op, header['account'], utf8.decode(data))],
        [('a', 64, 'account:Kim', 'secret'), ('b', 64, 'account:Kim', 'secret')],
      );
      setting.say('a', 65, {'id': sent.id, 'account': 'account:kim', 'problem': null});
      final (to, op, header, _) = setting.heard().single;
      expect((to, op, header['account']), ('a', 32, 'account:kim'));
      setting.say('b', 65, {'id': sent.id, 'account': 'account:Kim', 'problem': 'that password is wrong'});
      expect(setting.heard(), isEmpty);
      final wrong = sent.results[1];
      expect((wrong.phase, wrong.message), (Phase.refused, 'That password is wrong.'));
      // Asked again after a drop, as it hasn't said that it has it.
      setting
        ..tell(const ScriptEvent.ended(machine: 'a'))
        ..letIn('a');
      expect(setting.heard().single.$2, 64);
      setting.runner.dispose();
    });
  });

  test('a dropped link asks for the rest, and never runs it twice', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a']);
      final sent = setting.run();
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      setting.letIn('a');
      setting.say('a', 48, {'id': sent.id, 'state': 'running', 'length': 0, 'from': 0});
      setting.say('a', 49, {'id': sent.id, 'offset': 0}, 'one ');
      setting.heard();

      setting.tell(const ScriptEvent.reconnecting());
      expect(sent.results.single.outcome, 'Running, out of reach');
      setting.letIn('a');
      final (_, op, header, _) = setting.heard().single;
      expect((op, header['offset']), (34, 4));

      setting.tell(const ScriptEvent.ended(machine: 'a'));
      setting.letIn('a');
      expect(setting.heard().single.$2, 34);
      // Printed more meanwhile than the machine keeps.
      setting.say('a', 48, {'id': sent.id, 'state': 'done', 'code': 1, 'length': 13, 'from': 10});
      setting.say('a', 49, {'id': sent.id, 'offset': 10}, 'end');
      final result = sent.results.single;
      expect((result.output, result.cut, result.outcome), ('end', true, 'Exit code 1'));
      setting.runner.dispose();
    });
  });

  test('a fresh code is asked for once, for all of them', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      final sent = setting.run();
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      for (final name in ['a', 'b']) {
        setting.client.scripts!.add(ScriptEvent.elevated(machine: name, elevated: false));
        setting.client.scripts!.add(ScriptEvent.ready(machine: name));
      }
      setting.pass();
      expect(setting.asked, 1);
      expect(setting.heard(), isEmpty);
      expect(setting.client.calls, ['elevate a', 'elevate b']);
      setting.tell(const ScriptEvent.elevated(machine: 'a', elevated: true));
      expect(setting.heard().single.$2, 32);
      setting.tell(const ScriptEvent.elevated(machine: 'b', elevated: false));
      expect(sent.results.last.message, 'It needs a fresh code.');
      setting.runner.dispose();
    });
  });

  test('one first, then the others, and all are stopped', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      final sent = setting.run(first: setting.machines.first, account: 'system');
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      expect(
        [setting.client.reached, sent.rest],
        [
          ['a'],
          ['b'],
        ],
      );
      setting.letIn('a');
      expect(setting.heard().single.$3['account'], 'system');
      setting.runner.runRest(sent, setting.machines);
      setting.pass();
      expect(setting.client.reached, ['a', 'b']);
      expect(sent.rest, isEmpty);
      setting.letIn('b');
      setting.heard();
      setting.runner.stop(sent);
      expect([for (final (to, op, _, _) in setting.heard()) (to, op)], [('a', 36), ('b', 36)]);
      setting.runner.dispose();
    });
  });

  test('earlier ones are found, and read when asked', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a']);
      setting.runner.lookBack([...setting.machines, Setting.linux('off', online: false), machine('old')]);
      expect(setting.runner.looking, isTrue);
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      setting.letIn('a');
      expect(setting.heard().single.$2, 37);
      final runs = [
        {'id': 'x', 'name': 'Before', 'language': 'shell', 'state': 'done', 'code': 0, 'sent': 5, 'length': 3},
        {'id': 'y', 'state': 'something new'},
      ];
      setting.say('a', 50, {'id': 'runs', 'last': true}, jsonEncode(runs));
      final sent = setting.runner.sent.single;
      expect((setting.runner.looking, sent.name, sent.results.single.loaded), (false, 'Before', false));
      setting.runner.read(sent);
      setting.pass();
      setting.letIn('a');
      expect(setting.heard().single.$3, {'id': 'x', 'offset': 0});
      setting.say('a', 48, {'id': 'x', 'state': 'done', 'code': 0, 'length': 3, 'from': 0});
      setting.say('a', 49, {'id': 'x', 'offset': 0}, 'yes');
      expect((sent.results.single.output, sent.results.single.loaded), ('yes', true));
      setting.runner.dispose();
    });
  });

  ResultCopy copy(String machine, String run, {int length = 9, int from = 0}) => ResultCopy(
    machine: machine,
    run: run,
    key: 'k',
    about: jsonEncode({
      'id': run,
      'name': 'Nightly',
      'language': 'shell',
      'state': 'done',
      'code': 3,
      'sent': 5,
      'length': length,
      'from': from,
    }),
  );

  test('each machine is handed a key for a copy, if the relay keeps them', () {
    fakeAsync((clock) {
      for (final keeps in [true, false]) {
        final setting = Setting(clock, ['a']);
        setting.client.copies = keeps ? [] : null;
        setting.run();
        setting.tell(ScriptEvent.machines(machines: setting.machines));
        setting.letIn('a');
        final said = setting.heard().single.$3['copy'];
        expect(said, keeps ? {'key': 'for a', 'sealed': 'sealed'} : null);
        setting.runner.dispose();
      }
    });
  });

  test('an earlier one is read without its machine', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a']);
      final off = [Setting.linux('a', online: false), Setting.linux('b', online: false)];
      setting.client.copies = [copy('a', 'x'), copy('gone', 'x'), copy('b', 'x', length: 0)];
      setting.client.copiedOutput['x'] = 'it failed';
      unawaited(setting.runner.loadCopies(off));
      setting.pass();
      final sent = setting.runner.sent.single;
      expect(sent.name, 'Nightly');
      expect(sent.results.map((result) => result.loaded), [false, true]);
      setting.runner.readCopies(sent);
      setting.pass();
      expect((sent.results.first.output, sent.results.first.code), ('it failed', 3));
      expect(setting.client.scripts, isNull);

      expect(setting.runner.isCopied(sent), isTrue);
      unawaited(setting.runner.removeCopies(sent));
      setting.pass();
      expect(setting.runner.sent, isEmpty);
      setting.runner.dispose();
    });
  });

  test('one that\'s waited for comes from the relay once its machine is gone', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a']);
      setting.client.copies = [];
      final sent = setting.run();
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      setting.letIn('a');
      setting.say('a', 48, {'id': sent.id, 'state': 'running', 'length': 0, 'from': 0});
      setting.say('a', 49, {'id': sent.id, 'offset': 0}, 'it ');
      setting.client.copies!.add(copy('a', sent.id, from: 4));
      setting.client.copiedOutput[sent.id] = 'it failed';
      setting.tell(ScriptEvent.machines(machines: [Setting.linux('a', online: false)]));
      expect(sent.results.single.away, isTrue);
      setting.pass(const Duration(seconds: 2));
      final result = sent.results.single;
      expect((result.phase, result.output, result.cut, result.away), (Phase.done, 'it failed', true, false));
      setting.runner.dispose();
    });
  });

  test('the machine is asked for a copy that can\'t be read', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a']);
      setting.client.copies = [copy('a', 'x')];
      unawaited(setting.runner.loadCopies(setting.machines));
      setting.pass();
      setting.runner.read(setting.runner.sent.single);
      setting.pass();
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      setting.letIn('a');
      expect(setting.heard().single.$3, {'id': 'x', 'offset': 0});
      setting.runner.dispose();
    });
  });

  WaitingScript waits(String machine, String run, {String? problem}) => WaitingScript(
    machine: machine,
    run: run,
    about: jsonEncode({'id': run, 'name': 'Tidy up', 'language': 'shell', 'state': 'waiting', 'sent': 5}),
    until: 2000000000,
    problem: problem,
  );

  test('one for a machine that\'s off waits on the relay, until it has it', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      setting.client.waiting = {};
      setting.machines[1] = Setting.linux('b', online: false);
      final sent = setting.run(wait: const Duration(hours: 1));
      setting.pass();
      expect(setting.client.waiting!.keys, [('b', sent.id)]);
      expect([for (final result in sent.results) result.bucket], [Bucket.running, Bucket.waiting]);
      expect(summary(sent.results), '1 running, 1 waiting');
      expect(setting.runner.isExpecting(setting.machines), isFalse);

      // It's back, and the relay doesn't have it any more.
      setting.machines[1] = Setting.linux('b');
      expect(setting.runner.isExpecting(setting.machines), isTrue);
      setting.client.waiting!.clear();
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      unawaited(setting.runner.loadWaiting(setting.machines));
      setting.pass();
      expect(sent.results.last.phase, Phase.taken);
      expect(setting.client.reached, ['a', 'b']);
      setting.letIn('b');
      final (_, op, header, _) = setting.heard().single;
      expect(op, ScriptOp.watch);
      expect(header, {'id': sent.id, 'offset': 0});
      setting
        ..say('b', ScriptOp.state, {'id': sent.id, 'state': 'done', 'code': 0, 'length': 3, 'from': 0})
        ..say('b', ScriptOp.output, {'id': sent.id, 'offset': 0}, 'hi\n');
      expect((sent.results.last.phase, sent.results.last.output, sent.results.last.loaded), (Phase.done, 'hi\n', true));
      setting.runner.dispose();
    });
  });

  test('leaving one asks for a code when the relay wants one, and says why it can\'t be', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      setting.client
        ..waiting = {}
        ..leaveError = const RelayError(message: 'a code first', stepUp: true);
      setting.machines
        ..[0] = Setting.linux('a', online: false)
        ..[1] = Setting.linux('b', online: false);
      setting.run(wait: const Duration(days: 1));
      setting.pass();
      expect((setting.asked, setting.client.waiting!.length), (1, 2));

      setting.client.leaveError = const RelayError(message: 'it takes no more', stepUp: false);
      final sent = setting.run(wait: const Duration(days: 1));
      setting.pass();
      expect((sent.results.first.phase, sent.results.first.message), (Phase.refused, 'it takes no more'));
      expect(sent.results.last.phase, Phase.left);
      setting.runner.dispose();
    });
  });

  test('nobody is asked for a code for one they left earlier, until they want it read', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a']);
      setting.client.waiting = {('a', 'x'): waits('a', 'x')};
      unawaited(setting.runner.loadWaiting([Setting.linux('a', online: false)]));
      setting.pass();
      final sent = setting.runner.sent.single;
      expect((sent.name, sent.results.single.phase, setting.client.scripts), ('Tidy up', Phase.left, null));

      setting.client.waiting!.clear();
      unawaited(setting.runner.loadWaiting(setting.machines));
      setting
        ..pass()
        ..tell(ScriptEvent.machines(machines: setting.machines))
        ..tell(const ScriptEvent.elevated(machine: 'a', elevated: false));
      expect(setting.asked, 0);
      expect(setting.client.reached, isEmpty);
      expect(sent.results.single.phase, Phase.taken);

      setting.runner.read(sent);
      setting.pass();
      expect(setting.client.reached, ['a']);
      setting.tell(const ScriptEvent.elevated(machine: 'a', elevated: false));
      expect(setting.asked, 1);
      setting.runner.dispose();
    });
  });

  test('how it went comes from the relay\'s copy, without a code', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a']);
      setting.client
        ..waiting = {('a', 'x'): waits('a', 'x')}
        ..copies = [];
      unawaited(setting.runner.loadWaiting([Setting.linux('a', online: false)]));
      setting.pass();
      setting.client
        ..waiting!.clear()
        ..copies = [copy('a', 'x')]
        ..copiedOutput['x'] = 'it failed';
      unawaited(setting.runner.loadWaiting(setting.machines));
      setting.pass();
      unawaited(setting.runner.loadCopies(setting.machines));
      setting.pass();
      final result = setting.runner.sent.single.results.single;
      expect((result.phase, result.code, result.output, setting.asked), (Phase.done, 3, 'it failed', 0));
      setting.runner.dispose();
    });
  });

  test('one that waits is taken back, and one that came to nothing says why', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      final off = [Setting.linux('a', online: false), Setting.linux('b', online: false)];
      setting.client.waiting = {('a', 'x'): waits('a', 'x', problem: 'expired'), ('b', 'x'): waits('b', 'x')};
      unawaited(setting.runner.loadWaiting(off));
      setting.pass();
      final sent = setting.runner.sent.single;
      expect((sent.results.first.outcome, sent.results.first.message), ('Not sent', 'It wasn\'t back in time.'));
      setting.runner.stop(sent);
      setting.pass();
      expect(sent.results.last.phase, Phase.stopped);
      expect(setting.client.sent.last.$1, 'DELETE /api/machines/b/waiting/x');

      expect(setting.runner.isCopied(sent), isTrue);
      unawaited(setting.runner.removeCopies(sent));
      setting.pass();
      expect([for (final result in sent.results) result.machineId], ['b']);
      expect(setting.client.sent.last.$1, 'DELETE /api/machines/a/waiting/x');
      setting.runner.dispose();
    });
  });

  test('one that\'s left while the relay is asked isn\'t gone from it', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a']);
      setting.machines[0] = Setting.linux('a', online: false);
      setting.client.waiting = {};
      final answer = Completer<WaitingScripts?>();
      setting.client.waitingAnswer = answer;
      unawaited(setting.runner.loadWaiting(setting.machines));
      final sent = setting.run(wait: const Duration(days: 1));
      setting.pass();
      answer.complete(const WaitingScripts(scripts: [], takes: {}, ownersSeen: {}));
      setting.pass();
      expect(sent.results.single.phase, Phase.left);
      setting.runner.dispose();
    });
  });

  test('a machine that\'s gone is said so', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      final sent = setting.run();
      setting.tell(ScriptEvent.machines(machines: [Setting.linux('b', online: false)]));
      expect([for (final result in sent.results) result.outcome], ['Not sent', 'Out of reach, sent once it\'s back']);
      setting.tell(const ScriptEvent.ownerSeen(email: 'friend@example.com', key: 'new'));
      expect(setting.seen.single.$2, 'new');
      setting.runner.dispose();
    });
  });

  test('when it runs, in words', () {
    const every = When();
    expect(every.described, 'Every day at 03:00');
    expect(every.copyWith(days: [5, 1, 2, 3, 4], minute: 5).described, 'Monday to Friday at 03:05');
    expect(every.copyWith(days: [7, 3]).described, 'Wed, Sun at 03:00');
    expect(every.copyWith(every: 'hours', hours: 1, minute: 30).described, 'Every hour, at :30');
    expect(every.copyWith(every: 'hours').described, 'Every 6 hours, from 00:00');
    expect(every.copyWith(every: 'month').described, 'On day 1 of the month at 03:00');
    expect(every.copyWith(every: 'month', day: 31).described, 'On day 31 of the month, or its last, at 03:00');
    expect(When.parse(jsonDecode(jsonEncode(every.toJson())))!.described, every.described);
    expect(When.parse(const {'every': 'blue moon'}), isNull);
  });

  Map<String, Object?> kept(String id, [Map<String, Object?> more = const {}]) => {
    'id': id,
    'name': 'Backup',
    'language': 'shell',
    'minutes': 10,
    'when': const When().toJson(),
    'catch_up': true,
    'paused': false,
    'next': 5,
    ...more,
  };

  test('a schedule goes to each machine, and says how it is there', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      final [a, b] = setting.machines;
      void set(List<Machine> machines, {String? id, List<Machine> remove = const []}) => setting.runner.schedule(
        ScriptOrder(
          name: 'Backup',
          language: 'shell',
          minutes: 10,
          account: 'user',
          script: 'x' * 16389,
          machines: machines,
          plan: SchedulePlan(when: const When(), catchUp: true, id: id, remove: remove),
        ),
      );
      set([a, b]);
      setting.tell(ScriptEvent.machines(machines: setting.machines));
      expect(setting.runner.schedules.single.machines.map((one) => one.busy), [true, true]);
      setting
        ..letIn('a')
        ..letIn('b');
      final said = setting.heard();
      expect(
        [for (final (to, op, _, data) in said) (to, op, data.length)],
        [('a', 38, 16384), ('a', 33, 5), ('b', 38, 16384), ('b', 33, 5)],
      );
      final id = said.first.$3['id']! as String;
      expect(id.length, lessThanOrEqualTo(24));
      expect(said.first.$3, {
        'id': id,
        'name': 'Backup',
        'language': 'shell',
        'minutes': 10,
        'length': 16389,
        'account': 'user',
        'when': const When().toJson(),
        'catch_up': true,
        'paused': false,
      });
      setting
        ..say('a', 52, {'id': id, 'last': true}, jsonEncode([kept(id)]))
        ..say('b', 51, {'id': id, 'message': 'it takes no more'});
      final group = setting.runner.schedules.single;
      expect(group.having, ['a']);
      expect(group.machines.map((one) => (one.busy, one.message)), [(false, null), (false, 'it takes no more')]);

      setting.runner.pause(id, [a], paused: true);
      setting
        ..pass()
        ..letIn('a');
      expect(setting.heard().single.$3, {'id': id, 'paused': true});
      setting.say(
        'a',
        52,
        {'id': id, 'last': true},
        jsonEncode([
          kept(id, {'paused': true, 'next': null}),
        ]),
      );
      expect(setting.runner.schedules.single.schedule.paused, isTrue);

      set([b], id: id, remove: [a]);
      setting
        ..pass()
        ..letIn('b');
      expect({for (final (to, op, _, _) in setting.heard()) (to, op)}, {('b', 38), ('b', 33), ('a', 40)});
      setting.say('a', 52, {'id': id, 'last': true}, '[]');
      expect(setting.runner.schedules.single.machines.map((one) => (one.machineId, one.busy)), [('b', true)]);
      setting.tell(ScriptEvent.machines(machines: [a, Setting.linux('b', online: false)]));
      expect(setting.runner.schedules.single.machines.single.message, contains('offline'));
      setting.runner.dispose();
    });
  });

  test('schedules are found on one\'s own machines, with their scripts and runs', () {
    fakeAsync((clock) {
      final setting = Setting(clock, ['a', 'b']);
      final theirs = machine('theirs', permissions: named('Terminal only'), scripts: const ['shell']);
      setting.runner.findSchedules([...setting.machines, theirs, Setting.linux('off', online: false)]);
      setting.tell(ScriptEvent.machines(machines: [...setting.machines, theirs]));
      expect(setting.client.reached, ['a', 'b']);
      setting
        ..letIn('a')
        ..letIn('b');
      expect(setting.heard().map((said) => said.$2), [39, 39]);
      const id = 'one-202701010300';
      final latest = {'id': id, 'state': 'done', 'code': 2, 'sent': 5, 'started': 6, 'length': 3, 'schedule': 'one'};
      setting
        ..say(
          'a',
          52,
          {'id': 'schedules', 'last': false},
          jsonEncode([
            kept('one', {'latest': latest}),
          ]),
        )
        ..say(
          'a',
          52,
          {'id': 'schedules', 'last': true},
          jsonEncode([
            kept('two', {'name': 'Another'}),
          ]),
        )
        ..say('b', 52, {'id': 'schedules', 'last': true}, jsonEncode([kept('one')]));
      expect(setting.runner.looking, isFalse);
      final [another, backup] = setting.runner.schedules;
      expect((another.schedule.name, another.machines.length, backup.machines.length), ('Another', 1, 2));
      expect((backup.latestId, backup.schedule.latest!.outcome), (id, 'Exit code 2'));

      String? script;
      setting.runner.scriptOf('one', setting.machines.first).then((text) => script = text);
      setting.pass();
      setting.letIn('a');
      expect(setting.heard().single.$2, 42);
      setting.say('a', 53, {'id': 'one', 'offset': 0, 'length': 7}, 'echo');
      // Half of it, and then the link drops: it's read again from the start.
      setting.tell(const ScriptEvent.reconnecting());
      setting.letIn('a');
      setting.say('a', 53, {'id': 'one', 'offset': 0, 'length': 7}, 'echo hi');
      expect(script, 'echo hi');
      setting.heard();

      setting.runner.find(id, setting.machines);
      setting
        ..letIn('a')
        ..letIn('b')
        ..heard();
      for (final name in ['a', 'b']) {
        setting.say(name, 50, {'id': 'runs', 'last': true}, jsonEncode([latest]));
      }
      expect(
        [for (final (to, op, header, _) in setting.heard()) (to, op, header['id'])],
        [('a', 34, id), ('b', 34, id)],
      );
      expect(setting.runner.sent.single.schedule, 'one');
      setting.runner.dispose();
    });
  });
}
