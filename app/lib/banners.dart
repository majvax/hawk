import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'format.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'widgets.dart';

/// What the account's owner should see to, whatever they came for: a sign-in
/// from somewhere new (as in dashboard/src/pages/SignIns.tsx), and an address
/// to confirm.
class Banners extends StatefulWidget {
  const Banners({super.key, required this.client, required this.account, required this.onSettings});

  final Client client;
  final Account? account;
  final VoidCallback onSettings;

  @override
  State<Banners> createState() => _BannersState();
}

class _BannersState extends State<Banners> with Asking {
  static const _path = '/api/account/sign-in-alerts';

  late final AppLifecycleListener _lifecycle;
  late final Timer _timer;
  Json? _alert;
  bool _signedOut = false;
  bool _sentAgain = false;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_look());
    _lifecycle = AppLifecycleListener(onResume: _look);
    _timer = Timer.periodic(const Duration(minutes: 5), (_) => _look());
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    _timer.cancel();
    super.dispose();
  }

  Future<void> _look() async {
    try {
      final view = await client.get(_path) as Json?;
      final alerts = view?['alerts'] as List? ?? const [];
      if (mounted) setState(() => _alert = alerts.firstOrNull as Json?);
    } catch (_) {
      // An older relay has none; anything else is tried again later.
    }
  }

  Future<void> _answer({required bool mine}) async {
    if (await sending('POST', '$_path/${_alert!['id']}', {'mine': mine}) && mounted) {
      setState(() => _signedOut = !mine);
    }
    // It may have been answered elsewhere.
    await _look();
  }

  Future<void> _sendAgain() async {
    if (await sending('POST', '/api/account/verify-email/resend') && mounted) setState(() => _sentAgain = true);
  }

  @override
  Widget build(BuildContext context) => Column(
    children: [
      if (_signedOut)
        Notice(
          'Everything else is signed out. Whoever it was knows your password: change it now, and check your second '
          'factors.',
          actions: [
            HawkButton(
              'Open Settings',
              small: true,
              onPressed: () {
                setState(() => _signedOut = false);
                widget.onSettings();
              },
            ),
            HawkButton('Dismiss', small: true, look: Look.ghost, onPressed: () => setState(() => _signedOut = false)),
          ],
        )
      else if (_alert case final alert?)
        Notice(
          'Signed in from ${newInSignIn(address: alert['newAddress'] == true, browser: alert['newBrowser'] == true)}: '
          '${describeUserAgent(alert['userAgent'] as String?)} at ${alert['ip']}, ${formatTime(alert['at']! as int)}. '
          'Was it you?${error == null ? '' : ' ($error)'}',
          actions: [
            HawkButton('It was me', small: true, onPressed: busy ? null : () => _answer(mine: true)),
            HawkButton(
              'Not me: sign out everywhere else',
              small: true,
              onPressed: busy ? null : () => _answer(mine: false),
            ),
          ],
        ),
      if (widget.account case Account(emailVerified: false, :final email))
        Notice(
          'Confirm your email address: open the link sent to $email. Until then, machines can\'t be enrolled under '
          'this account or shared with it.${error == null || _alert != null ? '' : ' ($error)'}',
          actions: [
            HawkButton(
              _sentAgain ? 'Sent' : 'Send the link again',
              small: true,
              onPressed: busy || _sentAgain ? null : _sendAgain,
            ),
          ],
        ),
    ],
  );
}
