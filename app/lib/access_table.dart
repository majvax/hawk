import 'dart:async';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'access.dart';
import 'controls.dart';
import 'groups.dart';
import 'main.dart';
import 'people.dart';
import 'permissions.dart';
import 'relay.dart';
import 'share_form.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// Who may do what in a fleet: a row for each person, a column for each
/// machine, those of the fleets inside too. A cell says it in a word or two,
/// and opens on why, and on what this one person may do on that one machine.
/// As in dashboard/src/pages/AccessTable.tsx.
class AccessTable extends StatefulWidget {
  const AccessTable({
    super.key,
    required this.client,
    required this.fleet,
    required this.id,
    required this.machines,
    required this.onGroup,
    required this.onChanged,
    required this.onMade,
  });

  final Client client;
  final Fleet fleet;
  final String id;
  final List<Machine> machines;
  final ValueChanged<String> onGroup;

  /// Reads the lists again.
  final Future<void> Function() onChanged;
  final ValueChanged<Made> onMade;

  @override
  State<AccessTable> createState() => _AccessTableState();
}

class _AccessTableState extends State<AccessTable> {
  /// How many of each are shown before a name has to be typed.
  static const _people = 50, _machines = 12;

  /// With fewer there's nothing to look for.
  static const _many = 6;

  final _find = TextEditingController();
  final _sideways = ScrollController();

  Fleet get _fleet => widget.fleet;

  @override
  void initState() {
    super.initState();
    _find.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _find.dispose();
    _sideways.dispose();
    super.dispose();
  }

  List<Target> get _columns {
    final known = {for (final machine in widget.machines) machine.id: machine};
    return [
      for (final id in _fleet.machinesIn(widget.id))
        if (_fleet.may('machine:$id', 'access.see'))
          (id: id, name: known[id]?.name ?? 'Machine ${id.substring(0, id.length.clamp(0, 8))}', machine: known[id]),
    ]..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
  }

  void _done(BuildContext dialog, Made made) {
    Navigator.pop(dialog);
    widget.onMade(made);
  }

  void _open(Widget Function(BuildContext dialog) panel) =>
      unawaited(showDialog<void>(context: context, builder: panel));

  void _share(List<Target> targets) => _open(
    (dialog) => HawkDialog(
      title: 'Share with someone',
      width: 600,
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 14,
        children: [
          const Prose(
            'They need an account on this relay first. For a whole team, or for machines added later too, make a group '
            'instead.',
          ),
          ShareForm(
            client: widget.client,
            fleet: _fleet,
            targets: targets,
            onChanged: widget.onChanged,
            onDone: (made) => _done(dialog, made),
            actions: [HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(dialog))],
          ),
        ],
      ),
    ),
  );

  void _cell(({String key, String address}) person, Target target) => _open(
    (dialog) => HawkDialog(
      title: '${person.address} on ${target.name}',
      width: 600,
      body: _CellPanel(
        client: widget.client,
        fleet: _fleet,
        person: person,
        target: target,
        onGroup: (id) {
          Navigator.pop(dialog);
          widget.onGroup(id);
        },
        onChanged: widget.onChanged,
        onClose: () => Navigator.pop(dialog),
        onDone: (made) => _done(dialog, made),
      ),
    ),
  );

  void _person(({String key, String address}) person, List<Target> columns) => _open(
    (dialog) => HawkDialog(
      title: person.key == _fleet.me ? 'What can you do here?' : 'What can ${person.address} do here?',
      width: 600,
      body: _WhatCan(client: widget.client, fleet: _fleet, id: widget.id, person: person, machines: columns),
      actions: [HawkButton('Close', onPressed: () => Navigator.pop(dialog))],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final columns = _columns;
    final people = _fleet.peopleOf(widget.id, [for (final column in columns) column.id], unixSeconds());
    final shareable = [
      for (final column in columns)
        if (_fleet.may('machine:${column.id}', 'access.share')) column,
    ];
    final found = finding(_find.text, people, columns, person: (one) => one.address, machine: (one) => one.name);
    final (rows, shown) = ([...found.people.take(_people)], [...found.machines.take(_machines)]);
    final more = [
      if (found.people.length > rows.length) '${found.people.length - rows.length} more people',
      if (found.machines.length > shown.length) '${found.machines.length - shown.length} more machines',
    ].join(' and ');
    return Block(
      'Who may do what',
      children: [
        if (shareable.isNotEmpty || people.length + columns.length > _many)
          Wrap(
            spacing: 10,
            runSpacing: 10,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              if (shareable.isNotEmpty)
                HawkButton('Share with someone', look: Look.accent, onPressed: () => _share(shareable)),
              if (people.length + columns.length > _many)
                SizedBox(
                  width: 260,
                  child: Entry(
                    controller: _find,
                    label: 'Find a person or a machine',
                    hint: 'Find a person or a machine',
                  ),
                ),
            ],
          ),
        if (columns.isEmpty)
          const Text('No machines here yet. Once there are, this says who may do what on each.', style: _quiet)
        else if (rows.isEmpty)
          const Text('Nobody and nothing is called that.', style: _quiet)
        else
          _table(rows, shown, columns),
        Prose(
          '${more.isEmpty ? '' : '$more: type a name. '}Press a cell to change it, or a person for all they may do. What '
          'a machine doesn\'t have, or doesn\'t allow, nobody can do there.',
        ),
      ],
    );
  }

  static const _quiet = TextStyle(color: Hawk.fg2);
  static const _small = TextStyle(fontSize: 11, color: Hawk.fg3);

  /// The names stay while the machines go by.
  Widget _table(List<({String key, String address})> rows, List<Target> columns, List<Target> all) => LayoutBuilder(
    builder: (context, box) {
      final names = min(240.0, box.maxWidth * 0.42);
      // Without the frame around it all.
      final width = max(128.0, (box.maxWidth - 2 - names) / columns.length);
      final height = Hawk.isTouch(context) ? 52.0 : 46.0;
      final several = {for (final column in all) _fleet.fleetOf(column.id)}.length > 1;
      final now = unixSeconds();
      Widget box_(Widget child, {bool first = false, bool head = false, double pad = 10}) => Container(
        width: first ? names : width,
        height: head ? 42 : height,
        padding: EdgeInsets.symmetric(horizontal: pad),
        alignment: Alignment.centerLeft,
        decoration: BoxDecoration(
          border: Border(left: first ? BorderSide.none : Hawk.hairline, top: head ? BorderSide.none : Hawk.hairline),
        ),
        child: child,
      );
      return Container(
        decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Column(
              children: [
                box_(const Text('Person', style: TextStyle(fontSize: 12, color: Hawk.fg2)), first: true, head: true),
                for (final person in rows)
                  Semantics(
                    button: true,
                    hint: 'All they may do',
                    child: InkWell(
                      onTap: () => _person(person, all),
                      child: box_(
                        Row(
                          spacing: 8,
                          children: [
                            Flexible(
                              child: Text(
                                person.address,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(fontWeight: FontWeight.w500),
                              ),
                            ),
                            if (person.key == _fleet.me) const Tag('You'),
                          ],
                        ),
                        first: true,
                      ),
                    ),
                  ),
              ],
            ),
            Expanded(
              child: Scrollbar(
                controller: _sideways,
                child: SingleChildScrollView(
                  controller: _sideways,
                  scrollDirection: Axis.horizontal,
                  child: Column(
                    children: [
                      Row(
                        children: [
                          for (final column in columns)
                            box_(
                              Column(
                                mainAxisAlignment: MainAxisAlignment.center,
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    column.name,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600, color: Hawk.fg2),
                                  ),
                                  if (several)
                                    Text(
                                      _fleet.nameOf(_fleet.fleetOf(column.id)!),
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: _small,
                                    ),
                                ],
                              ),
                              head: true,
                            ),
                        ],
                      ),
                      for (final person in rows)
                        Row(
                          children: [
                            for (final column in columns)
                              if (person.key == _fleet.owner)
                                box_(const Text('Owner', style: _quiet))
                              else
                                box_(
                                  _CellButton(
                                    cellOf(
                                      _fleet.accessOf(person.key, column.id, now),
                                      (part) => hasPartOf(column, part),
                                    ),
                                    about: '${person.address} on ${column.name}',
                                    onTap: () => _cell(person, column),
                                  ),
                                  pad: 0,
                                ),
                          ],
                        ),
                    ],
                  ),
                ),
              ),
            ),
          ],
        ),
      );
    },
  );
}

class _CellButton extends StatelessWidget {
  const _CellButton(this.cell, {required this.about, required this.onTap});

  final Cell cell;
  final String about;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final (:text, :note, :later) = cell;
    final said = text.isEmpty
        ? 'nothing'
        : text.endsWith(' +')
        ? '${text.substring(0, text.length - 2)} and more'
        : text;
    return Semantics(
      button: true,
      label: '$about: $said${note.isEmpty ? '' : ', $note'}',
      excludeSemantics: true,
      child: InkWell(
        onTap: onTap,
        child: SizedBox.expand(
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  text.isEmpty ? '–' : text,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: text.isEmpty
                        ? Hawk.fg3
                        : later
                        ? Hawk.fg2
                        : Hawk.fg,
                    fontStyle: later ? FontStyle.italic : null,
                  ),
                ),
                if (note.isNotEmpty)
                  Text(note, maxLines: 1, overflow: TextOverflow.ellipsis, style: _AccessTableState._small),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

// --- What a cell opens on -------------------------------------------------------

class _CellPanel extends StatefulWidget {
  const _CellPanel({
    required this.client,
    required this.fleet,
    required this.person,
    required this.target,
    required this.onGroup,
    required this.onChanged,
    required this.onClose,
    required this.onDone,
  });

  final Client client;
  final Fleet fleet;
  final ({String key, String address}) person;
  final Target target;
  final ValueChanged<String> onGroup;
  final Future<void> Function() onChanged;
  final VoidCallback onClose;
  final ValueChanged<Made> onDone;

  @override
  State<_CellPanel> createState() => _CellPanelState();
}

class _CellPanelState extends State<_CellPanel> {
  String? _error;
  bool _busy = false;

  Future<void> _revoke(Share share) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final done = await confirmed(context, widget.client, () async {
        await widget.client.unshare(fleet: widget.fleet.id, share: share.id);
        return Made.now;
      });
      if (done == null) return;
      await widget.onChanged();
      if (mounted) widget.onDone(done);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final (fleet, person, target) = (widget.fleet, widget.person, widget.target);
    final place = 'machine:${target.id}';
    final (may: _, share: given, :groups) = fleet.accessOf(person.key, target.id, unixSeconds());
    final share = given?.share;
    final mayChange = share == null
        ? fleet.may(place, 'access.share')
        : fleet.gives('access.share', share.id, [fleet.group(share.id)?.given], unixSeconds());
    final from = {for (final one in fleet.reaching(place)) one.group.id: one.from};
    final close = HawkButton('Cancel', look: Look.ghost, onPressed: widget.onClose);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 14,
      children: [
        _TheirKey(widget.client, person),
        if (groups.isNotEmpty) ...[
          const Label('From groups'),
          for (final (:group, :member, when: _) in groups)
            Wrap(
              spacing: 10,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                HawkButton(group.name!, small: true, onPressed: () => widget.onGroup(group.id)),
                Text(switch (levelOf(group.permissions, (part) => hasPartOf(target, part))) {
                  '' => 'Nothing this machine has',
                  final level => level,
                }),
                Text(
                  [
                    if (from[group.id] case final above?) 'through ${fleet.nameOf(above)}',
                    describeLimits(from: member.from, until: member.until),
                  ].where((one) => one.isNotEmpty).join(' · '),
                  style: _AccessTableState._quiet,
                ),
              ],
            ),
          const Prose('That stays, whatever is chosen below. To change it, open the group.'),
        ],
        if (_error case final error?) ErrorNote(error),
        if (mayChange) ...[
          if (groups.isNotEmpty) Label(share == null ? 'Give them more' : 'Given to them alone'),
          if (given?.when == When.over)
            const Prose('What they had here alone is over. Save it with another end to give it again.'),
          ShareForm(
            client: widget.client,
            fleet: fleet,
            targets: [target],
            before: share,
            person: person.address,
            already: [
              for (final (:group, member: _, when: since) in groups)
                if (since == When.now) ...group.permissions,
            ],
            onChanged: widget.onChanged,
            onDone: widget.onDone,
            actions: [
              close,
              if (share != null)
                ConfirmButton('Revoke', confirm: 'Take it away?', onConfirm: _busy ? null : () => _revoke(share)),
            ],
          ),
        ] else ...[
          _Reasons(fleet, person: person.key, place: place),
          const Prose('Changing it takes "Share one machine", and all that they have there.'),
          HawkButton('Close', onPressed: widget.onClose),
        ],
      ],
    );
  }
}

class _TheirKey extends StatelessWidget {
  const _TheirKey(this.client, this.person);

  final Client client;
  final ({String key, String address}) person;

  @override
  Widget build(BuildContext context) => Wrap(
    spacing: 10,
    runSpacing: 6,
    crossAxisAlignment: WrapCrossAlignment.center,
    children: [const Label('Their key'), ...knownKey(client, person.address, person.key)],
  );
}

// --- Everything someone may do --------------------------------------------------

/// On the fleet or on one machine in it, and why.
class _WhatCan extends StatefulWidget {
  const _WhatCan({
    required this.client,
    required this.fleet,
    required this.id,
    required this.person,
    required this.machines,
  });

  final Client client;
  final Fleet fleet;
  final String id;
  final ({String key, String address}) person;
  final List<Target> machines;

  @override
  State<_WhatCan> createState() => _WhatCanState();
}

class _WhatCanState extends State<_WhatCan> {
  late String _place = 'fleet:${widget.id}';

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 14,
    children: [
      if (widget.person.key != widget.fleet.owner) _TheirKey(widget.client, widget.person),
      Select(
        label: 'On',
        options: [
          ('fleet:${widget.id}', 'All of ${widget.fleet.nameOf(widget.id)}'),
          for (final machine in widget.machines) ('machine:${machine.id}', machine.name),
        ],
        value: _place,
        onChanged: (place) => setState(() => _place = place),
      ),
      _Reasons(widget.fleet, person: widget.person.key, place: _place),
    ],
  );
}

class _Reasons extends StatelessWidget {
  const _Reasons(this.fleet, {required this.person, required this.place});

  final Fleet fleet;
  final String person, place;

  @override
  Widget build(BuildContext context) {
    final all = fleet.reasons(person, place, unixSeconds());
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (all.isEmpty)
          Text(
            place.startsWith('fleet:')
                ? 'Nothing on all of it. Choose a machine to see what they may do there.'
                : 'Nothing.',
            style: _AccessTableState._quiet,
          ),
        for (final (:section, :labels, :through) in all)
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(vertical: 8),
            decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 3,
              children: [
                Text.rich(
                  TextSpan(
                    text: section,
                    style: const TextStyle(fontWeight: FontWeight.w500),
                    children: [TextSpan(text: '   ${through.join(', ')}', style: _AccessTableState._quiet)],
                  ),
                ),
                if (labels.isNotEmpty) Text(labels.join(', '), style: _AccessTableState._quiet),
              ],
            ),
          ),
      ],
    );
  }
}
