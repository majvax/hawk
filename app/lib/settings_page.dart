import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'activity.dart';
import 'app_updates.dart';
import 'controls.dart';
import 'format.dart';
import 'kept.dart';
import 'machine_alerts.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'two_factor.dart';
import 'widgets.dart';

/// The account's own settings, as in dashboard/src/pages/Settings.tsx: change
/// them together.
class SettingsPage extends StatefulWidget {
  const SettingsPage({
    super.key,
    required this.client,
    required this.email,
    required this.account,
    required this.onAccountChanged,
    this.onSignOut,
  });

  final Client client;
  final String email;

  /// Null until the relay has told.
  final Account? account;
  final VoidCallback onAccountChanged;

  /// Where the bar above has no room for it.
  final VoidCallback? onSignOut;

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<SettingsPage> {
  /// Changed when other sessions may have been signed out.
  int _sessions = 0;

  void _signedOutOthers() => setState(() => _sessions++);

  @override
  Widget build(BuildContext context) {
    final client = widget.client;
    // All of it is made at once: what's been typed would be lost otherwise when
    // it's scrolled away.
    return SingleChildScrollView(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 10, 14, 10),
            child: Row(
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('Settings', style: Theme.of(context).textTheme.titleLarge),
                      Text(widget.email, style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg3)),
                    ],
                  ),
                ),
                if (widget.onSignOut case final signOut?) HawkButton('Log out', onPressed: signOut),
              ],
            ),
          ),
          const Divider(height: 1),
          const _AccentSection(),
          if (AppUpdates.here) const UpdateSection(),
          Section(
            'Identity key',
            about:
                'Signs your machines, your shares and every view you open. It\'s stored on the relay encrypted with '
                'your password, which never leaves your device.',
            children: [
              const Label('Fingerprint'),
              SelectableText(client.ownFingerprint(), style: Hawk.mono),
              const Prose(
                'Someone sharing a machine with you sees this fingerprint for your account. If they compare it with '
                'you, a relay that swapped your key would be caught.',
              ),
            ],
          ),
          TwoFactor(
            client: client,
            email: widget.email,
            passkeyDomain: widget.account?.passkeyDomain,
            onChanged: () {
              widget.onAccountChanged();
              _signedOutOthers();
            },
          ),
          _SessionsSection(key: ValueKey(_sessions), client: client),
          AlertWaysSection(client: client),
          _NetworksSection(client: client, onChanged: _signedOutOthers),
          _PasswordSection(client: client, email: widget.email, onChanged: _signedOutOthers),
          Section(
            'Activity',
            about:
                'Sign-ins and changes to this account, what you did on any machine, and everything anyone did on the '
                'machines you own.',
            children: [ActivityList(client: client)],
          ),
        ],
      ),
    );
  }
}

class _AccentSection extends StatefulWidget {
  const _AccentSection();

  @override
  State<_AccentSection> createState() => _AccentSectionState();
}

class _AccentSectionState extends State<_AccentSection> {
  late final _hex = TextEditingController(text: _text(Hawk.accent));

  static String _text(Color color) => '#${(color.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';

  @override
  void dispose() {
    _hex.dispose();
    super.dispose();
  }

  void _choose(Color color) {
    setState(() => kept.accent = Hawk.look.value = color);
    if (_hex.text.toLowerCase() != _text(color)) _hex.text = _text(color);
  }

  void _typed(String text) {
    if (RegExp(r'^#[0-9a-fA-F]{6}$').hasMatch(text)) {
      _choose(Color(0xFF000000 | int.parse(text.substring(1), radix: 16)));
    }
  }

  @override
  Widget build(BuildContext context) => Section(
    'Accent color',
    about: 'Marks live sessions, captured input and the connect button. Saved on this device only.',
    children: [
      Wrap(spacing: 8, runSpacing: 8, children: [for (final (color, name) in Hawk.accents) _swatch(color, name)]),
      Row(
        spacing: 10,
        children: [
          SizedBox(
            width: 120,
            child: Entry(controller: _hex, label: 'Another color, in hexadecimal', onChanged: _typed),
          ),
          if (Hawk.accent != Hawk.accents.first.$1)
            HawkButton('Reset to cyan', look: Look.ghost, onPressed: () => _choose(Hawk.accents.first.$1)),
        ],
      ),
      Wrap(
        spacing: 12,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Tag('Live', tone: Hawk.accent, solid: true),
          ExcludeFocus(
            child: HawkButton('Connect', look: Look.accent, onPressed: () {}),
          ),
          Tag('Live', tone: Hawk.accent),
        ],
      ),
    ],
  );

  Widget _swatch(Color color, String name) => Semantics(
    inMutuallyExclusiveGroup: true,
    checked: color == Hawk.accent,
    child: InkWell(
      onTap: () => _choose(color),
      child: Container(
        height: Hawk.controlHeight(context),
        padding: const EdgeInsets.symmetric(horizontal: 10),
        decoration: BoxDecoration(border: Border.all(color: color == Hawk.accent ? Hawk.fg : Hawk.line)),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          spacing: 8,
          children: [
            SizedBox.square(dimension: 12, child: ColoredBox(color: color)),
            Text(name, style: const TextStyle(fontSize: 12)),
          ],
        ),
      ),
    ),
  );
}

/// Who's signed in, which browsers skip the second factor, and whether to tell
/// about new ones. As in dashboard/src/pages/TrustedDevices.tsx and SignIns.tsx.
class _SessionsSection extends StatefulWidget {
  const _SessionsSection({super.key, required this.client});

  final Client client;

  @override
  State<_SessionsSection> createState() => _SessionsSectionState();
}

class _SessionsSectionState extends State<_SessionsSection> with Asking {
  static const _trustedPath = '/api/account/devices';
  static const _alertsPath = '/api/account/sign-in-alerts';

  List<Json>? _sessions;
  List<Json> _trusted = const [];

  /// Null with a relay that doesn't tell.
  bool? _alerts;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    // An older relay has no trusted browsers or alerts.
    Future<Object?> maybe(String path) => client.get(path).catchError((_) => null);
    try {
      final others = (maybe(_trustedPath), maybe(_alertsPath)).wait;
      final sessions = await client.get('/api/sessions');
      final (trusted, alerts) = await others;
      if (!mounted) return;
      setState(() {
        _sessions = (sessions as List? ?? const []).cast();
        _trusted = (trusted as List? ?? const []).cast();
        _alerts = (alerts as Json?)?['enabled'] as bool?;
      });
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  Future<void> _do(String method, String path, [Json? body]) async {
    await sending(method, path, body);
    await _load();
  }

  static String _dates(Json device, List<(String, String)> names) => [
    device['ip'] as String? ?? 'unknown address',
    for (final (key, name) in names) '$name ${formatTime(device[key]! as int)}',
  ].join('  ');

  @override
  Widget build(BuildContext context) {
    final sessions = _sessions;
    final others = sessions?.where((session) => session['current'] != true).length ?? 0;
    return Section(
      'Sessions',
      about: 'Every app and browser signed in to this account. Revoke any you don\'t recognise.',
      children: [
        if (error case final error?) ErrorNote(error),
        if (sessions == null && error == null) const Prose('Loading…'),
        if (sessions != null)
          Rows([
            for (final session in sessions)
              (
                title: describeUserAgent(session['userAgent'] as String?),
                tag: session['current'] == true ? const Tag('This app', tone: Hawk.ok) : null,
                details: _dates(session, const [('createdAt', 'signed in'), ('expiresAt', 'until')]),
                action: session['current'] == true
                    ? null
                    : HawkButton(
                        'Revoke',
                        small: true,
                        onPressed: busy ? null : () => _do('DELETE', '/api/sessions/${session['id']}'),
                      ),
              ),
          ]),
        if (others > 0)
          Align(
            alignment: Alignment.centerLeft,
            child: ConfirmButton(
              'Sign out everywhere else',
              confirm: 'Sign out $others ${others == 1 ? 'session' : 'sessions'}',
              onConfirm: busy ? null : () => _do('POST', '/api/sessions/revoke-others'),
            ),
          ),
        if (_trusted.isNotEmpty) ...[
          const Label('Trusted browsers'),
          const Prose('These sign in without a second factor. Confirming a sensitive action still asks for one.'),
          Rows([
            for (final device in _trusted)
              (
                title: describeUserAgent(device['userAgent'] as String?),
                tag: null,
                details: _dates(device, const [('lastUsedAt', 'last sign-in'), ('expiresAt', 'until')]),
                action: HawkButton(
                  'Forget',
                  small: true,
                  onPressed: busy ? null : () => _do('DELETE', '$_trustedPath/${device['id']}'),
                ),
              ),
          ]),
          Align(
            alignment: Alignment.centerLeft,
            child: ConfirmButton(
              'Forget all',
              confirm: 'Forget ${_trusted.length} ${_trusted.length == 1 ? 'browser' : 'browsers'}',
              onConfirm: busy ? null : () => _do('DELETE', _trustedPath),
            ),
          ),
        ],
        if (_alerts case final alerts?)
          Align(
            alignment: Alignment.centerLeft,
            child: Check(
              'Tell me about sign-ins from somewhere new',
              value: alerts,
              onChanged: busy ? null : (enabled) => _do('PUT', _alertsPath, {'enabled': enabled}),
            ),
          ),
      ],
    );
  }
}

/// As typed: one per line, or separated by commas or spaces. The relay checks
/// what each one is.
List<String> parseNetworks(String text) =>
    {...text.split(RegExp(r'[\s,]+')).where((entry) => entry.isNotEmpty)}.toList();

/// Where the account may be used from. The relay refuses lists that would shut
/// out whoever is saving them.
class _NetworksSection extends StatefulWidget {
  const _NetworksSection({required this.client, required this.onChanged});

  final Client client;
  final VoidCallback onChanged;

  @override
  State<_NetworksSection> createState() => _NetworksSectionState();
}

class _NetworksSectionState extends State<_NetworksSection> with Asking {
  static const _path = '/api/account/networks';

  final _allow = TextEditingController();
  final _deny = TextEditingController();
  bool _loaded = false;
  bool _done = false;
  String? _address;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    for (final field in [_allow, _deny]) {
      field.addListener(() => setState(() => _done = false));
    }
  }

  @override
  void dispose() {
    _allow.dispose();
    _deny.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final networks = await client.get(_path) as Json?;
      if (mounted && networks != null) _show(networks);
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  void _show(Json networks) {
    String lines(String name) => (networks[name] as List? ?? const []).join('\n');
    _allow.text = lines('allow');
    _deny.text = lines('deny');
    setState(() {
      _loaded = true;
      _address = networks['address'] as String?;
    });
  }

  Future<void> _save() async {
    final saved = await doing(
      () => client.send('PUT', _path, {'allow': parseNetworks(_allow.text), 'deny': parseNetworks(_deny.text)}),
    );
    if (saved is! Json || !mounted) return;
    _show(saved);
    setState(() => _done = true);
    widget.onChanged();
  }

  @override
  Widget build(BuildContext context) => Section(
    'Allowed networks',
    about:
        'Limit where this account can be used from. Anywhere else, signing in is refused and open sessions stop '
        'working. Your machines aren\'t affected.',
    children: [
      Field(label: 'Only allow', controller: _allow, hint: 'Anywhere', lines: 3, onSubmitted: _save),
      const Prose('One address or network per line, such as 203.0.113.9 or 2001:db8:12::/48. Empty allows everywhere.'),
      Field(label: 'Never allow', controller: _deny, hint: 'None', lines: 3, onSubmitted: _save),
      const Prose('Wins over the list above.'),
      if (_address case final address?)
        Wrap(
          spacing: 10,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text('Your address now: $address', style: const TextStyle(fontSize: 12, color: Hawk.fg2)),
            if (!parseNetworks(_allow.text).contains(address))
              HawkButton(
                'Add to allowed',
                small: true,
                onPressed: () => _allow.text = [...parseNetworks(_allow.text), address].join('\n'),
              ),
          ],
        ),
      if (error case final error?) ErrorNote(error),
      if (_done) const DoneNote('Saved.'),
      Align(
        alignment: Alignment.centerLeft,
        child: HawkButton(
          busy ? 'Saving…' : 'Save networks',
          look: Look.primary,
          onPressed: busy || !_loaded ? null : _save,
        ),
      ),
    ],
  );
}

class _PasswordSection extends StatefulWidget {
  const _PasswordSection({required this.client, required this.email, required this.onChanged});

  final Client client;
  final String email;
  final VoidCallback onChanged;

  @override
  State<_PasswordSection> createState() => _PasswordSectionState();
}

class _PasswordSectionState extends State<_PasswordSection> with Asking {
  /// As auth::MIN_PASSWORD_LEN: the relay can't tell, it never sees it.

  final _current = TextEditingController();
  final _next = TextEditingController();
  final _again = TextEditingController();
  bool _done = false;

  @override
  Client get client => widget.client;

  @override
  void dispose() {
    for (final field in [_current, _next, _again]) {
      field.dispose();
    }
    super.dispose();
  }

  Future<void> _change() async {
    if (busy) return;
    final wrong = switch ((_next.text, _again.text)) {
      (final next, _) when next.runes.length < shortestPassword =>
        'The new password needs at least $shortestPassword characters.',
      (final next, final again) when next != again => 'The new passwords don\'t match.',
      _ => null,
    };
    setState(() {
      error = wrong;
      _done = false;
    });
    if (wrong != null) return;
    final changed = await doing(() async {
      await client.changePassword(email: widget.email, current: _current.text, next: _next.text);
      return true;
    });
    if (changed != true || !mounted) return;
    for (final field in [_current, _next, _again]) {
      field.clear();
    }
    setState(() => _done = true);
    widget.onChanged();
  }

  @override
  Widget build(BuildContext context) => Section(
    'Password',
    about:
        'Changing it signs out every other session on this account. Your identity key stays the same; it\'s only '
        'encrypted again under the new password.',
    children: [
      AutofillGroup(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 12,
          children: [
            _field('Current password', _current, AutofillHints.password),
            _field('New password, at least $shortestPassword characters', _next, AutofillHints.newPassword),
            _field('New password again', _again, AutofillHints.newPassword, last: true),
          ],
        ),
      ),
      if (error case final error?) ErrorNote(error),
      if (_done) const DoneNote('Password changed. Your other sessions were signed out.'),
      Align(
        alignment: Alignment.centerLeft,
        child: HawkButton(busy ? 'Changing…' : 'Change password', look: Look.primary, onPressed: busy ? null : _change),
      ),
    ],
  );

  Widget _field(String label, TextEditingController controller, String autofill, {bool last = false}) => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: 360),
    child: Field(
      label: label,
      controller: controller,
      secret: true,
      autofill: autofill,
      last: last,
      onSubmitted: _change,
    ),
  );
}
