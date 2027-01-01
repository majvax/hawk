import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/accounts.dart';
import 'package:hawk/shells.dart';
import 'package:xterm_plus/xterm_plus.dart';

import 'fake_client.dart';

void main() {
  late FakeClient client;
  late Shells shells;

  setUp(() {
    client = FakeClient();
    shells = Shells(client);
  });
  tearDown(() => shells.dispose());

  void say(int op, Map<String, Object?> header, [List<int> data = const []]) =>
      shells.handle(op, jsonEncode(header), Uint8List.fromList(data));

  void offer({List<Object?> running = const [], List<String> accounts = const ['user'], int keep = 480}) => say(
    ShellOp.choices,
    {'id': 'list'},
    utf8.encode(
      jsonEncode({
        'accounts': [
          for (final id in {'user', ...accounts})
            {'id': id, 'name': id == 'user' && !accounts.contains(id) ? null : 'you'},
        ],
        'shells': [
          {'id': 'bash', 'name': 'bash', 'accounts': accounts, 'bits': <int>[]},
          {
            'id': 'cmd',
            'name': 'Command Prompt',
            'accounts': accounts,
            'bits': [64, 32],
          },
        ],
        'running': running,
        'keep_minutes': keep,
      }),
    ),
  );

  /// What was sent since the last time, without the ids.
  List<(int, Map<String, Object?>, String)> sent() {
    final all = [...client.shell];
    client.shell.clear();
    return all;
  }

  /// Shown, confirmed and open.
  Shell opened() {
    shells
      ..show('pc')
      ..connected = true;
    offer();
    final shell = shells.all.single;
    say(ShellOp.opened, {'id': shell.id});
    sent();
    return shell;
  }

  String screen(Shell shell) => shell.terminal.buffer.getText().trimRight();

  test('nothing is sent before the terminal is shown', () {
    shells.connected = true;
    expect(sent(), isEmpty);
    shells.show('pc');
    expect(sent().single.$1, ShellOp.list);
  });

  test('the first shell opens by itself, once', () {
    shells
      ..show('pc')
      ..connected = true;
    sent();
    offer();
    final (op, header, _) = sent().single;
    expect(op, ShellOp.open);
    expect(header, {
      'id': matches(RegExp(r'^[0-9a-f]{32}$')),
      'cols': 80,
      'rows': 24,
      'shell': 'bash',
      'account': 'user',
      'keep': true,
    });
    offer(
      running: [
        {'id': header['id'], 'name': 'bash', 'account': 'user', 'attached': true},
      ],
    );
    expect(sent(), isEmpty);
    expect(shells.all, hasLength(1));
  });

  test('SYSTEM never opens by itself', () {
    shells
      ..show('pc')
      ..connected = true;
    sent();
    offer(accounts: ['system']);
    expect(sent(), isEmpty);
    expect(shells.choices!.settle(null)!.account, 'system');
  });

  test('whoever can\'t have this shell is shown with one they can have', () {
    final choices = ShellChoices.parse({
      'accounts': [
        {'id': 'user', 'name': 'ana'},
        {'id': 'system', 'name': 'SYSTEM'},
      ],
      'shells': [
        {
          'id': 'default',
          'name': 'Machine\'s default',
          'accounts': ['user'],
          'bits': <int>[],
        },
        {
          'id': 'cmd',
          'name': 'Command Prompt',
          'accounts': ['user', 'system'],
          'bits': [64],
        },
      ],
    })!;
    final first = choices.settle(null)!;
    expect(choices.withAnotherShell(first), [(shell: 'cmd', account: 'system', bits: null)]);
    expect(choices.withAnotherShell((shell: 'cmd', account: 'user', bits: 64)), isEmpty);
  });

  test('nor somebody\'s, unless it was picked before or is the only one', () {
    ShellChoices people(List<String> names) => ShellChoices.parse({
      'accounts': [
        {'id': 'user', 'name': null},
        for (final name in names) {'id': 'account:$name', 'name': name},
      ],
      'shells': [
        {
          'id': 'login',
          'name': 'bash',
          'accounts': [for (final name in names) 'account:$name'],
          'bits': <int>[],
        },
      ],
    })!;
    ShellChoice as(String name) => (shell: 'login', account: 'account:$name', bits: null);
    final two = people(['kim', 'web']);
    expect(two.automatic(null), null);
    expect(two.automatic(as('web')), as('web'));
    expect(people(['web']).automatic(null), as('web'));
    expect(two.automatic(as('gone')), null);
    // Not in the list, but they may name any.
    expect(two.automatic(as('gone'), any: true), as('gone'));
  });

  test('accounts are called what the machine calls them', () {
    final offered = parseOffered([
      {'id': 'user', 'name': 'ana'},
      {'id': 'account:web', 'name': 'web'},
      {'id': 'system', 'name': 'root'},
      {'id': 'guest', 'name': 'x'},
      {'id': 'account:'},
    ]);
    expect([for (final one in offered) accountLabel(one.id, offered)], ['Signed-in user (ana)', 'web', 'root']);
    expect(
      (accountLabel('user', const []), accountLabel(r'account:CORP\kim', const [])),
      ('Signed-in user', r'CORP\kim'),
    );
    expect(
      (asWhom('user', 'cmd'), asWhom('system', 'shell'), asWhom('account:web', 'shell')),
      ('', ' as root', ' as web'),
    );
  });

  testWidgets('a machine too old to answer opens its own command', (tester) async {
    shells
      ..show('pc')
      ..connected = true;
    sent();
    await tester.pump(const Duration(seconds: 2));
    final (op, header, _) = sent().single;
    expect(op, ShellOp.open);
    expect(header.containsKey('shell'), isFalse);
  });

  test('output is shown and acknowledged, a split character included', () {
    final shell = opened();
    final bytes = utf8.encode('é\r\n');
    say(ShellOp.output, {'id': shell.id, 'offset': 0}, bytes.sublist(0, 1));
    say(ShellOp.output, {'id': shell.id, 'offset': 1}, bytes.sublist(1));
    // Out of order: dropped.
    say(ShellOp.output, {'id': shell.id, 'offset': 99}, utf8.encode('garbage'));
    expect(screen(shell), 'é');
    expect(sent().map((message) => (message.$1, message.$2['received'])), [(ShellOp.ack, 1), (ShellOp.ack, 4)]);
  });

  test('a large paste goes in several messages', () {
    final shell = opened();
    shells.type(shell, 'a' * 40000);
    expect(sent().map((message) => message.$3.length), [16384, 16384, 7232]);
  });

  test('Ctrl and Alt from the row of keys are for one key', () {
    final shell = opened();
    shells.toggleCtrl();
    shell.terminal.textInput('c');
    shell.terminal.textInput('c');
    shells.toggleAlt();
    shell.terminal.textInput('b');
    shells.toggleCtrl();
    shells.press(shell, TerminalKey.arrowRight);
    expect(sent().map((message) => message.$3), ['\x03', 'c', '\x1bb', '\x1b[1;5C']);
    expect(shells.ctrl || shells.alt, isFalse);
  });

  test('a shell comes back with what it missed, at the size that was drawn for', () {
    final shell = opened();
    say(ShellOp.output, {'id': shell.id, 'offset': 0}, utf8.encode('before'));
    sent();
    shells.connected = false;
    expect(shell.state, ShellState.away);

    shells.connected = true;
    expect(sent().single.$1, ShellOp.list);
    offer(
      running: [
        {'id': shell.id, 'name': 'bash', 'account': 'user', 'attached': false},
      ],
    );
    final (op, header, _) = sent().single;
    expect(op, ShellOp.attach);
    expect(header, {'id': shell.id});

    // It asks where the cursor is, which was answered back then.
    final past = utf8.encode('before, after\x1b[6n');
    say(ShellOp.attached, {'id': shell.id, 'cols': 100, 'rows': 30, 'length': past.length});
    expect((shell.restoring, shell.terminal.viewWidth), (true, 100));
    say(ShellOp.output, {'id': shell.id, 'offset': 0}, past);
    expect((shell.restoring, screen(shell)), (false, 'before, after'));
    expect(sent().map((message) => message.$1), [ShellOp.ack]);
    shell.terminal.resize(90, 20);
    expect(sent().single.$1, ShellOp.resize);
  });

  test('terminals turned off for them end theirs, and nothing is said to come back', () {
    final shell = opened();
    shells.turnedOff();
    expect(
      (shell.state, shell.message),
      (ShellState.exited, 'Terminals were turned off for you here, which ended it.'),
    );
  });

  test('a shell that ended meanwhile says so', () {
    final shell = opened();
    shells
      ..connected = false
      ..connected = true;
    offer();
    expect((shell.state, shell.message), (ShellState.exited, 'The shell has ended.'));
  });

  test('one open elsewhere is taken over only when asked', () {
    shells
      ..show('pc')
      ..connected = true;
    offer(
      running: [
        {'id': 'other', 'name': 'bash', 'account': 'user', 'attached': true},
      ],
    );
    final shell = shells.all.single;
    expect(shell.state, ShellState.elsewhere);
    expect(sent().map((message) => message.$1), [ShellOp.list]);
    shells.takeOver(shell);
    expect(sent().single.$1, ShellOp.attach);
  });

  test('a Windows console that wants whole keys is noticed', () {
    final shell = opened();
    const on = '\x1b[?9001h';
    say(ShellOp.output, {'id': shell.id, 'offset': 0}, utf8.encode(on.substring(0, 4)));
    say(ShellOp.output, {'id': shell.id, 'offset': 4}, utf8.encode(on.substring(4)));
    expect(shell.wholeKeys, isTrue);
    say(ShellOp.output, {'id': shell.id, 'offset': 8}, utf8.encode('\x1b[?9001l'));
    expect(shell.wholeKeys, isFalse);
  });

  test('closing one ends it on the machine', () {
    final shell = opened();
    shells.close(shell);
    final (op, header, _) = sent().single;
    expect(op, ShellOp.close);
    expect(header, {'id': shell.id});
    expect(shells.all, isEmpty);
  });
}
