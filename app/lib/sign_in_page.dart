import 'package:material_ui/material_ui.dart';

import 'machines_page.dart';
import 'main.dart';
import 'src/rust/api.dart';

/// Relay, email and password, then a code if the account wants one. Nothing
/// is kept: a prototype has no keychain yet.
class SignInPage extends StatefulWidget {
  const SignInPage({super.key, this.message});

  /// Why the app is back here.
  final String? message;

  @override
  State<SignInPage> createState() => _SignInPageState();
}

class _SignInPageState extends State<SignInPage> {
  final _relay = TextEditingController();
  final _pin = TextEditingController();
  final _email = TextEditingController();
  final _password = TextEditingController();
  final _code = TextEditingController();
  Client? _waitingForCode;
  bool _busy = false;
  late String? _message = widget.message;

  @override
  void dispose() {
    for (final field in [_relay, _pin, _email, _password, _code]) {
      field.dispose();
    }
    super.dispose();
  }

  Future<void> _submit() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _message = null;
    });
    try {
      final waiting = _waitingForCode;
      if (waiting != null) {
        await waiting.enterCode(code: _code.text.trim());
        _enter(waiting);
        return;
      }
      final pin = _pin.text.trim();
      final client = Client.create(relay: _relay.text, pin: pin.isEmpty ? null : pin);
      if (!client.isEncrypted() && !await _acceptsNoEncryption()) return;
      final needsCode = await client.logIn(email: _email.text, password: _password.text);
      if (needsCode) {
        setState(() => _waitingForCode = client);
      } else {
        _enter(client);
      }
    } catch (error) {
      if (mounted) setState(() => _message = describe(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<bool> _acceptsNoEncryption() async {
    final accepted = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('This relay isn\'t encrypted'),
        content: const Text('Anyone on the way to it can take over your session. Only go on for a test relay.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, true), child: const Text('Go on')),
        ],
      ),
    );
    return accepted ?? false;
  }

  void _enter(Client client) {
    if (!mounted) return;
    Navigator.pushReplacement(context, MaterialPageRoute<void>(builder: (_) => MachinesPage(client: client)));
  }

  @override
  Widget build(BuildContext context) {
    final code = _waitingForCode != null;
    return Scaffold(
      appBar: AppBar(title: const Text('Hawk')),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: ListView(
            shrinkWrap: true,
            padding: const EdgeInsets.all(24),
            children: [
              if (code)
                _field(_code, 'Code from your authenticator app', autofocus: true)
              else ...[
                _field(_relay, 'Relay', hint: 'relay.example.com', keyboard: TextInputType.url),
                _field(_pin, 'Relay\'s pin (only if self-signed)'),
                _field(_email, 'Email', keyboard: TextInputType.emailAddress),
                _field(_password, 'Password', secret: true),
              ],
              if (_message != null)
                Padding(
                  padding: const EdgeInsets.only(bottom: 16),
                  child: Text(_message!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
                ),
              FilledButton(onPressed: _busy ? null : _submit, child: Text(_busy ? 'Signing in…' : 'Sign in')),
              if (code)
                TextButton(
                  onPressed: _busy ? null : () => setState(() => _waitingForCode = null),
                  child: const Text('Back'),
                ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _field(
    TextEditingController controller,
    String label, {
    String? hint,
    TextInputType? keyboard,
    bool secret = false,
    bool autofocus = false,
  }) {
    return Padding(
      // The code's field takes the place of the relay's: without a key it
      // would be the same one to Flutter, which only focuses a new one.
      key: ObjectKey(controller),
      padding: const EdgeInsets.only(bottom: 16),
      child: TextField(
        controller: controller,
        autofocus: autofocus,
        autocorrect: false,
        enableSuggestions: false,
        obscureText: secret,
        keyboardType: keyboard,
        decoration: InputDecoration(labelText: label, hintText: hint, border: const OutlineInputBorder()),
        onSubmitted: (_) => _submit(),
      ),
    );
  }
}
