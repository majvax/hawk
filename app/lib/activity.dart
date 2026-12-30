import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'format.dart';
import 'main.dart';
import 'fleet_settings.dart';
import 'permissions.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

// The audit log, in the words of dashboard/src/activity.ts: change them
// together.

enum Category {
  all('Everything'),
  sessions('Views'),
  actions('Actions'),
  account('Account'),
  machines('Machines & access');

  const Category(this.label);

  final String label;

  /// What it asks the relay for; none for everything.
  List<String> get kinds => [
    if (this != all)
      for (final MapEntry(:key, value: (category, _)) in _labels.entries)
        if (category == this) key,
  ];
}

const _labels = {
  'sign_in': (Category.account, 'Signed in'),
  'sign_in_failed': (Category.account, 'Sign-in failed'),
  'mfa_failed': (Category.account, 'Wrong second factor'),
  'step_up': (Category.account, 'Confirmed identity'),
  'signed_up': (Category.account, 'Account created'),
  'join_asked': (Category.account, 'Asked to join'),
  'join_approved': (Category.account, 'Let in'),
  'join_refused': (Category.account, 'Refused to let in'),
  'password_changed': (Category.account, 'Password changed'),
  'mfa_added': (Category.account, 'Second factor added'),
  'mfa_removed': (Category.account, 'Second factor removed'),
  'recovery_codes_regenerated': (Category.account, 'New recovery codes'),
  'mfa_reset': (Category.account, 'Two-factor reset by the admin'),
  'user_disabled': (Category.account, 'Account disabled'),
  'user_enabled': (Category.account, 'Account enabled'),
  'invite_created': (Category.account, 'Invite created'),
  'invite_revoked': (Category.account, 'Invite revoked'),
  'account_limits_changed': (Category.account, 'Limits of an account changed'),
  'relay_setting_changed': (Category.account, 'Relay setting changed'),
  'relay_group_created': (Category.account, 'Relay group made'),
  'relay_group_changed': (Category.account, 'Relay group changed'),
  'relay_group_removed': (Category.account, 'Relay group removed'),
  'relay_group_joined': (Category.account, 'Put in a relay group'),
  'relay_group_left': (Category.account, 'Taken out of a relay group'),
  'backup_taken': (Category.account, 'Backup taken'),
  'alert_way_added': (Category.account, 'Way to be alerted added'),
  'alert_way_removed': (Category.account, 'Way to be alerted removed'),
  'address_refused': (Category.account, 'Address refused'),
  'networks_changed': (Category.account, 'Allowed networks changed'),
  'sign_in_alerts_changed': (Category.account, 'Sign-in alerts changed'),
  'device_trusted': (Category.account, 'Browser trusted'),
  'device_forgotten': (Category.account, 'Trusted browser forgotten'),
  'machine_enrolled': (Category.machines, 'Machine enrolled'),
  'machine_renamed': (Category.machines, 'Machine renamed'),
  'machine_removed': (Category.machines, 'Machine removed'),
  'machine_moved': (Category.machines, 'Machine moved'),
  'enrollment_key_made': (Category.machines, 'Setup file for many machines made'),
  'enrollment_key_stopped': (Category.machines, 'Setup file for many machines stopped'),
  'fleet_created': (Category.machines, 'Fleet created'),
  'fleet_renamed': (Category.machines, 'Fleet renamed'),
  'fleet_settings_changed': (Category.machines, 'Fleet settings changed'),
  'own_permissions_changed': (Category.machines, 'Permissions from above changed'),
  'fleet_offered': (Category.machines, 'Fleet offered'),
  'offer_ended': (Category.machines, 'Fleet\'s offer ended'),
  'fleet_taken_over': (Category.machines, 'Fleet taken over'),
  'fleet_removed': (Category.machines, 'Fleet removed'),
  'group_created': (Category.machines, 'Group created'),
  'group_changed': (Category.machines, 'Group changed'),
  'group_removed': (Category.machines, 'Group removed'),
  'group_joined': (Category.machines, 'Put in a group'),
  'group_left': (Category.machines, 'Taken out of a group'),
  'change_proposed': (Category.machines, 'Large change proposed'),
  'change_agreed': (Category.machines, 'Large change agreed to'),
  'proposal_dropped': (Category.machines, 'Large change dropped'),
  'second_person_changed': (Category.machines, 'Rule for large changes changed'),
  'share_granted': (Category.machines, 'Shared'),
  'share_revoked': (Category.machines, 'Share revoked'),
  'view_started': (Category.sessions, 'View started'),
  'view_ended': (Category.sessions, 'View ended'),
  'view_rejected': (Category.sessions, 'Refused by the machine'),
  'view_elevated': (Category.sessions, 'Took control'),
  'shell_used': (Category.actions, 'Used a shell'),
  'script_left': (Category.actions, 'Left a script for when it\'s back'),
  'files_used': (Category.actions, 'Used files'),
  'clipboard_image_pasted': (Category.actions, 'Pasted a picture'),
  'power': (Category.actions, 'Power action'),
  'ctrl_alt_del': (Category.actions, 'Ctrl+Alt+Del'),
  'end_process': (Category.actions, 'Ended a process'),
  'config_changed': (Category.actions, 'Changed the config'),
  'update_install': (Category.actions, 'Installed an update'),
};

/// One thing that happened, as the relay tells it (relay/src/audit.rs).
class Happening {
  Happening(this._json);

  final Json _json;

  int get id => _json['id']! as int;

  /// Unix seconds.
  int get at => _json['at']! as int;
  String get kind => _json['kind']! as String;
  String? get machine => _json['machineName'] as String?;
  String? get ip => _json['ip'] as String?;
  Json get _details => _json['details'] as Json? ?? const {};

  /// A kind from a newer relay is as it's spelled.
  String get label => _labels[kind]?.$2 ?? kind.replaceAll('_', ' ');

  /// Who did it; null for an account that doesn't exist.
  String? get actor => _json['userEmail'] as String? ?? (_details['terminal'] == true ? 'the relay\'s terminal' : null);

  /// The particulars in a few words.
  String get details {
    final details = _details;
    bool on(String name) => details[name] == true;
    final parts = <String>[];
    if (_json['subjectEmail'] case final String subject when _json['subjectId'] != _json['userId']) parts.add(subject);
    if (_json['through'] case final String through when kind != 'view_ended') {
      parts.add(switch (through) {
        'owner' => 'as the owner',
        'share' => 'by a share',
        _ => 'by $through',
      });
    }
    if (details['reason'] case final String reason) parts.add(reason);
    if (details['factor'] case final String factor) {
      final changed = kind == 'mfa_added' || kind == 'mfa_removed';
      parts.add(switch (factor) {
        'passkey' => changed ? 'passkey' : 'with a passkey',
        _ => changed ? 'authenticator app' : 'with a code',
      });
    }
    // Of these, the name is the new one, or where it went.
    const to = {'machine_renamed', 'machine_moved', 'fleet_renamed'};
    if (details['name'] case final String name) parts.add('${to.contains(kind) ? 'to ' : ''}"$name"');
    if (details['seconds'] case final num seconds) parts.add(formatDuration(seconds.round()));
    const traffic = {'shellUp': 'shell ↑', 'shellDown': 'shell ↓', 'filesUp': 'files ↑', 'filesDown': 'files ↓'};
    for (final MapEntry(:key, value: name) in traffic.entries) {
      if (details[key] case final int bytes) parts.add('$name ${formatBytes(bytes)}');
    }
    if (details['elevated'] == false) parts.add('not elevated');
    if (on('recoveryCode')) parts.add('with a recovery code');
    if (on('trustedDevice')) parts.add('on a trusted browser');
    switch ((on('newAddress'), on('newBrowser'))) {
      case (true, true):
        parts.add('from a new address and browser');
      case (true, false):
        parts.add('from a new address');
      case (false, true):
        parts.add('from a new browser');
      case (false, false):
    }
    if (details['permissions'] case final String said) {
      final permissions = said.split(',');
      parts.add(kind.startsWith('relay_') ? _onRelay(permissions) : summary(permissions));
    }
    if (details['settings'] case final String settings) parts.add(settingsText(settings));
    if (on('singleView')) parts.add('one visit');
    if (details['value'] case final String value) {
      parts.add(kind == 'enrollment_key_made' ? 'up to $value machines' : value);
    }
    return parts.join(' · ');
  }
}

/// The query for the relay: only what's set.
String activityPath({
  bool everyone = false,
  String? machine,
  Category category = Category.all,
  int? since,
  int? before,
  int? limit,
}) {
  final query = {
    'machine': ?machine,
    if (category != Category.all) 'kind': category.kinds.join(','),
    'since': ?since?.toString(),
    'before': ?before?.toString(),
    'limit': ?limit?.toString(),
  };
  final path = everyone ? '/api/admin/audit' : '/api/audit';
  return query.isEmpty ? path : '$path?${Uri(queryParameters: query).query}';
}

const _ranges = [(1, 'Last 24 hours'), (7, 'Last 7 days'), (30, 'Last 30 days'), (0, 'Any time')];

/// What happened on a machine, to the account without one, or for the admin to
/// everyone. The relay decides what may be seen.
class ActivityList extends StatefulWidget {
  const ActivityList({super.key, required this.client, this.machine, this.everyone = false, this.reload = 0});

  final Client client;
  final String? machine;
  final bool everyone;

  /// Another number asks again.
  final int reload;

  @override
  State<ActivityList> createState() => _ActivityListState();
}

class _ActivityListState extends State<ActivityList> {
  static const _page = 50;

  Category _category = Category.all;
  int _days = 7;
  List<Happening>? _events;
  int? _next;

  /// Of everyone's, when what's done on machines isn't in it.
  bool _hidden = false;
  int? _since;
  bool _busy = false;
  String? _error;

  /// An answer to what was asked before the filters changed is dropped.
  int _asked = 0;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void didUpdateWidget(ActivityList old) {
    super.didUpdateWidget(old);
    if (old.reload != widget.reload) unawaited(_load());
  }

  Future<void> _load({int? before}) async {
    final asked = before == null ? ++_asked : _asked;
    // The same window for every page of it.
    if (before == null) {
      _since = _days == 0 ? null : DateTime.now().millisecondsSinceEpoch ~/ 1000 - _days * 86400;
    }
    setState(() {
      _busy = true;
      _error = null;
      if (before == null) _events = null;
    });
    try {
      final path = activityPath(
        everyone: widget.everyone,
        machine: widget.machine,
        category: _category,
        since: _since,
        before: before,
        limit: _page,
      );
      final page = await widget.client.get(path) as Json;
      if (!mounted || asked != _asked) return;
      setState(() {
        _events = [...?_events, for (final event in page['events']! as List) Happening(event as Json)];
        _next = page['next'] as int?;
        _hidden = (page['sees'] as Json?)?['actions'] == false;
      });
    } catch (error) {
      if (mounted && asked == _asked) setState(() => _error = describe(error));
    } finally {
      if (mounted && asked == _asked) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final events = _events;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 12,
      children: [
        Wrap(
          spacing: 8,
          runSpacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Select(
              label: 'Kind of event',
              options: [for (final category in Category.values) (category, category.label)],
              value: _category,
              onChanged: (category) {
                _category = category;
                unawaited(_load());
              },
            ),
            Select(
              label: 'When',
              options: _ranges,
              value: _days,
              onChanged: (days) {
                _days = days;
                unawaited(_load());
              },
            ),
            HawkButton('Refresh', onPressed: _busy ? null : _load),
          ],
        ),
        if (_error case final error?) ErrorNote(error),
        if (_hidden) const Prose('What\'s done on machines isn\'t here: it isn\'t shown to you on this relay.'),
        if (events != null || _error == null)
          DecoratedBox(
            decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (events == null || events.isEmpty)
                  Padding(
                    padding: const EdgeInsets.all(12),
                    child: Text(
                      events == null ? 'Loading…' : 'Nothing recorded.',
                      style: const TextStyle(color: Hawk.fg2),
                    ),
                  ),
                for (final (index, event) in (events ?? const <Happening>[]).indexed) _row(event, first: index == 0),
              ],
            ),
          ),
        if (_next != null)
          Align(
            alignment: Alignment.centerLeft,
            child: HawkButton(_busy ? 'Loading…' : 'Load more', onPressed: _busy ? null : () => _load(before: _next)),
          ),
      ],
    );
  }

  Widget _row(Happening event, {required bool first}) {
    final quiet = Hawk.mono.copyWith(fontSize: 11, color: Hawk.fg3);
    final details = event.details;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
      decoration: BoxDecoration(border: Border(top: first ? BorderSide.none : Hawk.hairline)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 3,
        children: [
          Row(
            spacing: 10,
            children: [
              Expanded(
                child: Text.rich(
                  TextSpan(
                    text: event.label,
                    style: const TextStyle(fontWeight: FontWeight.w500),
                    children: [
                      if (details.isNotEmpty)
                        TextSpan(
                          text: '  $details',
                          style: const TextStyle(fontWeight: FontWeight.w400, color: Hawk.fg2),
                        ),
                    ],
                  ),
                ),
              ),
              Tooltip(
                message: formatTime(event.at),
                child: Text(formatAgo(event.at), style: quiet),
              ),
            ],
          ),
          Text(
            [event.actor ?? 'unknown account', if (widget.machine == null) ?event.machine, ?event.ip].join('  '),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: quiet,
          ),
        ],
      ),
    );
  }
}

/// What a relay group may do; its own page has them by name.
String _onRelay(List<String> permissions) => permissions.contains('*')
    ? 'everything'
    : '${permissions.length} ${permissions.length == 1 ? 'permission' : 'permissions'}';
