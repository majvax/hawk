import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'controls.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'two_factor.dart';
import 'widgets.dart';

const _groups = '/api/admin/groups';
const _everything = '*';
const _everythingLabel = 'Everything, with whatever a later Hawk adds';

/// One of the things a group may do on the relay, as the relay tells it.
class RelayPermission {
  RelayPermission(Json json)
    : id = json['id']! as String,
      part = json['part']! as String,
      label = json['label']! as String,
      needs = json['needs'] as String?;

  final String id;

  /// "Accounts".
  final String part;

  /// "Invite people".
  final String label;

  /// The one it's no use without.
  final String? needs;
}

/// One brings what it's no use without, and goes with it.
Set<String> tickRelay(List<RelayPermission> all, Set<String> ticked, String id, {required bool on}) {
  if (on) {
    return {
      ...ticked,
      id,
      for (final one in all)
        if (one.id == id) ?one.needs,
    };
  }
  final needing = {
    for (final one in all)
      if (one.needs == id) one.id,
  };
  return {
    for (final one in ticked)
      if (one != id && !needing.contains(one)) one,
  };
}

/// Who may run the relay, and which part of it, as in
/// dashboard/src/pages/RelayGroups.tsx: change them together. The relay says
/// what there is to tick, and decides: here it's only not offered.
class RelayGroupsSection extends StatefulWidget {
  const RelayGroupsSection({super.key, required this.client, required this.me, required this.onChanged});

  final Client client;
  final Account me;

  /// What this account may do can have changed with it.
  final VoidCallback onChanged;

  @override
  State<RelayGroupsSection> createState() => _RelayGroupsSectionState();
}

class _RelayGroupsSectionState extends State<RelayGroupsSection> with Asking {
  List<RelayPermission> _permissions = const [];
  List<Json>? _all;

  /// The group being changed; 0 for a new one.
  int? _editing;
  final _name = TextEditingController();
  var _ticked = <String>{};
  final _emails = <int, TextEditingController>{};

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _name.dispose();
    for (final email in _emails.values) {
      email.dispose();
    }
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final answer = await client.get(_groups);
      if (!mounted || answer is! Json) return;
      setState(() {
        _permissions = [for (final one in answer['permissions']! as List) RelayPermission(one as Json)];
        _all = (answer['groups']! as List).cast();
      });
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  /// Whether it went through.
  Future<bool> _do(String method, String path, [Json? body]) async {
    await sending(method, path, body);
    if (!mounted) return false;
    final done = error == null;
    if (done) widget.onChanged();
    await _load();
    return done;
  }

  void _edit(Json? group) => setState(() {
    _editing = group?['id'] as int? ?? 0;
    _name.text = group?['name'] as String? ?? '';
    _ticked = group == null ? {} : _permissionsOf(group).toSet();
  });

  Future<void> _save(int id) async {
    final wanted = {
      'name': _name.text,
      'permissions': _ticked.contains(_everything) ? [_everything] : [..._ticked],
    };
    final done = id == 0 ? await _do('POST', _groups, wanted) : await _do('PUT', '$_groups/$id', wanted);
    if (done && mounted) setState(() => _editing = null);
  }

  List<String> _permissionsOf(Json group) => (group['permissions']! as List).cast();
  bool _covers(Json group) => _permissionsOf(group).every(widget.me.mayOnRelay);

  /// "Accounts: see them, invite people".
  List<String> _inWords(List<String> ids) {
    if (ids.contains(_everything)) return const [_everythingLabel];
    final parts = <String, List<String>>{};
    for (final one in _permissions) {
      if (ids.contains(one.id)) parts.putIfAbsent(one.part, () => []).add(one.label.toLowerCase());
    }
    return [for (final MapEntry(key: part, value: labels) in parts.entries) '$part: ${labels.join(', ')}'];
  }

  @override
  Widget build(BuildContext context) {
    final mayChange = widget.me.mayOnRelay('groups.change');
    return Section(
      'Groups',
      about:
          'Who runs this relay, and which part of it. Nobody can give more than they have. No group here opens a '
          'machine, or shows what\'s on one: that\'s up to its fleet.',
      children: [
        if (error case final error?) ErrorNote(error),
        if (mayChange && _editing == null)
          Align(
            alignment: Alignment.centerLeft,
            child: HawkButton('New group', look: Look.primary, onPressed: busy ? null : () => _edit(null)),
          ),
        if (_editing == 0) _form(0),
        if (_all case final all?)
          for (final group in all) _editing == group['id'] ? _form(_editing!) : _group(group, mayChange: mayChange)
        else
          const Prose('Loading…'),
      ],
    );
  }

  Widget _group(Json group, {required bool mayChange}) {
    final id = group['id']! as int, name = group['name']! as String;
    final people = (group['people']! as List).cast<Json>();
    // Both take all that the group may do.
    final covers = _covers(group), mayAdd = covers && widget.me.mayOnRelay('groups.people');
    final email = _emails.putIfAbsent(id, TextEditingController.new);
    return Panel(
      key: ValueKey(id),
      children: [
        Text(name, style: const TextStyle(fontWeight: FontWeight.w600)),
        for (final line in _inWords(_permissionsOf(group))) Prose(line),
        if (people.isEmpty)
          const Prose('Nobody yet')
        else
          Rows([
            for (final person in people)
              (
                title: person['email']! as String,
                tag: null,
                details: '',
                action: mayAdd
                    ? ConfirmButton(
                        'Take out',
                        key: ValueKey((id, person['id'])),
                        confirm: 'Take out',
                        small: true,
                        onConfirm: busy ? null : () => _do('DELETE', '$_groups/$id/people/${person['id']}'),
                      )
                    : null,
              ),
          ]),
        if (mayAdd) ...[
          Entry(
            controller: email,
            label: 'Add to $name',
            hint: 'Someone\'s email address',
            keyboard: TextInputType.emailAddress,
            onChanged: (_) => setState(() {}),
          ),
          Align(
            alignment: Alignment.centerLeft,
            child: HawkButton(
              'Put in the group',
              onPressed: busy || email.text.trim().isEmpty
                  ? null
                  : () async {
                      if (await _do('POST', '$_groups/$id/people', {'email': email.text.trim()})) email.clear();
                    },
            ),
          ),
        ],
        if (mayChange && covers)
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              HawkButton('Change', small: true, onPressed: busy ? null : () => _edit(group)),
              ConfirmButton(
                'Remove',
                confirm: 'Remove it',
                small: true,
                onConfirm: busy ? null : () => _do('DELETE', '$_groups/$id'),
              ),
            ],
          ),
      ],
    );
  }

  Widget _form(int id) {
    final everything = _ticked.contains(_everything);
    return Panel(
      children: [
        const Label('Name'),
        Entry(controller: _name, label: 'Name', onChanged: (_) => setState(() {})),
        Check(
          _everythingLabel,
          value: everything,
          onChanged: widget.me.mayOnRelay(_everything)
              ? (on) => setState(() => _ticked = on ? {_everything} : {})
              : null,
        ),
        if (!everything)
          for (final part in {for (final one in _permissions) one.part}) ...[
            Label(part),
            for (final one in _permissions)
              if (one.part == part)
                Check(
                  one.label,
                  hint: widget.me.mayOnRelay(one.id) ? null : 'You can only give what you have yourself.',
                  value: _ticked.contains(one.id),
                  onChanged: widget.me.mayOnRelay(one.id)
                      ? (on) => setState(() => _ticked = tickRelay(_permissions, _ticked, one.id, on: on))
                      : null,
                ),
          ],
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            HawkButton(
              id == 0 ? 'Make the group' : 'Save',
              look: Look.primary,
              onPressed: busy || _name.text.trim().isEmpty || _ticked.isEmpty ? null : () => _save(id),
            ),
            HawkButton('Cancel', look: Look.ghost, onPressed: () => setState(() => _editing = null)),
          ],
        ),
      ],
    );
  }
}
