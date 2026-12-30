import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'groups.dart';
import 'people.dart' show Said;
import 'permissions.dart';
import 'proposals.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// Whether groups from above reach a fleet, or a machine, as in
/// dashboard/src/pages/OwnPermissions.tsx. With only permissions of its own,
/// those ticked still do, and the owner always does.
class OwnPermissionsBlock extends StatefulWidget {
  const OwnPermissionsBlock(
    this.fleet, {
    super.key,
    required this.client,
    required this.place,
    required this.name,
    required this.busy,
    required this.onChange,
  });

  final Fleet fleet;
  final Client client;
  final String place, name;
  final bool busy;
  final MakeChange onChange;

  @override
  State<OwnPermissionsBlock> createState() => _OwnPermissionsBlockState();
}

class _OwnPermissionsBlockState extends State<OwnPermissionsBlock> {
  /// Null while it's as it was.
  ({List<String>? own})? _draft;

  void _set(List<String>? own) => setState(() => _draft = (own: own));

  Future<void> _save(List<(String, String)> fields) async {
    if (await widget.onChange('own', fields) != null && mounted) setState(() => _draft = null);
  }

  @override
  Widget build(BuildContext context) {
    final (fleet, place, name) = (widget.fleet, widget.place, widget.name);
    final above = fleet.aboveOf(place);
    // Nothing is above the top one.
    if (above == null) return const SizedBox.shrink();
    final before = fleet.ownOf(place);
    final mayChange = fleet.may('fleet:$above', 'access.own');
    if (!mayChange && before == null) return const SizedBox.shrink();

    final own = _draft == null ? before : _draft!.own;
    final after = fleet.withOwn(place, own);
    final now = unixSeconds();
    final groups = [
      for (final (:group, :from) in fleet.comingTo(place))
        if (fleet.reaches(group.id, group.covers, place) case final was)
          (
            group: group,
            from: from,
            was: was,
            now: after.reaches(group.id, group.covers, place),
            // Given, it's for good; taken away, now is enough.
            mine: mayChange && fleet.mayKeepOut(group, above, was ? now : null),
          ),
    ];
    final out = [
      for (final one in groups)
        if (one.was && !one.now) one.group.name!,
    ];
    final into = [
      for (final one in groups)
        if (!one.was && one.now) one.group.name!,
    ];
    final fields = ownFields(place, own);
    final changed = '$fields' != '${ownFields(place, before)}';
    final allowed = groups.every((one) => one.was == one.now || one.mine);
    final leaves =
        !fleet.mine &&
        fleet.held(fleet.me, place, now, now).isNotEmpty &&
        after.held(fleet.me, place, now, now).isEmpty;
    // At first it keeps those they can't keep out, and what they reach it by.
    void close() => _set(
      before ??
          [
            for (final (:group, :mine, from: _, was: _, now: _) in groups)
              if (!mine || group.people.any((member) => member.person == fleet.me)) group.id,
          ],
    );

    return Block(
      'Permissions from above',
      children: [
        Check(
          'Own permissions only',
          value: own != null,
          onChanged: !mayChange || widget.busy ? null : (on) => on ? close() : _set(null),
        ),
        Prose(
          'Groups that cover what $name is in don\'t reach it then, nor do those made later. The fleet\'s owner always '
          'does, and its settings still come from above.',
        ),
        if (own != null) ...[
          const Label('These still reach it'),
          if (groups.isEmpty) const Text('No group covers what it\'s in.', style: TextStyle(color: Hawk.fg2)),
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (final (:group, :from, :mine, was: _, now: _) in groups)
                Check(
                  group.name!,
                  hint: '${fleet.nameOf(from)} · ${summary(group.permissions)}',
                  value: own.contains(group.id),
                  onChanged: !mine || widget.busy
                      ? null
                      : (on) => _set(on ? [...own, group.id] : [...own.where((id) => id != group.id)]),
                ),
            ],
          ),
          if (mayChange && groups.any((one) => !one.mine))
            const Prose(
              'Whether a group reaches it is up to those who may say so where the group is from, and have all that it '
              'gives.',
            ),
        ],
        if (out.isNotEmpty)
          Said('${listed(out)} won\'t reach $name any more${leaves ? ', and neither will you' : ''}.'),
        if (into.isNotEmpty) Said('${listed(into)} will reach $name.'),
        TakesAnother.change(widget.client, fleet, 'own', changed && allowed ? fields : null),
        if (changed && !allowed)
          const Text(
            'That\'s up to those who have all that these groups give, where they\'re from.',
            style: TextStyle(color: Hawk.warn),
          ),
        if (mayChange && changed)
          Wrap(
            spacing: 8,
            children: [
              HawkButton(
                widget.busy ? 'Signing…' : 'Save',
                look: Look.primary,
                onPressed: widget.busy || !allowed ? null : () => unawaited(_save(fields)),
              ),
              HawkButton(
                'Discard',
                look: Look.ghost,
                onPressed: widget.busy ? null : () => setState(() => _draft = null),
              ),
            ],
          ),
      ],
    );
  }
}
