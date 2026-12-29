import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'activity.dart';
import 'controls.dart';
import 'format.dart';
import 'main.dart';
import 'recommended.dart';
import 'relay.dart';
import 'relay_groups.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'two_factor.dart';
import 'widgets.dart';

/// In days; 0 turns it off. The relay takes any number up to 30.
const _trustChoices = [(0, 'Never'), (1, '1 day'), (7, '7 days'), (30, '30 days')];

/// Running the relay, each part for those who may, as in dashboard/src/pages/Admin.tsx:
/// change them together.
class AdminPage extends StatefulWidget {
  const AdminPage({super.key, required this.client, required this.me, required this.onAccountChanged});

  final Client client;
  final Account me;

  /// What it may do can have changed.
  final VoidCallback onAccountChanged;

  @override
  State<AdminPage> createState() => _AdminPageState();
}

class _AdminPageState extends State<AdminPage> with Asking {
  static const _users = '/api/admin/users', _invites = '/api/admin/invites', _policy = '/api/admin/policy';

  List<Json>? _userList;
  List<Json>? _inviteList;
  Json? _policyNow;

  /// Shown once: the relay keeps only its hash.
  Json? _created;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  bool _may(String permission) => widget.me.mayOnRelay(permission);

  Future<void> _load() async {
    try {
      Future<Object?> read(String permission, String path) async => _may(permission) ? await client.get(path) : null;
      final all = await Future.wait([
        read('accounts.see', _users),
        read('accounts.invite', _invites),
        read('settings.see', _policy),
      ]);
      if (!mounted) return;
      setState(() {
        _userList = (all[0] as List?)?.cast();
        _inviteList = (all[1] as List?)?.cast();
        _policyNow = all[2] as Json?;
      });
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  Future<void> _do(String method, String path, [Json? body]) async {
    await sending(method, path, body);
    await _load();
  }

  Future<void> _invite() async {
    final created = await doing(() => client.send('POST', _invites));
    if (created is Json && mounted) setState(() => _created = created);
    await _load();
  }

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.all(14),
          child: Text('Admin', style: Theme.of(context).textTheme.titleLarge),
        ),
        MetricStrip(_figures()),
        if (error case final error?) Padding(padding: const EdgeInsets.all(14), child: ErrorNote(error)),
        if (_may('accounts.invite')) _inviteSection(),
        if (_may('settings.see')) ...[_policySection(), _recommendedSection()],
        if (_may('accounts.see'))
          Section(
            'Users',
            about:
                'Disabling an account signs it out everywhere, closes its open dashboards and cuts off any live view. '
                'Resetting two-factor is for someone who lost every authenticator and recovery code: it removes them '
                'all and signs the account out, so its owner can sign in with the password and set up again.',
            children: [
              if (_userList case final users?)
                Rows([for (final user in users) _user(user)])
              else
                const Prose('Loading…'),
            ],
          ),
        if (_may('groups.see')) RelayGroupsSection(client: client, me: widget.me, onChanged: widget.onAccountChanged),
        if (_may('activity.see'))
          Section(
            'Activity',
            about:
                'Every account\'s sign-ins, views and actions on this relay, including failed sign-ins for addresses '
                'with no account. Content is never recorded: the relay can\'t read it.',
            children: [ActivityList(client: client, everyone: true)],
          ),
      ],
    ),
  );

  List<Metric> _figures() {
    final users = _userList;
    String count(bool Function(Json user) which) => users == null ? '—' : '${users.where(which).length}';
    Metric figure(String label, String value) => (label: label, value: value, dot: null);
    return [
      figure('Users', count((_) => true)),
      figure('Active', count((user) => user['disabled'] != true)),
      figure('Disabled', count((user) => user['disabled'] == true)),
      figure('Run the relay', count((user) => user['operator'] == true)),
      figure('Two-factor', users == null ? '—' : '${count((user) => user['mfa'] == true)}/${users.length}'),
      figure('Pending invites', '${_inviteList?.length ?? '—'}'),
    ];
  }

  Widget _inviteSection() {
    final invites = _inviteList;
    return Section(
      'Invites',
      about: 'Accounts are by invitation only. Each link creates one account, once.',
      children: [
        Align(
          alignment: Alignment.centerLeft,
          child: HawkButton('New invite link', look: Look.primary, onPressed: busy ? null : _invite),
        ),
        if (_created case final created?)
          Panel(
            children: [
              Prose(
                'Send this link to the person you\'re inviting. It works once and expires at '
                '${formatTime(created['expiresAt']! as int)}. It won\'t be shown again.',
              ),
              Copyable('${client.relay()}/invite/${created['token']}', name: 'invite link'),
              HawkButton('Done', small: true, onPressed: () => setState(() => _created = null)),
            ],
          ),
        if (invites == null)
          const Prose('Loading…')
        else if (invites.isEmpty)
          const Prose('No pending invites.')
        else
          Rows([
            for (final invite in invites)
              (
                title: 'Created ${formatTime(invite['createdAt']! as int)}',
                tag: null,
                details: 'expires ${formatTime(invite['expiresAt']! as int)}',
                action: ConfirmButton(
                  'Revoke',
                  // Another would be armed in its place once it's gone.
                  key: ValueKey(invite['id']),
                  confirm: 'Confirm',
                  small: true,
                  onConfirm: busy ? null : () => _do('DELETE', '$_invites/${invite['id']}'),
                ),
              ),
          ]),
      ],
    );
  }

  Widget _policySection() => Section(
    'Two-factor policy',
    about:
        'Required, an account without a second factor can only set one up after signing in. Turn it on once your own '
        'account has one. A trusted browser signs in without it; shortening that applies to those already trusted.',
    children: [
      Align(
        alignment: Alignment.centerLeft,
        child: Check(
          'Require two-factor for every account',
          value: _policyNow?['requireMfa'] == true,
          onChanged: busy || _policyNow == null || !_may('settings.security')
              ? null
              : (required) => _do('PUT', _policy, {'requireMfa': required}),
        ),
      ),
      // Missing from an older relay.
      if (_policyNow?['trustedDeviceDays'] case final int days) ...[
        const Label('Browsers can be trusted for'),
        Align(
          alignment: Alignment.centerLeft,
          child: Segmented(
            options: _trustChoices,
            value: days,
            onChanged: busy || !_may('settings.security')
                ? null
                : (days) => _do('PUT', _policy, {'trustedDeviceDays': days}),
          ),
        ),
      ],
    ],
  );

  Widget _recommendedSection() {
    final now = readRecommended(_policyNow?['recommended']);
    void set(String key, String value) => _do('PUT', _policy, {
      'recommended': stricter({...now, key: value}),
    });
    return Section(
      'New machines',
      about:
          'What setup recommends to whoever adds a machine to this relay. It can only be stricter than Hawk\'s own, '
          'they can still choose otherwise, and machines already here keep what they have.',
      children: [
        for (final (:key, :label, :values, :hawk) in canBeStricter) ...[
          Label(label),
          Align(
            alignment: Alignment.centerLeft,
            child: Select<String>(
              label: label,
              options: [
                (hawk, 'As Hawk does: ${recommendedName(key, hawk).toLowerCase()}'),
                for (final (value, name, _) in values) (value, name),
              ],
              value: now[key] ?? hawk,
              onChanged: busy || _policyNow == null || !_may('settings.machines') ? null : (value) => set(key, value),
            ),
          ),
        ],
      ],
    );
  }

  Item _user(Json user) {
    bool on(String name) => user[name] == true;
    final id = user['id']! as int;
    final mine = id == widget.me.id;
    Widget sure(String text, String confirm, VoidCallback act) =>
        ConfirmButton(text, key: ValueKey((id, text)), confirm: confirm, small: true, onConfirm: busy ? null : act);
    return (
      title: user['email']! as String,
      tag: Wrap(
        spacing: 6,
        runSpacing: 4,
        children: [
          if (mine) const Tag('You'),
          if (on('operator')) const Tag('Runs the relay'),
          if (on('disabled'))
            const Tag('Disabled', tone: Hawk.err)
          else if (!on('emailVerified'))
            const Tag('Email not confirmed', tone: Hawk.warn),
        ],
      ),
      details: 'joined ${formatTime(user['createdAt']! as int)}  two-factor ${on('mfa') ? 'on' : 'off'}',
      // Someone who may do more is out of reach.
      action: mine || on('above')
          ? null
          : Wrap(
              spacing: 8,
              runSpacing: 4,
              children: [
                if (on('mfa') && _may('accounts.two-factor'))
                  sure('Reset two-factor', 'Reset it', () => _do('POST', '$_users/$id/reset-mfa')),
                if (on('networks') && _may('accounts.networks'))
                  sure('Clear networks', 'Allow everywhere', () => _do('DELETE', '$_users/$id/networks')),
                if (!_may('accounts.disable'))
                  const SizedBox.shrink()
                else if (on('disabled'))
                  HawkButton(
                    'Enable',
                    small: true,
                    onPressed: busy ? null : () => _do('POST', '$_users/$id/disabled', {'disabled': false}),
                  )
                else
                  sure('Disable', 'Confirm', () => _do('POST', '$_users/$id/disabled', {'disabled': true})),
              ],
            ),
    );
  }
}
