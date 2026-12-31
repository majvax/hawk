import 'dart:async';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'theme.dart';
import 'widgets.dart';

/// As whom something is done on a machine, as in dashboard/src/accounts.ts:
/// `user` for whoever is signed in there, `account:NAME` for one of its
/// people's, and `system` for the one with full control.
bool isAccount(Object? value) =>
    value == 'user' || value == 'system' || (value is String && value.length > 8 && value.startsWith('account:'));

String accountOf(Object? value) => isAccount(value) ? value! as String : 'user';

/// Of one that's by name.
String? accountName(String account) => account.startsWith('account:') ? account.substring('account:'.length) : null;

/// One the machine offers. Without a name, nobody is signed in there.
typedef Offered = ({String id, String? name});

List<Offered> parseOffered(Object? value) => [
  if (value is List<Object?>)
    for (final one in value)
      if (one case {'id': final String id} when isAccount(id))
        (id: id, name: one['name'] is String ? one['name']! as String : null),
];

String accountLabel(String account, List<Offered> offered) {
  final name = offered.where((one) => one.id == account).firstOrNull?.name;
  if (account == 'user') return name == null ? 'Signed-in user' : 'Signed-in user ($name)';
  return name ?? accountName(account) ?? 'SYSTEM';
}

/// The account with full control where such a script runs.
String systemName(String language) => language == 'shell' ? 'root' : 'SYSTEM';

/// Goes after what's done: nothing for the signed-in user, which is the usual.
String asWhom(String account, String language) =>
    account == 'user' ? '' : ' as ${accountName(account) ?? systemName(language)}';

/// To an account with its password: gives back what to ask for it as from then
/// on, or throws what's wrong.
typedef SignIn = Future<String> Function(String account, String password);

/// What a machine says is wrong, as a sentence.
String sentence(String problem) => '${problem.substring(0, 1).toUpperCase()}${problem.substring(1)}.';

/// Those that wait for the machine's answer, as in dashboard/src/signIn.ts.
class SignIns {
  SignIns(this._send);

  final void Function(String id, String account, String password) _send;
  final _waiting = <String, Completer<String>>{};
  static final _random = Random.secure();

  Future<String> ask(String account, String password) {
    final id = [for (var i = 0; i < 16; i++) _random.nextInt(256).toRadixString(16).padLeft(2, '0')].join();
    final answer = _waiting[id] = Completer<String>();
    _send(id, account, password);
    return answer.future;
  }

  void answer({required String id, required String account, String? problem}) {
    final asked = _waiting.remove(id);
    problem == null ? asked?.complete(account) : asked?.completeError(problem);
  }

  /// The view dropped, and what the machine took with it.
  void drop() {
    for (final asked in _waiting.values) {
      asked.completeError('the connection to the machine dropped');
    }
    _waiting.clear();
  }
}

/// The name and password of one of the computer's accounts.
class SignInEntry extends StatefulWidget {
  const SignInEntry({
    super.key,
    required this.onSignIn,
    required this.onDone,
    this.name = '',
    this.button = 'Sign in',
    this.enabled = true,
  });

  final SignIn onSignIn;

  /// With the account, once that was right.
  final ValueChanged<String> onDone;
  final String name, button;
  final bool enabled;

  @override
  State<SignInEntry> createState() => _SignInEntryState();
}

class _SignInEntryState extends State<SignInEntry> {
  late final _name = TextEditingController(text: widget.name);
  final _password = TextEditingController();
  bool _busy = false;
  String? _problem;

  @override
  void dispose() {
    _name.dispose();
    _password.dispose();
    super.dispose();
  }

  bool get _ready => widget.enabled && !_busy && _name.text.trim().isNotEmpty && _password.text.isNotEmpty;

  Future<void> _submit() async {
    if (!_ready) return;
    final (account, password) = ('account:${_name.text.trim()}', _password.text);
    _password.clear();
    setState(() {
      _busy = true;
      _problem = null;
    });
    try {
      final known = await widget.onSignIn(account, password);
      if (!mounted) return;
      setState(() => _busy = false);
      widget.onDone(known);
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _problem = sentence('$error');
      });
    }
  }

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: 360),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 8,
      children: [
        Entry(controller: _name, label: 'Account', hint: r'kim, or CORP\kim', enabled: !_busy),
        Entry(
          controller: _password,
          label: 'Its password',
          hint: 'Its password',
          secret: true,
          enabled: !_busy,
          onSubmitted: (_) => unawaited(_submit()),
        ),
        ListenableBuilder(
          listenable: Listenable.merge([_name, _password]),
          builder: (context, _) =>
              HawkButton(_busy ? 'Checking…' : widget.button, onPressed: _ready ? () => unawaited(_submit()) : null),
        ),
        if (_problem case final problem?) Text(problem, style: const TextStyle(color: Hawk.warn, height: 1.5)),
      ],
    ),
  );
}

/// As which of the computer's accounts: one of those offered, or typed.
class AccountPicker extends StatefulWidget {
  const AccountPicker({
    super.key,
    required this.label,
    required this.value,
    required this.offered,
    required this.any,
    required this.onChanged,
    this.onSignIn,
    this.signInButton = 'Sign in',
  });

  final String label, value;
  final List<Offered> offered;

  /// One that isn't offered may be named.
  final bool any;
  final ValueChanged<String>? onChanged;

  /// One that isn't offered may be named, with its password.
  final SignIn? onSignIn;
  final String signInButton;

  @override
  State<AccountPicker> createState() => _AccountPickerState();
}

class _AccountPickerState extends State<AccountPicker> {
  static const _other = 'other', _withPassword = 'password';

  final _typed = TextEditingController();
  bool _typing = false, _signingIn = false;

  @override
  void dispose() {
    _typed.dispose();
    super.dispose();
  }

  void _settle() {
    final name = _typed.text.trim();
    setState(() => _typing = false);
    if (name.isNotEmpty) widget.onChanged?.call('account:$name');
  }

  @override
  Widget build(BuildContext context) {
    final AccountPicker(:label, :value, :offered, :any, :onChanged, :onSignIn) = widget;
    final signingIn = _signingIn && onSignIn != null;
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        Select<String>(
          label: label,
          options: [
            for (final one in offered) (one.id, accountLabel(one.id, offered)),
            if (!offered.any((one) => one.id == value)) (value, accountLabel(value, offered)),
            if (any) (_other, 'Another account…'),
            if (onSignIn != null) (_withPassword, 'Another account, with its password…'),
          ],
          value: _typing
              ? _other
              : signingIn
              ? _withPassword
              : value,
          onChanged: onChanged == null
              ? null
              : (account) {
                  _typed.clear();
                  setState(() {
                    _typing = account == _other;
                    _signingIn = account == _withPassword;
                  });
                  if (!_typing && !_signingIn) onChanged(account);
                },
        ),
        if (_typing) AccountEntry(controller: _typed, button: 'Use', onDone: _settle),
        if (signingIn)
          SignInEntry(
            name: accountName(value) ?? '',
            button: widget.signInButton,
            enabled: onChanged != null,
            onSignIn: onSignIn,
            onDone: (account) {
              setState(() => _signingIn = false);
              onChanged?.call(account);
            },
          ),
      ],
    );
  }
}

/// The name of one of the computer's accounts.
class AccountEntry extends StatelessWidget {
  const AccountEntry({super.key, required this.controller, required this.button, required this.onDone});

  final TextEditingController controller;
  final String button;
  final VoidCallback onDone;

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    spacing: 8,
    children: [
      Flexible(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 240),
          child: Entry(
            controller: controller,
            label: 'Another of the computer\'s accounts',
            hint: r'Another: kim, or CORP\kim',
            onSubmitted: (_) => onDone(),
          ),
        ),
      ),
      ListenableBuilder(
        listenable: controller,
        builder: (context, _) =>
            HawkButton(button, small: true, onPressed: controller.text.trim().isEmpty ? null : onDone),
      ),
    ],
  );
}
