import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:xterm_plus/xterm_plus.dart';

import 'accounts.dart';
import 'kept.dart';
import 'src/rust/api.dart';

/// The messages, as in agent/windows/service/shell.hpp, which says what they mean.
abstract final class ShellOp {
  static const open = 1;
  static const input = 2;
  static const resize = 3;
  static const ack = 4;
  static const close = 5;
  static const list = 6;
  static const attach = 7;
  static const opened = 17;
  static const output = 18;
  static const exited = 19;
  static const error = 20;
  static const choices = 21;
  static const attached = 22;
  static const detached = 23;
}

/// The most bytes of input in one message; a large paste goes in several.
const _inputChunk = 16 * 1024;

/// Shift+Enter in full, for a Windows console that asked for whole keys: see
/// dashboard/src/shell/shiftEnter.ts.
const shiftEnter = '\x1b[13;28;10;1;16;1_\x1b[13;28;10;0;16;1_';
const _wholeKeysOn = '\x1b[?9001h';
const _wholeKeysOff = '\x1b[?9001l';

/// How long the first shell waits for the machine to say what it offers. One
/// too old to answer opens its own command.
const _choicesWait = Duration(milliseconds: 1500);

// --- What the machine offers -------------------------------------------------

class ShellOption {
  const ShellOption({required this.id, required this.name, required this.accounts, required this.bits});

  final String id;
  final String name;

  /// As [Offered].
  final List<String> accounts;

  /// Empty for the machine's own command, whatever that is.
  final List<int> bits;

  static ShellOption? parse(Object? value) {
    if (value case {
      'id': final String id,
      'name': final String name,
      'accounts': final List<Object?> accounts,
      'bits': final List<Object?> bits,
    }) {
      // An account this app doesn't know is left out, and so is a shell that
      // has no other.
      final known = accounts.whereType<String>().where(isAccount).toList();
      if (known.isEmpty) return null;
      return ShellOption(id: id, name: name, accounts: known, bits: bits.whereType<int>().toList());
    }
    return null;
  }
}

/// One of this account's shells that's still there.
typedef RunningShell = ({String id, String name, String account, int? bits, bool attached});

RunningShell? _running(Object? value) {
  if (value case {'id': final String id, 'name': final String name, 'account': final String account}
      when isAccount(account)) {
    final bits = value['bits'];
    return (id: id, name: name, account: account, bits: bits is int ? bits : null, attached: value['attached'] == true);
  }
  return null;
}

/// What this viewer could open right now.
class ShellChoices {
  const ShellChoices({required this.accounts, required this.shells, required this.running, required this.keepMinutes});

  /// Those this viewer may use, though a machine lists only so many.
  final List<Offered> accounts;
  final List<ShellOption> shells;
  final List<RunningShell> running;

  /// How long a shell goes on without its viewer. 0: it ends with the view.
  final int keepMinutes;

  static ShellChoices? parse(Object? value) {
    if (value case {'shells': final List<Object?> shells}) {
      final running = value['running'];
      final keep = value['keep_minutes'];
      return ShellChoices(
        accounts: parseOffered(value['accounts']),
        shells: shells.map(ShellOption.parse).nonNulls.toList(),
        running: running is List<Object?> ? running.map(_running).nonNulls.toList() : const [],
        keepMinutes: keep is int ? keep : 0,
      );
    }
    return null;
  }

  /// The nearest thing to [wanted] there is; null when there's nothing.
  /// SYSTEM only when it was asked for, or is all there is. Those who may use
  /// [any] account can name one that isn't in the list: the machine says if
  /// there's none.
  ShellChoice? settle(ShellChoice? wanted, {bool any = false}) {
    final option = shells.where((shell) => shell.id == wanted?.shell).firstOrNull ?? shells.firstOrNull;
    if (option == null) return null;
    final offered = option.accounts;
    final account = wanted != null && (offered.contains(wanted.account) || (any && accountName(wanted.account) != null))
        ? wanted.account
        : offered.contains('user')
        ? 'user'
        : offered.where((one) => one != 'system').firstOrNull ?? 'system';
    final bits = option.bits.contains(wanted?.bits) ? wanted!.bits : option.bits.firstOrNull;
    return (shell: option.id, account: account, bits: bits);
  }

  /// Accounts this shell can't be opened as, but another one can: SYSTEM never
  /// gets the machine's default. Each with the first that has it.
  List<ShellChoice> withAnotherShell(ShellChoice choice) {
    final here = shells.where((shell) => shell.id == choice.shell).firstOrNull?.accounts ?? const [];
    return [
      for (final account in accounts)
        if (!here.contains(account.id))
          if (shells.where((shell) => shell.accounts.contains(account.id)).firstOrNull case final other?)
            (shell: other.id, account: account.id, bits: choice.bits),
    ];
  }

  /// What opens by itself: the last pick, the signed-in user or the only
  /// account there is, but never SYSTEM, which takes a tap.
  ShellChoice? automatic(ShellChoice? wanted, {bool any = false}) {
    final last = wanted?.account == 'system' ? null : wanted;
    final settled = settle(
      last ?? (wanted == null ? null : (shell: wanted.shell, account: 'user', bits: wanted.bits)),
      any: any,
    );
    if (settled == null || settled.account == 'system') return null;
    final people = {for (final shell in shells) ...shell.accounts}..remove('system');
    final sure = settled.account == 'user' || settled.account == last?.account || people.length == 1;
    return sure ? settled : null;
  }

  String nameOf(ShellChoice choice) =>
      _shellName(shells.where((shell) => shell.id == choice.shell).firstOrNull?.name ?? 'Shell', choice.bits);
}

typedef ShellChoice = ({String shell, String account, int? bits});

/// The usual 64 bits go without saying.
String _shellName(String name, int? bits) => bits == 32 ? '$name (32-bit)' : name;

// --- The shells ----------------------------------------------------------------

enum ShellState {
  opening,
  open,

  /// Running on the machine without us.
  away,

  /// Open in another tab or on another device.
  elsewhere,
  exited,
  failed,
}

class Shell {
  Shell._(this.id, this.title, this.state, {required this.account});

  final String id;
  final String title;

  /// As whom it runs.
  final String account;
  ShellState state;

  /// The exit code, once it exited.
  int? code;

  /// Why it failed, or ended.
  String? message;
  late Terminal terminal;

  /// Its past is being written, for the size it was drawn at.
  bool get restoring => _past != null;

  /// The program reads whole keys, Shift+Enter included.
  bool wholeKeys = false;

  int _received = 0;
  int? _past;

  /// Shown as ended or away only because the view dropped.
  bool _lost = false;
  late ByteConversionSink _bytes;
  String _tail = '';
}

/// The open view's shells, as dashboard/src/shell/shellSessions.ts has them:
/// change them together. A shell outlives the view if the machine keeps it, and
/// is attached to again when the view is back, or from another device.
class Shells extends ChangeNotifier {
  Shells(this._client);

  final Client _client;
  final _shells = <String, Shell>{};
  int _count = 0;
  bool _connected = false;
  bool _keeps = false;
  bool _shown = false;
  bool _started = false;
  Timer? _waiting;

  /// Ctrl or Alt, tapped on the row of keys, for the next key only.
  bool ctrl = false;
  bool alt = false;

  List<Shell> get all => _shells.values.toList();
  bool get connected => _connected;

  /// Null until the machine answers.
  ShellChoices? choices;

  /// They may name an account that isn't in the list.
  bool anyAccount = false;

  /// They may sign in to one with its password. It's offered from then on, for
  /// as long as the view is there.
  SignIn? signIn;

  /// The first one opened by itself, or there was nothing to open.
  bool get started => _started;

  /// What was last picked there.
  static ShellChoice? picked(String machine) => kept.shell(machine);
  static void pick(String machine, ShellChoice choice) => kept.pickShell(machine, choice);

  @override
  void dispose() {
    _waiting?.cancel();
    super.dispose();
  }

  /// Whether messages get through: the machine accepted, allows shells, and
  /// the second factor is proved.
  set connected(bool connected) {
    if (connected == _connected) return;
    _connected = connected;
    if (connected) {
      if (_shown) requestChoices();
    } else {
      _waiting?.cancel();
      choices = null;
      for (final shell in _shells.values) {
        if (const {ShellState.opening, ShellState.open, ShellState.away}.contains(shell.state)) {
          shell
            .._lost = true
            .._past = null
            ..state = _keeps ? ShellState.away : ShellState.exited
            ..message = _keeps ? null : 'The connection to the machine dropped.';
        }
      }
    }
    notifyListeners();
  }

  /// The view is there, but terminals aren't, or not for us any more: the
  /// machine has ended what we had, and nothing comes back.
  void turnedOff() {
    connected = false;
    for (final shell in _shells.values) {
      if (shell.state != ShellState.away && shell.state != ShellState.elsewhere && !shell._lost) continue;
      shell
        .._lost = false
        ..state = ShellState.exited
        ..message = 'Terminals were turned off for you here, which ended it.';
    }
    notifyListeners();
  }

  /// The terminal is in front. The first time, with no shell there, one opens
  /// by itself. Not before: the relay logs the first message as a shell used.
  void show(String machine) {
    if (_shown) return;
    _shown = true;
    _machine = machine;
    if (_connected) requestChoices();
  }

  String _machine = '';

  /// Asks what there is again: people sign in and out.
  void requestChoices() {
    _send(ShellOp.list, {'id': 'list'});
    if (_started) return;
    _waiting?.cancel();
    _waiting = Timer(_choicesWait, _start);
  }

  void _start() {
    if (_started || !_connected) return;
    _waiting?.cancel();
    _started = true;
    if (_shells.isEmpty) {
      final offered = choices;
      final first = offered?.automatic(picked(_machine), any: anyAccount);
      if (offered == null || first != null) open(first);
    }
    notifyListeners();
  }

  /// Without a [choice], the machine's own command.
  Shell? open(ShellChoice? choice) {
    if (!_connected) return null;
    final name = choice == null ? 'Shell' : choices?.nameOf(choice) ?? 'Shell';
    final shell = _add(_newId(), name, ShellState.opening, account: choice?.account ?? 'user');
    _send(ShellOp.open, {
      'id': shell.id,
      // Until the terminal has measured itself; it sends its real size then.
      'cols': shell.terminal.viewWidth,
      'rows': shell.terminal.viewHeight,
      if (choice != null) ...{'shell': choice.shell, 'account': choice.account, 'bits': ?choice.bits},
      'keep': true,
    });
    notifyListeners();
    return shell;
  }

  Shell _add(String id, String name, ShellState state, {required String account}) {
    final shell = Shell._(id, '$name ${++_count}', state, account: account);
    _empty(shell);
    return _shells[id] = shell;
  }

  /// A new terminal, with nothing in it.
  void _empty(Shell shell) {
    final terminal = Terminal(maxLines: 5000);
    terminal
      ..onOutput = ((text) => _typed(shell, text))
      ..onResize = (cols, rows, _, _) {
        if (shell.restoring) return;
        if (shell.state == ShellState.open || shell.state == ShellState.opening) {
          _send(ShellOp.resize, {'id': shell.id, 'cols': cols, 'rows': rows});
        }
      };
    shell
      ..terminal = terminal
      ..wholeKeys = false
      .._tail = ''
      // A character can be split between two messages.
      .._bytes = const Utf8Decoder(allowMalformed: true)
          .startChunkedConversion(StringConversionSink.fromStringSink(_Writer((text) => _print(shell, text))));
  }

  void _print(Shell shell, String text) {
    final seen = shell._tail + text;
    final on = seen.lastIndexOf(_wholeKeysOn);
    final off = seen.lastIndexOf(_wholeKeysOff);
    if (on != off) shell.wholeKeys = on > off;
    shell._tail = seen.substring(max(0, seen.length - _wholeKeysOn.length + 1));
    shell.terminal.write(text);
  }

  /// Closes it on the machine, with what it's running, and forgets it.
  void close(Shell shell) {
    if (shell.state != ShellState.exited && shell.state != ShellState.failed) {
      _send(ShellOp.close, {'id': shell.id});
    }
    _shells.remove(shell.id);
    notifyListeners();
  }

  /// Takes a shell that's open elsewhere.
  void takeOver(Shell shell) {
    if (shell.state == ShellState.elsewhere) _send(ShellOp.attach, {'id': shell.id});
  }

  void _typed(Shell shell, String text) {
    var typed = text;
    if ((ctrl || alt) && text.length == 1 && text.codeUnitAt(0) >= 0x20) {
      final unit = text.toUpperCase().codeUnitAt(0);
      if (ctrl && (unit == 0x20 || (unit >= 0x40 && unit < 0x60))) typed = String.fromCharCode(unit & 0x1f);
      if (alt) typed = '\x1b$typed';
      releaseModifiers();
    }
    type(shell, typed);
  }

  void type(Shell shell, String text) {
    // While its past is written, this is the terminal answering questions that
    // were asked, and answered, back then.
    if (shell.state != ShellState.open || shell.restoring) return;
    final bytes = utf8.encode(text);
    for (var at = 0; at < bytes.length; at += _inputChunk) {
      _send(ShellOp.input, {'id': shell.id}, bytes.sublist(at, min(at + _inputChunk, bytes.length)));
    }
  }

  /// One of the row of keys, with whichever of Ctrl and Alt was tapped.
  void press(Shell shell, TerminalKey key) {
    final (withCtrl, withAlt) = (ctrl, alt);
    releaseModifiers();
    shell.terminal.keyInput(key, ctrl: withCtrl, alt: withAlt);
  }

  void toggleCtrl() {
    ctrl = !ctrl;
    notifyListeners();
  }

  void toggleAlt() {
    alt = !alt;
    notifyListeners();
  }

  void releaseModifiers() {
    if (!ctrl && !alt) return;
    ctrl = alt = false;
    notifyListeners();
  }

  // --- From the machine ----------------------------------------------------------

  void handle(int op, String rawHeader, Uint8List data) {
    final Map<String, Object?> header;
    try {
      if (op == ShellOp.choices) {
        final offered = ShellChoices.parse(jsonDecode(utf8.decode(data)));
        if (offered == null) return;
        choices = offered;
        _keeps = offered.keepMinutes > 0;
        _rejoin(offered);
        _start();
        notifyListeners();
        return;
      }
      final parsed = jsonDecode(rawHeader);
      if (parsed is! Map<String, Object?>) return;
      header = parsed;
    } on FormatException {
      return;
    }
    final shell = _shells[header['id']];
    if (shell == null) return;
    int? number(String name) => switch (header[name]) {
      final int value => value,
      _ => null,
    };
    final reason = switch (header['message']) {
      final String text => text,
      _ => null,
    };
    switch (op) {
      case ShellOp.opened:
        shell.state = ShellState.open;
      case ShellOp.attached:
        shell
          ..state = ShellState.open
          .._lost = false
          ..message = null
          .._received = 0
          .._past = number('length') ?? 0;
        _empty(shell);
        shell.terminal.resize(number('cols') ?? 80, number('rows') ?? 24);
        _checkRestored(shell);
      case ShellOp.detached:
        shell
          ..state = ShellState.elsewhere
          .._past = null;
      case ShellOp.output:
        // Anything but the next chunk would garble the screen; an honest relay
        // never reorders a queue.
        if (number('offset') != shell._received) return;
        shell._bytes.add(data);
        shell._received += data.length;
        // The machine holds back past 256 KB unacknowledged.
        if (shell.state == ShellState.open) _send(ShellOp.ack, {'id': shell.id, 'received': shell._received});
        if (!shell.restoring) return; // the terminal shows it by itself
        _checkRestored(shell);
      case ShellOp.exited:
        shell
          ..state = ShellState.exited
          ..code = number('code');
      case ShellOp.error:
        shell
          ..state = shell.state == ShellState.opening ? ShellState.failed : ShellState.exited
          ..message = reason ?? 'The machine refused.';
      default:
        return;
    }
    notifyListeners();
  }

  void _checkRestored(Shell shell) {
    if (shell._received >= (shell._past ?? 0)) shell._past = null;
  }

  /// Back to the shells the machine kept: ours, and any this account left from
  /// somewhere else.
  void _rejoin(ShellChoices choices) {
    for (final running in choices.running) {
      var shell = _shells[running.id];
      if (shell == null) {
        final state = running.attached ? ShellState.elsewhere : ShellState.away;
        shell = _add(running.id, _shellName(running.name, running.bits), state, account: running.account)
          .._lost = !running.attached;
      }
      if (shell._lost) {
        shell
          .._lost = false
          ..state = ShellState.away
          ..message = null;
        _send(ShellOp.attach, {'id': shell.id});
      }
    }
    final running = {for (final shell in choices.running) shell.id};
    for (final shell in _shells.values) {
      if (running.contains(shell.id)) continue;
      if (shell.state == ShellState.away || shell.state == ShellState.elsewhere) {
        shell
          .._lost = false
          ..state = ShellState.exited
          ..message = 'The shell has ended.';
      }
    }
  }

  void _send(int op, Map<String, Object?> header, [List<int> data = const []]) {
    if (_connected) _client.sendShell(op: op, header: jsonEncode(header), data: data);
  }

  static String _newId() {
    final random = Random.secure();
    return List.generate(16, (_) => random.nextInt(256).toRadixString(16).padLeft(2, '0')).join();
  }
}

class _Writer implements StringSink {
  _Writer(this._write);

  final void Function(String) _write;

  @override
  void write(Object? object) => _write('$object');

  @override
  void writeAll(Iterable<Object?> objects, [String separator = '']) => _write(objects.join(separator));

  @override
  void writeCharCode(int charCode) => _write(String.fromCharCode(charCode));

  @override
  void writeln([Object? object = '']) => _write('$object\n');
}
