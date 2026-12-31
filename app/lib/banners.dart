import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'app_updates.dart';
import 'format.dart';
import 'groups.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'widgets.dart';

/// What the account's owner should see to, whatever they came for: a sign-in
/// from somewhere new (as in dashboard/src/pages/SignIns.tsx), an address to
/// confirm, and the fleet of the company the relay was set up for
/// (CompanySetup.tsx there).
class Banners extends StatefulWidget {
  const Banners({
    super.key,
    required this.client,
    required this.account,
    required this.onSettings,
    required this.onCompany,
  });

  final Client client;
  final Account? account;
  final VoidCallback onSettings;

  /// Its fleet is made.
  final VoidCallback onCompany;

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
  Company? _company;
  String? _companyError;
  bool _making = false;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_look());
    unawaited(_lookForCompany());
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

  Future<void> _lookForCompany() async {
    try {
      final company = await client.company();
      if (mounted) setState(() => _company = company);
    } catch (_) {
      // Asked again the next time.
    }
  }

  Future<void> _settle(Future<void> Function() act, {VoidCallback? then}) async {
    setState(() {
      _making = true;
      _companyError = null;
    });
    try {
      if (await confirmed(context, client, () async {
            await act();
            return true;
          }) ==
          null) {
        return;
      }
      if (!mounted) return;
      setState(() => _company = null);
      then?.call();
    } catch (error) {
      if (mounted) setState(() => _companyError = describe(error));
    } finally {
      if (mounted) setState(() => _making = false);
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
      const UpdateNotice(),
      if ((_company, widget.account) case (final company?, Account(:final email)))
        Notice(
          'This relay is for ${company.name}: make its fleet${withSites(company.sites)}, for its machines. '
          'It\'s yours until you hand it over.${_companyError == null ? '' : ' ($_companyError)'}',
          actions: [
            HawkButton(
              _making ? 'One moment…' : 'Make it',
              small: true,
              look: Look.primary,
              onPressed: _making
                  ? null
                  : () => _settle(
                      () => client.setUpCompany(email: email, company: company),
                      then: widget.onCompany,
                    ),
            ),
            HawkButton(
              'I\'d rather not',
              small: true,
              look: Look.ghost,
              onPressed: _making ? null : () => _settle(client.forgetCompany),
            ),
          ],
        ),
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
