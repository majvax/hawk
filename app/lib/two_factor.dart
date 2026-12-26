import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:qr/qr.dart';

import 'account.dart';
import 'controls.dart';
import 'enrollment.dart';
import 'format.dart';
import 'local_files.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// Second factors, as in dashboard/src/pages/TwoFactor.tsx. A passkey is a
/// browser's to make: they're only listed here.
class TwoFactor extends StatefulWidget {
  const TwoFactor({super.key, required this.client, required this.email, this.passkeyDomain, required this.onChanged});

  final Client client;
  final String email;
  final String? passkeyDomain;
  final VoidCallback onChanged;

  @override
  State<TwoFactor> createState() => _TwoFactorState();
}

class _TwoFactorState extends State<TwoFactor> with Asking {
  static const _path = '/api/account/mfa';

  Json? _view;
  bool _adding = false;
  List<String>? _codes;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final view = await client.get(_path) as Json?;
      if (mounted) setState(() => _view = view);
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  Future<void> _remove(int id) async {
    if (await sending('DELETE', '$_path/$id')) widget.onChanged();
    await _load();
  }

  Future<void> _renewCodes() async {
    final answer = await doing(() => client.send('POST', '$_path/recovery-codes')) as Json?;
    if (answer != null && mounted) setState(() => _codes = (answer['recoveryCodes']! as List).cast());
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    final factors = (_view?['factors'] as List? ?? const []).cast<Json>();
    final required = _view?['required'] == true;
    final left = _view?['recoveryCodesLeft'] as int? ?? 0;
    return Section(
      'Two-factor authentication',
      about:
          'A code from an app on your phone, or a passkey, on top of your password: to sign in, and to confirm what '
          'matters, such as sharing a machine, controlling it or opening a shell. Adding or removing one signs out '
          'every other session.',
      children: [
        if (error case final error?) ErrorNote(error),
        if (_codes case final codes?) RecoveryCodes(codes, client: client, onDone: () => setState(() => _codes = null)),
        if (_view != null && factors.isEmpty && !_adding)
          Prose('Not set up. ${required ? 'This server requires it.' : 'Anyone with your password can sign in.'}'),
        if (factors.isNotEmpty)
          Rows([
            for (final factor in factors)
              (
                title: factor['label']! as String,
                tag: Tag(factor['kind'] == 'passkey' ? 'Passkey' : 'Authenticator app'),
                details: [
                  'added ${formatTime(factor['createdAt']! as int)}',
                  switch (factor['lastUsedAt']) {
                    final int at => 'last used ${formatTime(at)}',
                    _ => 'never used',
                  },
                ].join('  '),
                action: required && factors.length == 1
                    ? null
                    : ConfirmButton(
                        'Remove',
                        confirm: 'Remove it',
                        small: true,
                        onConfirm: busy ? null : () => _remove(factor['id']! as int),
                      ),
              ),
          ]),
        if (_adding)
          AddAuthenticator(
            client: client,
            email: widget.email,
            first: factors.isEmpty,
            onAdded: (codes) {
              setState(() {
                _adding = false;
                _codes = codes ?? _codes;
              });
              widget.onChanged();
              unawaited(_load());
            },
            onCancel: () => setState(() => _adding = false),
          )
        else if (_view != null)
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              HawkButton(
                factors.isEmpty ? 'Set up an authenticator app' : 'Add an authenticator app',
                look: Look.primary,
                onPressed: () => setState(() => _adding = true),
              ),
              if (factors.isNotEmpty)
                ConfirmButton(
                  'New recovery codes',
                  confirm: 'Replace every code',
                  onConfirm: busy ? null : _renewCodes,
                ),
            ],
          ),
        if (factors.isNotEmpty)
          Prose(
            '$left unused recovery ${left == 1 ? 'code' : 'codes'} left.'
            '${left <= 3 ? ' Make new ones before you run out.' : ''}',
          ),
        if (widget.passkeyDomain case final domain?)
          Prose('Passkeys can\'t be made or used here. To add one, open the dashboard in a browser at $domain.'),
      ],
    );
  }
}

/// A new key for an authenticator app, proved with a code. The first factor is
/// confirmed with the password, later ones with a code.
class AddAuthenticator extends StatefulWidget {
  const AddAuthenticator({
    super.key,
    required this.client,
    required this.email,
    required this.first,
    required this.onAdded,
    this.onCancel,
  });

  final Client client;
  final String email;
  final bool first;

  /// With recovery codes, for the first.
  final ValueChanged<List<String>?> onAdded;
  final VoidCallback? onCancel;

  @override
  State<AddAuthenticator> createState() => _AddAuthenticatorState();
}

class _AddAuthenticatorState extends State<AddAuthenticator> with Asking {
  final _name = TextEditingController(text: 'Authenticator app');
  final _code = TextEditingController();
  final _password = TextEditingController();
  ({String secret, String uri})? _key;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_make());
  }

  @override
  void dispose() {
    for (final field in [_name, _code, _password]) {
      field.dispose();
    }
    super.dispose();
  }

  Future<void> _make() async {
    try {
      final key = await client.send('POST', '/api/account/mfa/totp/setup') as Json;
      if (mounted) setState(() => _key = (secret: key['secret']! as String, uri: key['uri']! as String));
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  Future<void> _submit() async {
    if (busy) return;
    final answer = await doing(
      () async => await client.send('POST', '/api/account/mfa/totp', {
        'secret': _key!.secret,
        'code': _code.text.trim(),
        'label': _name.text.trim(),
        if (widget.first) 'password': await client.authKey(email: widget.email, password: _password.text),
      }),
    );
    if (answer is Json && mounted) widget.onAdded((answer['recoveryCodes'] as List?)?.cast());
  }

  @override
  Widget build(BuildContext context) => Panel(
    children: [
      if (_key case final key?) ...[
        const Prose(
          'Scan this with an authenticator app on another device (Aegis, 2FAS, Google Authenticator, 1Password…), or '
          'copy the key into one on this device.',
        ),
        QrPicture(key.uri),
        Copyable(key.secret.replaceAllMapped(RegExp('.{4}(?!\$)'), (four) => '${four[0]} '), name: 'key'),
        _field('Name, to tell your authenticators apart', _name),
        _field('The six digits it shows now', _code, keyboard: TextInputType.number, last: !widget.first),
        if (widget.first)
          _field('Your account\'s password', _password, secret: true, autofill: AutofillHints.password, last: true),
      ] else if (error == null)
        const Prose('Making a key…'),
      if (error case final error?) ErrorNote(error),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          HawkButton(
            busy ? 'Checking…' : 'Turn on',
            look: Look.primary,
            onPressed: busy || _key == null ? null : _submit,
          ),
          if (widget.onCancel case final cancel?) HawkButton('Cancel', look: Look.ghost, onPressed: cancel),
        ],
      ),
    ],
  );

  Widget _field(
    String label,
    TextEditingController controller, {
    TextInputType? keyboard,
    String? autofill,
    bool secret = false,
    bool last = false,
  }) => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: 360),
    child: Field(
      label: label,
      controller: controller,
      keyboard: keyboard,
      autofill: autofill,
      secret: secret,
      last: last,
      onSubmitted: _submit,
    ),
  );
}

/// Shown once, right after they're made: the relay keeps only their hashes.
class RecoveryCodes extends StatefulWidget {
  const RecoveryCodes(this.codes, {super.key, required this.client, required this.onDone});

  final List<String> codes;
  final Client client;
  final VoidCallback onDone;

  @override
  State<RecoveryCodes> createState() => _RecoveryCodesState();
}

class _RecoveryCodesState extends State<RecoveryCodes> with Asking {
  bool _saved = false;

  @override
  void initState() {
    super.initState();
    // They take the place of something taller, and must not be missed.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) unawaited(Scrollable.ensureVisible(context, alignment: 0.1));
    });
  }

  @override
  Client get client => widget.client;

  Future<void> _save() async {
    final host = relayHost(client);
    final name = 'hawk-recovery-codes-${host.replaceAll(RegExp('[^A-Za-z0-9.-]+'), '-')}.txt';
    final text = 'Hawk recovery codes for $host\n\n${widget.codes.join('\n')}\n';
    final saved = await doing(() => saveText(client, name, text));
    if (mounted && saved == true) setState(() => _saved = true);
  }

  @override
  Widget build(BuildContext context) => Panel(
    children: [
      const Tag('Save these now', tone: Hawk.warn),
      const Prose('Each one signs you in once if you lose your phone. They won\'t be shown again.'),
      Copyable(widget.codes.join('\n'), name: 'recovery codes'),
      if (error case final error?) ErrorNote(error),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          HawkButton('Save to a file', onPressed: busy ? null : _save),
          HawkButton('I\'ve saved them', look: Look.primary, onPressed: widget.onDone),
          if (_saved) const Tag('Saved', tone: Hawk.ok),
        ],
      ),
    ],
  );
}

/// In place of everything else while the relay's admin requires a second
/// factor that this account doesn't have.
class RequiredTwoFactor extends StatefulWidget {
  const RequiredTwoFactor({super.key, required this.client, required this.email, required this.onDone});

  final Client client;
  final String email;
  final VoidCallback onDone;

  @override
  State<RequiredTwoFactor> createState() => _RequiredTwoFactorState();
}

class _RequiredTwoFactorState extends State<RequiredTwoFactor> {
  List<String>? _codes;

  @override
  Widget build(BuildContext context) => ListView(
    padding: const EdgeInsets.all(14),
    children: [
      Text('Set up two-factor authentication', style: Theme.of(context).textTheme.titleLarge),
      const SizedBox(height: 8),
      const Prose('This server requires a code from an authenticator app on top of your password.'),
      const SizedBox(height: 14),
      if (_codes case final codes?)
        RecoveryCodes(codes, client: widget.client, onDone: widget.onDone)
      else
        AddAuthenticator(
          client: widget.client,
          email: widget.email,
          first: true,
          onAdded: (codes) => codes == null ? widget.onDone() : setState(() => _codes = codes),
        ),
    ],
  );
}

/// Something to go through, set apart from the page around it.
class Panel extends StatelessWidget {
  const Panel({super.key, required this.children});

  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.all(14),
    decoration: BoxDecoration(
      color: Hawk.rail,
      border: Border.all(color: Hawk.lineStrong),
    ),
    child: Column(crossAxisAlignment: CrossAxisAlignment.start, spacing: 12, children: children),
  );
}

class QrPicture extends StatelessWidget {
  const QrPicture(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) => Semantics(
    image: true,
    label: 'QR code for your authenticator app',
    child: CustomPaint(size: const Size.square(184), painter: _QrPainter(text)),
  );
}

class _QrPainter extends CustomPainter {
  _QrPainter(this.text);

  final String text;

  @override
  void paint(Canvas canvas, Size size) {
    const margin = 4;
    final code = QrImage(QrCode(payload: QrPayload.fromString(text), errorCorrectLevel: QrErrorCorrectLevel.medium));
    final cell = size.width / (code.moduleCount + margin * 2);
    final (light, dark) = (Paint()..color = Colors.white, Paint()..color = Colors.black);
    canvas.drawRect(Offset.zero & size, light);
    for (var row = 0; row < code.moduleCount; row++) {
      for (var column = 0; column < code.moduleCount; column++) {
        if (!code.isDark(row, column)) continue;
        // A little over the edge, or hairlines show between them.
        canvas.drawRect(Rect.fromLTWH((column + margin) * cell, (row + margin) * cell, cell + 0.3, cell + 0.3), dark);
      }
    }
  }

  @override
  bool shouldRepaint(_QrPainter before) => before.text != text;
}
