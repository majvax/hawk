import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'app_updates.dart';
import 'joining.dart';
import 'kept.dart';
import 'machines_page.dart';
import 'main.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// [invite] asks for the link, [account] for who'll use it; [made] says what
/// a new account still waits for.
enum _Step { logIn, code, invite, account, made }

/// Relay, email and password, then a code if the account wants one. Or an
/// invite link, then the account to make with it, or one without a link where
/// people can join. The password isn't kept,
/// only what it unlocks (kept.dart).
class SignInPage extends StatefulWidget {
  const SignInPage({super.key, this.message, this.create = Client.create});

  final Client Function({required String relay, String? pin}) create;

  /// Why the app is back here.
  final String? message;

  @override
  State<SignInPage> createState() => _SignInPageState();
}

class _SignInPageState extends State<SignInPage> {
  final _relay = TextEditingController(text: kept.relay);
  final _pin = TextEditingController(text: kept.pin);
  final _email = TextEditingController(text: kept.email);
  final _password = TextEditingController();
  final _again = TextEditingController();
  final _code = TextEditingController();
  final _invite = TextEditingController();
  final _note = TextEditingController();
  _Step _step = _Step.logIn;

  /// Whose relay is waiting for the step's answer.
  Client? _waiting;

  /// The invite is for the relay's first account.
  bool _admin = false;

  /// The only address the invite works for.
  String? _theirs;

  /// Making an account with an invite, or without one.
  bool _invited = true;

  /// Somebody has to approve the account.
  bool _asks = false;
  Waits? _waits;

  /// What those who run the relay will see.
  OperatorsSee? _sees;
  bool _busy = false;
  late String? _message = widget.message;

  @override
  void dispose() {
    for (final field in [_relay, _pin, _email, _password, _again, _code, _invite, _note]) {
      field.dispose();
    }
    super.dispose();
  }

  Future<void> _submit() => _try(
    () => switch (_step) {
      _Step.logIn => _logIn(),
      _Step.code => _enterCode(_waiting!),
      _Step.invite => _checkInvite(),
      _Step.account => _signUp(_waiting!),
      _Step.made => Future.sync(() => _go(_Step.logIn)),
    },
  );

  Future<void> _try(Future<void> Function() act) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _message = null;
    });
    try {
      await act();
    } catch (error) {
      if (mounted) setState(() => _message = describe(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _logIn() async {
    final client = await _connect(_relay.text);
    if (client == null) return;
    if (await client.logIn(email: _email.text, password: _password.text)) {
      _go(_Step.code, client);
    } else {
      _enter(client);
    }
  }

  Future<void> _enterCode(Client client) async {
    await client.enterCode(code: _code.text.trim());
    _enter(client);
  }

  Future<void> _checkInvite() async {
    // An invite link starts with its relay's address.
    final client = await _connect(_invite.text);
    if (client == null) return;
    final Invite(:grantsAdmin, :email) = await client.checkInvite(link: _invite.text);
    _admin = grantsAdmin;
    _theirs = email;
    if (email != null) _email.text = email;
    _sees = (await client.joining()).operators;
    _invited = true;
    _asks = false;
    _go(_Step.account, client);
  }

  Future<void> _join() async {
    if (_relay.text.trim().isEmpty) throw 'enter the relay\'s address first';
    final client = await _connect(_relay.text);
    if (client == null) return;
    final Joining(:who, :operators) = await client.joining();
    if (who == WhoCanJoin.invited) {
      throw 'accounts on this relay are by invitation only: ask whoever runs it for an invite link';
    }
    _admin = false;
    _theirs = null;
    _invited = false;
    _asks = who == WhoCanJoin.approved;
    _sees = operators;
    _go(_Step.account, client);
  }

  Future<void> _signUp(Client client) async {
    if (_password.text.runes.length < shortestPassword) {
      throw 'the password needs at least $shortestPassword characters';
    }
    if (_password.text != _again.text) throw 'the two passwords aren\'t the same';
    final waits = await client.signUp(
      link: _invited ? _invite.text : null,
      email: _email.text,
      password: _password.text,
      note: _asks ? _note.text : null,
    );
    if (waits == null) return _enter(client);
    // Where they'll sign in, once they can.
    _relay.text = client.relay();
    _waits = waits;
    _go(_Step.made);
  }

  /// Null if it isn't encrypted and they'd rather not.
  Future<Client?> _connect(String relay) async {
    final pin = _pin.text.trim();
    final client = widget.create(relay: relay, pin: pin.isEmpty ? null : pin);
    return client.isEncrypted() || await _acceptsNoEncryption() ? client : null;
  }

  void _go(_Step step, [Client? client]) {
    if (!mounted) return;
    setState(() {
      _step = step;
      _waiting = client;
      _message = null;
    });
  }

  Future<bool> _acceptsNoEncryption() async {
    final accepted = await ask<bool>(
      context,
      title: 'This relay isn\'t encrypted',
      body: const Text('Anyone on the way to it can take over your session. Only go on for a test relay.'),
      actions: [
        HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context, false)),
        HawkButton('Go on', onPressed: () => Navigator.pop(context, true)),
      ],
    );
    return accepted ?? false;
  }

  void _enter(Client client) {
    if (!mounted) return;
    TextInput.finishAutofillContext();
    final account = _email.text.trim();
    // Before the machines page runs the client, which takes its session.
    final keeping = kept.signedIn(client, pin: _pin.text.trim(), email: account);
    final messages = ScaffoldMessenger.of(context);
    unawaited(
      keeping.catchError((Object error) {
        messages.showSnackBar(SnackBar(content: Text('You\'ll have to sign in again next time: ${describe(error)}.')));
      }),
    );
    final page = MachinesPage(client: client, account: account);
    Navigator.pushReplacement(context, MaterialPageRoute<void>(builder: (_) => page));
  }

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      body: ListenableBuilder(
        listenable: updates,
        builder: (context, _) => Column(
          children: [
            if (updates.told) const SafeArea(bottom: false, child: UpdateNotice()),
            Expanded(
              // Below that, nothing is under a phone's status bar any more.
              child: MediaQuery.removePadding(
                context: context,
                removeTop: updates.told,
                child: LayoutBuilder(
                  builder: (context, constraints) => constraints.maxWidth >= Hawk.wide ? _sideBySide() : _stacked(),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _sideBySide() => Row(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      const Expanded(
        flex: 23,
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          spacing: 36,
          children: [Logo(size: 280), Wordmark(size: 34, spacing: 0.42)],
        ),
      ),
      Expanded(
        flex: 20,
        child: DecoratedBox(
          decoration: const BoxDecoration(
            color: Hawk.rail,
            border: Border(left: Hawk.hairline),
          ),
          child: Center(
            child: SingleChildScrollView(padding: const EdgeInsets.all(32), child: _panel()),
          ),
        ),
      ),
    ],
  );

  Widget _stacked() => ColoredBox(
    color: Hawk.rail,
    child: ListView(
      padding: EdgeInsets.zero,
      children: [
        const DecoratedBox(
          decoration: BoxDecoration(
            color: Hawk.base,
            border: Border(bottom: Hawk.hairline),
          ),
          child: SafeArea(
            bottom: false,
            child: Padding(
              padding: EdgeInsets.symmetric(vertical: 32),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.center,
                spacing: 18,
                children: [Logo(size: 64), Wordmark(size: 22)],
              ),
            ),
          ),
        ),
        SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 32),
            child: Center(child: _panel()),
          ),
        ),
      ],
    ),
  );

  Widget _panel() {
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 360),
      child: Container(
        padding: const EdgeInsets.fromLTRB(24, 28, 24, 22),
        decoration: BoxDecoration(
          color: Hawk.base,
          border: Border.all(color: Hawk.line),
        ),
        child: AutofillGroup(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: 16,
            children: [
              Container(
                padding: const EdgeInsets.only(bottom: 14),
                decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
                child: Text(_title, style: Theme.of(context).textTheme.titleLarge),
              ),
              ...switch (_step) {
                _Step.logIn => _logInFields(),
                _Step.code => [
                  _field(
                    _code,
                    'Code from your authenticator app',
                    keyboard: TextInputType.number,
                    autofill: AutofillHints.oneTimeCode,
                    autofocus: true,
                    last: true,
                  ),
                ],
                _Step.invite => [
                  _field(
                    _invite,
                    'Invite link',
                    hint: 'https://relay.example.com/invite/…',
                    keyboard: TextInputType.url,
                    autofocus: true,
                  ),
                  _field(_pin, 'Relay pin', hint: 'only if it\'s self-signed', last: true),
                ],
                _Step.account => _accountFields(),
                _Step.made => [for (final sentence in whatNext(_waits!, _email.text.trim())) Text(sentence)],
              },
              if (_message != null) ErrorNote(_message!),
              HawkButton(_action, look: Look.primary, onPressed: _busy ? null : _submit),
              if (_step == _Step.logIn) ...[
                HawkButton('I have an invite', look: Look.ghost, onPressed: _busy ? null : () => _go(_Step.invite)),
                HawkButton('Join without one', look: Look.ghost, onPressed: _busy ? null : () => _try(_join)),
                Container(
                  padding: const EdgeInsets.only(top: 12),
                  decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
                  child: Text(
                    'Some relays let people join without an invite: enter its address first. Your password never leaves this device: it unlocks the key '
                    'your screen is encrypted with.',
                    style: Theme.of(context).textTheme.bodySmall,
                  ),
                ),
              ] else if (_step != _Step.made)
                HawkButton(
                  'Back',
                  look: Look.ghost,
                  onPressed: _busy ? null : () => _go(_step == _Step.account && _invited ? _Step.invite : _Step.logIn),
                ),
            ],
          ),
        ),
      ),
    );
  }

  String get _title => switch (_step) {
    _Step.logIn => 'Sign in',
    _Step.code => 'Confirm it\'s you',
    _Step.invite => 'Use an invite',
    _Step.account when _asks => 'Ask for an account',
    _Step.account => _admin ? 'Create the admin account' : 'Create your account',
    _Step.made => _waits!.confirm ? 'Check your email' : 'Your request is sent',
  };

  String get _action => switch (_step) {
    _Step.logIn || _Step.code => _busy ? 'Unlocking…' : 'Log in',
    _Step.invite => _busy ? 'Checking…' : 'Continue',
    _Step.account when _asks => _busy ? 'Asking…' : 'Ask for it',
    _Step.account => _busy ? 'Creating account…' : 'Create account',
    _Step.made => 'Go to sign in',
  };

  List<Widget> _logInFields() => [
    _field(
      _relay,
      'Relay address',
      hint: 'relay.example.com',
      keyboard: TextInputType.url,
      // On a phone, the keyboard would come up over the page.
      autofocus: !Hawk.isTouch(context) && kept.email.isEmpty,
    ),
    _field(_pin, 'Relay pin', hint: 'only if it\'s self-signed'),
    _field(_email, 'Email', keyboard: TextInputType.emailAddress, autofill: AutofillHints.username),
    _field(
      _password,
      'Password',
      autofill: AutofillHints.password,
      secret: true,
      last: true,
      autofocus: !Hawk.isTouch(context) && kept.email.isNotEmpty,
    ),
  ];

  List<Widget> _accountFields() => [
    Text(
      '${_admin ? 'This account will manage ${_waiting!.relay()} and invite others.' : 'On ${_waiting!.relay()}.'} '
      '${_asks ? 'Whoever runs it has to approve your account before you can sign in. ' : ''}'
      'Nobody can recover a forgotten password: it unlocks the key your screen is encrypted with.',
      style: Theme.of(context).textTheme.bodySmall,
    ),
    if (_theirs case final email?)
      Text('The invite is for $email.')
    else
      _field(
        _email,
        'Email',
        keyboard: TextInputType.emailAddress,
        autofill: AutofillHints.newUsername,
        autofocus: true,
      ),
    _field(
      _password,
      'Password, at least $shortestPassword characters',
      autofocus: _theirs != null,
      autofill: AutofillHints.newPassword,
      secret: true,
    ),
    _field(_again, 'Password again', autofill: AutofillHints.newPassword, secret: true, last: !_asks),
    if (_asks) _field(_note, 'Who you are, for whoever approves it', hint: 'optional: Kim, from work', last: true),
    if (_sees case final sees? when !_admin) OperatorsSeeNote(sees),
  ];

  Widget _field(
    TextEditingController controller,
    String label, {
    String? hint,
    TextInputType? keyboard,
    String? autofill,
    bool secret = false,
    bool autofocus = false,
    bool last = false,
  }) => Field(
    // The code's field takes the place of the relay's: without a key it
    // would be the same one to Flutter, which only focuses a new one.
    key: ObjectKey(controller),
    label: label,
    controller: controller,
    onSubmitted: _submit,
    hint: hint,
    keyboard: keyboard,
    autofill: autofill,
    secret: secret,
    autofocus: autofocus,
    last: last,
  );
}
