import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'activity.dart';
import 'controls.dart';
import 'format.dart';
import 'main.dart';
import 'relay.dart';
import 'relay_groups.dart';
import 'relay_settings.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'two_factor.dart';
import 'widgets.dart';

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
  static const _users = '/api/admin/users', _invites = '/api/admin/invites', _askers = '/api/admin/asking';

  List<Json>? _userList;
  List<Json>? _inviteList;

  /// Those who asked for an account, and whether people can ask now.
  List<Json>? _askerList;
  bool _open = false;

  /// Everyone's; null when this relay's settings don't show them
  /// (relay/src/sight.rs).
  List<Json>? _machines;

  /// Goes up with every change, for the activity to ask again.
  int _changes = 0;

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
        read('activity.machines', '/api/admin/machines'),
        read('accounts.approve', _askers),
      ]);
      if (!mounted) return;
      setState(() {
        _userList = (all[0] as List?)?.cast();
        _inviteList = (all[1] as List?)?.cast();
        _machines = (all[2] as List?)?.cast();
        final asking = all[3] as Json?;
        _askerList = (asking?['asking'] as List?)?.cast();
        _open = asking?['open'] == true;
      });
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  Future<void> _changed() async {
    await _load();
    if (mounted) setState(() => _changes++);
  }

  Future<void> _do(String method, String path, [Json? body]) async {
    await sending(method, path, body);
    await _changed();
  }

  Future<void> _invite() async {
    final created = await doing(() => client.send('POST', _invites));
    if (created is Json && mounted) setState(() => _created = created);
    await _changed();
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
        if (_askerList case final asking? when _open || asking.isNotEmpty) _askingSection(asking),
        if (_may('accounts.invite')) _inviteSection(),
        if (_may('settings.see')) RelaySettingsSections(client: client, onChanged: () => unawaited(_changed())),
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
        if (_machines case final machines?)
          Section(
            'Machines',
            about:
                'Everyone\'s on this relay, because its settings show them. Seeing one here doesn\'t open it: that\'s '
                'up to its fleet.',
            children: [
              if (machines.isEmpty)
                const Prose('No machines yet.')
              else
                Rows([for (final machine in machines) _machine(machine)]),
            ],
          ),
        if (_may('groups.see')) RelayGroupsSection(client: client, me: widget.me, onChanged: widget.onAccountChanged),
        if (_may('activity.see'))
          Section(
            'Activity',
            about:
                'Every account\'s sign-ins, failed ones for addresses with no account included, and what\'s done on '
                'this relay. Views and actions on machines too, if its settings show them, but never what was in '
                'them: the relay can\'t read it.',
            children: [ActivityList(client: client, everyone: true, reload: _changes)],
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
      if (_askerList case final asking? when _open || asking.isNotEmpty) figure('Asking to join', '${asking.length}'),
    ];
  }

  Widget _askingSection(List<Json> asking) => Section(
    'Asking to join',
    about:
        'They can\'t do anything until you let them in. Anyone can type any name: check that it\'s who you think. '
        'Refusing deletes what they entered.',
    children: [
      if (asking.isEmpty)
        const Prose('Nobody waits for an answer.')
      else
        Rows([
          for (final one in asking)
            (
              title: one['email']! as String,
              tag: one['confirmed'] == true ? null : const Tag('Email not confirmed', tone: Hawk.warn),
              details: ['asked ${formatAgo(one['askedAt']! as int)}', ?one['note'] as String?].join('  '),
              action: Wrap(
                spacing: 8,
                runSpacing: 4,
                children: [
                  HawkButton(
                    'Approve',
                    small: true,
                    onPressed: busy ? null : () => _do('POST', '$_askers/${one['id']}'),
                  ),
                  ConfirmButton(
                    'Refuse',
                    key: ValueKey(one['id']),
                    confirm: 'Refuse them',
                    small: true,
                    onConfirm: busy ? null : () => _do('DELETE', '$_askers/${one['id']}'),
                  ),
                ],
              ),
            ),
        ]),
    ],
  );

  Widget _inviteSection() {
    final invites = _inviteList;
    return Section(
      'Invites',
      about: 'Each link makes one account, once, and nobody has to approve it.',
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

  Future<void> _limits(int id, String email) => ask<void>(
    context,
    title: 'What $email can take up',
    body: RelaySettingsSections(client: client, user: id, onChanged: () => unawaited(_changed())),
    actions: [HawkButton('Done', onPressed: () => Navigator.pop(context))],
  );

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
      action: on('above')
          ? null
          : Wrap(
              spacing: 8,
              runSpacing: 4,
              children: [
                if (_may('accounts.limits'))
                  HawkButton(
                    on('limits') ? 'Own limits' : 'Limits',
                    small: true,
                    onPressed: busy ? null : () => _limits(id, user['email']! as String),
                  ),
                if (!mine && on('mfa') && _may('accounts.two-factor'))
                  sure('Reset two-factor', 'Reset it', () => _do('POST', '$_users/$id/reset-mfa')),
                if (!mine && on('networks') && _may('accounts.networks'))
                  sure('Clear networks', 'Allow everywhere', () => _do('DELETE', '$_users/$id/networks')),
                if (mine || !_may('accounts.disable'))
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

  Item _machine(Json machine) {
    final seen = machine['lastSeenAt'] as int?;
    final watching = machine['viewers'] as int? ?? 0;
    return (
      title: machine['name']! as String,
      tag: machine['online'] == true ? const Tag('Online', tone: Hawk.ok) : null,
      details: [
        machine['owner']! as String,
        if (machine['online'] != true) seen == null ? 'never connected' : 'seen ${formatAgo(seen)}',
        ?machine['version'] as String?,
        if (watching > 0) '$watching watching',
      ].join('  '),
      action: null,
    );
  }
}
