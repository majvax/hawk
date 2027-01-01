import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:xterm_plus/xterm_plus.dart';

import 'accounts.dart';
import 'shells.dart';
import 'theme.dart';
import 'widgets.dart';

/// The view's shells, one at a time, under a tab for each.
class TerminalPane extends StatefulWidget {
  const TerminalPane({super.key, required this.shells, required this.machine});

  final Shells shells;

  /// The machine's id, to remember what was picked for it.
  final String machine;

  @override
  State<TerminalPane> createState() => _TerminalPaneState();
}

class _TerminalPaneState extends State<TerminalPane> {
  final _focus = FocusNode();
  final _selection = TerminalController();
  String? _active;

  Shells get _shells => widget.shells;

  @override
  void initState() {
    super.initState();
    _shells.show(widget.machine);
  }

  @override
  void dispose() {
    _focus.dispose();
    _selection.dispose();
    super.dispose();
  }

  void _show(Shell? shell) {
    if (shell == null) return;
    _selection.clearSelection();
    setState(() => _active = shell.id);
    _focus.requestFocus();
  }

  Future<void> _open() async {
    final offered = _shells.choices;
    var choice = offered?.settle(Shells.picked(widget.machine), any: _shells.anyAccount);
    if (offered != null && choice != null) {
      final only = offered.shells.length == 1 && offered.shells.single.accounts.length == 1;
      if (!only || _shells.anyAccount || _shells.signIn != null || offered.shells.single.bits.length > 1) {
        choice = await showDialog<ShellChoice>(
          context: context,
          builder: (_) =>
              _ShellDialog(choices: offered, first: choice!, any: _shells.anyAccount, signIn: _shells.signIn),
        );
        if (choice == null) return;
        // One they signed in to is for this visit.
        final next = offered.settle(choice, any: _shells.anyAccount);
        if (next == choice) Shells.pick(widget.machine, choice);
      }
    }
    _show(_shells.open(choice));
  }

  /// With nothing else to open: in the terminal's place.
  Widget _signIn(SignIn signIn) => Center(
    child: SingleChildScrollView(
      padding: const EdgeInsets.all(16),
      child: Column(
        spacing: 16,
        children: [
          const Text(
            'Sign in to one of the computer\'s accounts to open a shell as it.',
            textAlign: TextAlign.center,
            style: TextStyle(color: Hawk.fg2),
          ),
          SignInEntry(
            onSignIn: signIn,
            onDone: (account) => _show(_shells.open((shell: 'default', account: account, bits: null))),
          ),
        ],
      ),
    ),
  );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _shells,
    builder: (context, _) {
      final all = _shells.all;
      final active = all.where((shell) => shell.id == _active).firstOrNull ?? all.lastOrNull;
      final status = active == null ? null : _status(active);
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _tabs(all, active),
          ?status,
          Expanded(
            child: active == null || active.state == ShellState.failed
                ? switch (_shells.signIn) {
                    final signIn? when _shells.choices?.shells.isEmpty ?? false => _signIn(signIn),
                    _ => Center(
                      child: Text(active == null ? _emptyText() : '', style: const TextStyle(color: Hawk.fg2)),
                    ),
                  }
                : _terminal(active),
          ),
          if (active != null && Hawk.isTouch(context)) _keys(active),
        ],
      );
    },
  );

  Widget _tabs(List<Shell> all, Shell? active) {
    final choices = _shells.choices;
    final nothing = choices != null && choices.shells.isEmpty;
    return Bar(
      height: Hawk.isTouch(context) ? 44 : 32,
      children: [
        Expanded(
          child: ListView(
            scrollDirection: Axis.horizontal,
            children: [
              for (final shell in all)
                Semantics(
                  selected: shell == active,
                  child: BarCell(
                    color: shell == active ? Hawk.raise : null,
                    padding: 12,
                    onTap: () => _show(shell),
                    child: Row(
                      spacing: 8,
                      children: [
                        Text(
                          '${shell.title}${_suffix(shell.state)}',
                          style: Hawk.mono.copyWith(fontSize: 11.5, color: shell == active ? Hawk.fg : Hawk.fg2),
                        ),
                        if (shell.account != 'user')
                          Tag(
                            accountLabel(shell.account, choices?.accounts ?? const []),
                            tone: shell.account == 'system' ? Hawk.warn : Hawk.fg2,
                          ),
                      ],
                    ),
                  ),
                ),
            ],
          ),
        ),
        _action('New shell', Icons.add, _shells.connected && !nothing ? _open : null),
        if (active != null)
          _action(
            active.state == ShellState.open ? 'End this shell and what it\'s running' : 'Close',
            Icons.close,
            // Without the machine it would only look closed.
            active.state == ShellState.away && !_shells.connected ? null : () => _shells.close(active),
          ),
      ],
    );
  }

  Widget _action(String name, IconData icon, VoidCallback? onTap) => Tooltip(
    message: name,
    child: BarCell(
      end: true,
      padding: 12,
      onTap: onTap,
      child: Icon(icon, size: 17, semanticLabel: name, color: onTap == null ? Hawk.fg3 : Hawk.fg),
    ),
  );

  static String _suffix(ShellState state) => switch (state) {
    ShellState.opening => ' (starting)',
    ShellState.open => '',
    ShellState.away => ' (reconnecting)',
    ShellState.elsewhere => ' (elsewhere)',
    ShellState.exited => ' (ended)',
    ShellState.failed => ' (failed)',
  };

  String _emptyText() {
    if (!_shells.connected) return 'Waiting for the machine…';
    if (!_shells.started) return 'Starting a shell…';
    final choices = _shells.choices;
    if (choices == null) return 'No shell is open.';
    final user = choices.accounts.where((one) => one.id == 'user').firstOrNull;
    if (choices.shells.isEmpty) {
      return user != null && user.name == null
          ? 'Nobody is signed in on this machine, so there\'s no account to open a shell as.'
          : 'None of the accounts you may use can open a shell on this machine.';
    }
    final others = [
      for (final one in choices.accounts)
        if (one.id != 'user') one,
    ];
    if (user?.name != null || others.isEmpty || choices.automatic(null) != null) return 'No shell is open.';
    return others.length > 1
        ? 'Nobody is signed in on this machine. Choose whose account to open a shell as.'
        : 'Nobody is signed in on this machine. You can open a shell as ${accountLabel(others.single.id, others)}.';
  }

  Widget? _status(Shell shell) {
    final text = switch (shell.state) {
      ShellState.opening || ShellState.open => null,
      ShellState.away => 'The connection dropped. The shell is still running, and comes back with it.',
      ShellState.elsewhere => 'This shell is open in another tab or on another device.',
      ShellState.exited ||
      ShellState.failed => shell.message ?? 'The shell exited${shell.code == null ? '' : ' with code ${shell.code}'}.',
    };
    if (text == null) return null;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      decoration: const BoxDecoration(
        color: Hawk.rail,
        border: Border(bottom: Hawk.hairline),
      ),
      child: Row(
        spacing: 12,
        children: [
          Expanded(
            child: Text(text, style: const TextStyle(color: Hawk.fg2)),
          ),
          if (shell.state == ShellState.elsewhere)
            HawkButton(
              'Continue here',
              small: true,
              onPressed: _shells.connected ? () => _shells.takeOver(shell) : null,
            ),
        ],
      ),
    );
  }

  Widget _terminal(Shell shell) {
    final touch = Hawk.isTouch(context);
    return TerminalView(
      shell.terminal,
      key: ValueKey(shell.id),
      controller: _selection,
      focusNode: _focus,
      autofocus: true,
      // Its past keeps the size it was drawn for.
      autoResize: !shell.restoring,
      theme: _colors,
      textStyle: const TerminalStyle(fontFamily: Hawk.monoFamily),
      padding: const EdgeInsets.all(6),
      cursorBlink: true,
      // Each letter as it's typed, not once the word is done.
      enableSuggestions: false,
      deleteDetection: touch,
      onKeyEvent: (_, event) => _onKey(shell, event),
    );
  }

  KeyEventResult _onKey(Shell shell, KeyEvent event) {
    final keyboard = HardwareKeyboard.instance;
    final whole =
        shell.wholeKeys &&
        event.logicalKey == LogicalKeyboardKey.enter &&
        keyboard.isShiftPressed &&
        !keyboard.isControlPressed &&
        !keyboard.isAltPressed &&
        !keyboard.isMetaPressed;
    if (!whole) return KeyEventResult.ignored;
    if (event is! KeyUpEvent) _shells.type(shell, shiftEnter);
    return KeyEventResult.handled;
  }

  /// What a phone's keyboard doesn't have.
  Widget _keys(Shell shell) {
    Widget key(String name, VoidCallback onTap, {String? text, IconData? icon, bool? held}) => Semantics(
      toggled: held,
      child: BarCell(
        color: held ?? false ? Hawk.accent : null,
        padding: 14,
        onTap: onTap,
        child: icon != null
            ? Icon(icon, size: 18, semanticLabel: name)
            : Text(
                text ?? name,
                semanticsLabel: name,
                style: Hawk.mono.copyWith(color: held ?? false ? Hawk.base : Hawk.fg),
              ),
      ),
    );
    Widget press(String name, TerminalKey pressed, {IconData? icon}) =>
        key(name, () => _shells.press(shell, pressed), icon: icon);
    Widget symbol(String name, String text) => key(name, () => shell.terminal.textInput(text), text: text);
    return Bar(
      height: 44,
      bottom: true,
      children: [
        Expanded(
          child: ListView(
            scrollDirection: Axis.horizontal,
            children: [
              press('Esc', TerminalKey.escape),
              press('Tab', TerminalKey.tab),
              key('Ctrl', _shells.toggleCtrl, held: _shells.ctrl),
              key('Alt', _shells.toggleAlt, held: _shells.alt),
              press('Left', TerminalKey.arrowLeft, icon: Icons.keyboard_arrow_left),
              press('Down', TerminalKey.arrowDown, icon: Icons.keyboard_arrow_down),
              press('Up', TerminalKey.arrowUp, icon: Icons.keyboard_arrow_up),
              press('Right', TerminalKey.arrowRight, icon: Icons.keyboard_arrow_right),
              key('Paste', () => pasteClipboard(shell.terminal, _selection), icon: Icons.content_paste),
              symbol('Slash', '/'),
              symbol('Hyphen', '-'),
              symbol('Pipe', '|'),
              symbol('Tilde', '~'),
              press('Home', TerminalKey.home),
              press('End', TerminalKey.end),
              press('PgUp', TerminalKey.pageUp),
              press('PgDn', TerminalKey.pageDown),
            ],
          ),
        ),
      ],
    );
  }
}

/// The web dashboard's terminal: xterm.js's own colors, on its background.
const _colors = TerminalTheme(
  cursor: Color(0xFFFFFFFF),
  selectionCursor: Color(0xFFFFFFFF),
  selection: Color(0x6600D5DF),
  foreground: Color(0xFFFFFFFF),
  background: Color(0xFF050606),
  black: Color(0xFF2E3436),
  red: Color(0xFFCC0000),
  green: Color(0xFF4E9A06),
  yellow: Color(0xFFC4A000),
  blue: Color(0xFF3465A4),
  magenta: Color(0xFF75507B),
  cyan: Color(0xFF06989A),
  white: Color(0xFFD3D7CF),
  brightBlack: Color(0xFF555753),
  brightRed: Color(0xFFEF2929),
  brightGreen: Color(0xFF8AE234),
  brightYellow: Color(0xFFFCE94F),
  brightBlue: Color(0xFF729FCF),
  brightMagenta: Color(0xFFAD7FA8),
  brightCyan: Color(0xFF34E2E2),
  brightWhite: Color(0xFFEEEEEC),
  searchHitBackground: Color(0xFFF59E0B),
  searchHitBackgroundCurrent: Color(0xFF00D5DF),
  searchHitForeground: Color(0xFF08090A),
);

/// Which shell to open, as whom: only what the machine offers.
class _ShellDialog extends StatefulWidget {
  const _ShellDialog({required this.choices, required this.first, required this.any, required this.signIn});

  final ShellChoices choices;

  /// They may name an account that isn't in the list.
  final bool any;
  final SignIn? signIn;
  final ShellChoice first;

  @override
  State<_ShellDialog> createState() => _ShellDialogState();
}

class _ShellDialogState extends State<_ShellDialog> {
  late ShellChoice _choice = widget.first;
  final _name = TextEditingController();

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _use() {
    final name = _name.text.trim();
    if (name.isEmpty) return;
    _name.clear();
    _pick((shell: _choice.shell, account: 'account:$name', bits: _choice.bits));
  }

  /// Another shell may not have the same accounts or bits.
  void _pick(ShellChoice wanted) => setState(() => _choice = widget.choices.settle(wanted, any: widget.any) ?? _choice);

  @override
  Widget build(BuildContext context) {
    final choices = widget.choices;
    final (:shell, :account, :bits) = _choice;
    final option = choices.shells.firstWhere((option) => option.id == shell);
    final others = choices.withAnotherShell(_choice);
    final keep = choices.keepMinutes;
    return HawkDialog(
      title: 'New shell',
      body: ConstrainedBox(
        constraints: BoxConstraints(maxHeight: MediaQuery.sizeOf(context).height * 0.6),
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final option in choices.shells)
                _row(option.name, option.id == shell, (shell: option.id, account: account, bits: bits)),
              if (option.accounts.length > 1 ||
                  others.isNotEmpty ||
                  widget.any ||
                  widget.signIn != null ||
                  account != 'user') ...[
                _heading('Run as'),
                for (final one in [...option.accounts, if (!option.accounts.contains(account)) account])
                  _row(accountLabel(one, choices.accounts), one == account, (shell: shell, account: one, bits: bits)),
                for (final other in others)
                  _row(
                    '${accountLabel(other.account, choices.accounts)}, in '
                    '${choices.shells.firstWhere((option) => option.id == other.shell).name}',
                    false,
                    other,
                  ),
              ],
              if (widget.any)
                Padding(
                  padding: const EdgeInsets.only(top: 6),
                  child: AccountEntry(controller: _name, button: 'Use', onDone: _use),
                ),
              if (widget.signIn case final signIn?) ...[
                _heading('Or another account, with its password'),
                SignInEntry(
                  onSignIn: signIn,
                  button: 'Sign in and open',
                  onDone: (account) => Navigator.pop(context, (shell: shell, account: account, bits: bits)),
                ),
              ],
              if (option.bits.length > 1) ...[
                _heading('Architecture'),
                for (final one in option.bits)
                  _row('$one-bit', one == bits, (shell: shell, account: account, bits: one)),
              ],
              if (account == 'system')
                Padding(
                  padding: const EdgeInsets.only(top: 12),
                  child: Text(
                    '${accountLabel('system', choices.accounts)} has full control of this machine.',
                    style: const TextStyle(color: Hawk.warn),
                  ),
                ),
              if (keep > 0)
                Padding(
                  padding: const EdgeInsets.only(top: 12),
                  child: Text(
                    'Shells keep running for ${_minutes(keep)} after you leave. Closing one ends it.',
                    style: const TextStyle(color: Hawk.fg2),
                  ),
                ),
            ],
          ),
        ),
      ),
      actions: [
        HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context)),
        HawkButton('Open', look: Look.primary, onPressed: () => Navigator.pop(context, _choice)),
      ],
    );
  }

  Widget _heading(String text) => Padding(padding: const EdgeInsets.only(top: 14, bottom: 4), child: Label(text));

  Widget _row(String name, bool chosen, ShellChoice choice) => Semantics(
    inMutuallyExclusiveGroup: true,
    checked: chosen,
    child: InkWell(
      onTap: () => _pick(choice),
      child: Container(
        height: Hawk.controlHeight(context),
        padding: const EdgeInsets.symmetric(horizontal: 8),
        color: chosen ? Hawk.raise : null,
        child: Row(
          spacing: 10,
          children: [
            SizedBox.square(dimension: 16, child: chosen ? const Icon(Icons.check, size: 16) : null),
            Expanded(child: Text(name, maxLines: 1, overflow: TextOverflow.ellipsis)),
          ],
        ),
      ),
    ),
  );

  /// "8 hours", "90 minutes".
  static String _minutes(int minutes) {
    final (count, unit) = minutes % 60 == 0 ? (minutes ~/ 60, 'hour') : (minutes, 'minute');
    return '$count $unit${count == 1 ? '' : 's'}';
  }
}
