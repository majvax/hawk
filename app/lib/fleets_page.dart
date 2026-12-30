import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'fleet_settings.dart';
import 'fleet_settings_block.dart';
import 'groups.dart';
import 'hand_over.dart';
import 'main.dart';
import 'own_permissions.dart';
import 'people.dart';
import 'permission_picker.dart';
import 'permissions.dart';
import 'proposals.dart';
import 'relay.dart';
import 'setup_files.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'waiting.dart';
import 'widgets.dart';

// Fleets inside fleets, with the machines, groups and people of each; a
// group's own page; and what someone may do somewhere, and why. As in
// dashboard/src/pages/Fleets.tsx.
//
// All of it is read from a top fleet's list, and changed by adding to that,
// signed here: what the list wouldn't take isn't offered, or is refused
// before it's sent.

/// What's open: a fleet, a group, or a new group that covers a fleet at first.
enum OpenKind { fleet, group, newGroup }

typedef Open = ({String top, OpenKind kind, String id});

/// What it takes for a fleet to be of any use to someone here.
const _uses = ['access.see', 'machines.add', 'machines.move', 'fleets.create', 'fleets.remove', 'config.change'];

bool _everything(String part) => true;

class FleetsPage extends StatefulWidget {
  const FleetsPage({
    super.key,
    required this.client,
    required this.account,
    required this.machines,
    required this.wide,
    required this.open,
    required this.onOpen,
    required this.onAdd,
  });

  final Client client;

  /// This one's address.
  final String account;
  final List<Machine> machines;
  final bool wide;

  /// Null for the first there is, or on a phone, for the list.
  final Open? open;
  final ValueChanged<Open?> onOpen;

  /// Adds a machine to the fleet with this name.
  final void Function({required String fleet, required String into, required String name}) onAdd;

  @override
  State<FleetsPage> createState() => _FleetsPageState();
}

class _FleetsPageState extends State<FleetsPage> {
  late final Timer _refresh;
  List<Fleet>? _fleets;
  String? _error;
  bool _busy = false;

  /// What was just signed is only proposed.
  bool _proposed = false;
  final _scroll = ScrollController();

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    _refresh = Timer.periodic(const Duration(seconds: 30), (_) => _load());
  }

  @override
  void didUpdateWidget(FleetsPage old) {
    super.didUpdateWidget(old);
    // One was put in a fleet, or is gone.
    String placed(FleetsPage page) => [for (final machine in page.machines) '${machine.id} ${machine.fleet}'].join();
    if (placed(old) != placed(widget)) unawaited(_load());
  }

  @override
  void dispose() {
    _refresh.cancel();
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final read = await widget.client.fleets();
      if (!mounted) return;
      setState(() {
        _fleets = read.all;
        if (read.problem case final problem?) _error = problem;
      });
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  /// Null if it didn't go through.
  Future<Made?> _run(Future<Made> Function() act) async {
    setState(() {
      _busy = true;
      _error = null;
      _proposed = false;
    });
    try {
      final made = await confirmed(context, widget.client, act);
      if (made != null) await _load();
      if (mounted) setState(() => _proposed = made == Made.proposed);
      // That's said at the top, with what was proposed.
      if (_proposed && _scroll.hasClients) {
        unawaited(_scroll.animateTo(0, duration: const Duration(milliseconds: 200), curve: Curves.easeOut));
      }
      return made;
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
      return null;
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// This account's own first, and of each only what they've any use for.
  List<({Fleet fleet, List<Node> nodes})> get _shown => [
    for (final fleet in _fleets ?? const <Fleet>[])
      if ([
            for (final node in fleet.tree)
              if (_uses.any((permission) => fleet.may('fleet:${node.id}', permission))) node,
          ]
          case final nodes when nodes.isNotEmpty)
        (fleet: fleet, nodes: nodes),
  ]..sort((a, b) => (a.fleet.mine ? 0 : 1) - (b.fleet.mine ? 0 : 1));

  void _open(Fleet fleet, OpenKind kind, String id) {
    setState(() {
      _error = null;
      if (id != widget.open?.id) _proposed = false;
    });
    widget.onOpen((top: fleet.id, kind: kind, id: id));
  }

  @override
  Widget build(BuildContext context) {
    final shown = _shown;
    final open = widget.open;
    final found = shown.where((one) => one.fleet.id == open?.top).firstOrNull;
    // What was open may be gone.
    final there = open != null && found != null
        ? open.kind == OpenKind.group
              ? found.fleet.group(open.id) != null
              : found.fleet.inner(open.id) != null
        : false;
    final first = found ?? shown.firstOrNull;
    final (Fleet, OpenKind, String)? current = there
        ? (found.fleet, open.kind, open.id)
        : first == null || !widget.wide
        ? null
        : (first.fleet, OpenKind.fleet, first.nodes.first.id);

    if (widget.wide) {
      return Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            width: 296,
            child: DecoratedBox(
              decoration: const BoxDecoration(
                color: Hawk.rail,
                border: Border(right: Hawk.hairline),
              ),
              child: ListView(padding: EdgeInsets.zero, children: _list(shown, current)),
            ),
          ),
          Expanded(child: _page(current, shown)),
        ],
      );
    }
    return current != null
        ? _page(current, shown)
        : ListView(padding: EdgeInsets.zero, children: [..._notes(shown), ..._list(shown, null)]);
  }

  Future<Made?> _change(Fleet fleet, String kind, List<(String, String)> fields) =>
      _run(() => widget.client.changeFleet(fleet: fleet.id, kind: kind, fields: fields));

  /// What went wrong, what's offered, and what to do when there's none.
  List<Widget> _notes(List<({Fleet fleet, List<Node> nodes})> shown) => [
    if (_error case final error?) Padding(padding: const EdgeInsets.all(14), child: ErrorNote(error)),
    if (_proposed) const Padding(padding: EdgeInsets.all(14), child: Said('$proposedText here.')),
    for (final fleet in _fleets ?? const <Fleet>[])
      if (fleet.offer?.to == fleet.me)
        OfferedBlock(
          fleet,
          key: ValueKey('offer of ${fleet.id}'),
          client: widget.client,
          busy: _busy,
          onChange: (kind, fields) async {
            final made = await _change(fleet, kind, fields);
            if (made != null && kind == 'take-over') _open(fleet, OpenKind.fleet, fleet.id);
            return made;
          },
        ),
    if (_fleets == null && _error == null)
      const Padding(
        padding: EdgeInsets.all(14),
        child: Text('Reading the lists…', style: TextStyle(color: Hawk.fg2)),
      ),
    if (_fleets != null && shown.isEmpty)
      Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 12,
          children: [
            Text('No fleet yet', style: Theme.of(context).textTheme.titleMedium),
            const Text(
              'A fleet holds machines, and other fleets. Groups say who may do what in it: a team for every machine, or '
              'for one office\'s.',
              style: TextStyle(color: Hawk.fg2, height: 1.5),
            ),
            HawkButton(
              'Start a fleet',
              look: Look.primary,
              onPressed: _busy
                  ? null
                  : () => _run(() async {
                      await widget.client.startFleet(email: widget.account);
                      return Made.now;
                    }),
            ),
          ],
        ),
      ),
  ];

  Widget _page((Fleet, OpenKind, String)? current, List<({Fleet fleet, List<Node> nodes})> shown) {
    if (current == null) return ListView(padding: EdgeInsets.zero, children: _notes(shown));
    final (fleet, kind, id) = current;
    Future<Made?> change(String kind, List<(String, String)> fields) => _change(fleet, kind, fields);
    void open(OpenKind kind, String id) => _open(fleet, kind, id);
    return ListView(
      key: ValueKey((kind, id)),
      controller: _scroll,
      padding: EdgeInsets.zero,
      children: [
        ..._notes(shown),
        if (kind == OpenKind.fleet)
          _FleetPane(
            client: widget.client,
            fleet: fleet,
            id: id,
            machines: widget.machines,
            busy: _busy,
            onChange: change,
            onOpen: open,
            onBack: widget.wide ? null : () => widget.onOpen(null),
            onAdd: () => widget.onAdd(fleet: fleet.id, into: id, name: fleet.nameOf(id)),
            onChanged: _load,
          )
        else
          _GroupPane(
            client: widget.client,
            fleet: fleet,
            group: kind == OpenKind.group ? fleet.group(id) : null,
            inside: id,
            machines: widget.machines,
            busy: _busy,
            onChange: change,
            onOpen: open,
            onBack: widget.wide ? null : () => widget.onOpen(null),
          ),
      ],
    );
  }

  List<Widget> _list(List<({Fleet fleet, List<Node> nodes})> shown, (Fleet, OpenKind, String)? current) => [
    for (final (:fleet, :nodes) in shown) ...[
      _Heading(fleet.mine ? 'Fleets' : fleet.ownerAddress),
      for (final node in nodes)
        _Item(
          node.name,
          count: node.all,
          depth: node.depth - nodes.map((node) => node.depth).reduce((a, b) => a < b ? a : b),
          selected: current?.$1 == fleet && current?.$2 != OpenKind.group && current?.$3 == node.id,
          onTap: () => _open(fleet, OpenKind.fleet, node.id),
        ),
      if (_groupsOf(fleet, nodes) case final groups when groups.isNotEmpty) ...[
        const _Heading('Groups'),
        for (final group in groups)
          _Item(
            group.name!,
            count: group.people.length,
            selected: current?.$2 == OpenKind.group && current?.$3 == group.id,
            onTap: () => _open(fleet, OpenKind.group, group.id),
          ),
      ],
    ],
  ];

  /// Those that reach something whose access they may see.
  static List<Group> _groupsOf(Fleet fleet, List<Node> nodes) {
    final seen = {
      for (final node in nodes)
        if (fleet.may('fleet:${node.id}', 'access.see'))
          for (final reaching in fleet.reaching('fleet:${node.id}')) reaching.group.id,
    };
    return [
      for (final group in fleet.groups)
        if (group.name != null)
          if (seen.contains(group.id) || group.covers.any((place) => fleet.may(place, 'access.see'))) group,
    ]..sort((a, b) => a.name!.toLowerCase().compareTo(b.name!.toLowerCase()));
  }
}

class _Heading extends StatelessWidget {
  const _Heading(this.text);

  final String text;

  @override
  Widget build(BuildContext context) => Padding(padding: const EdgeInsets.fromLTRB(12, 14, 12, 6), child: Label(text));
}

class _Item extends StatelessWidget {
  const _Item(this.name, {required this.count, required this.selected, required this.onTap, this.depth = 0});

  final String name;
  final int count, depth;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Semantics(
    selected: selected,
    button: true,
    child: Material(
      color: selected ? Hawk.raise : Colors.transparent,
      child: InkWell(
        onTap: onTap,
        child: Container(
          constraints: BoxConstraints(minHeight: Hawk.isTouch(context) ? 44 : 30),
          padding: EdgeInsets.only(left: 10 + depth * 16, right: 12),
          decoration: BoxDecoration(
            border: Border(left: BorderSide(color: selected ? Hawk.fg : Colors.transparent, width: 2)),
          ),
          child: Row(
            spacing: 10,
            children: [
              Expanded(child: Text(name, maxLines: 1, overflow: TextOverflow.ellipsis)),
              Text('$count', style: Hawk.mono.copyWith(fontSize: 12, color: Hawk.fg3)),
            ],
          ),
        ),
      ),
    ),
  );
}

/// The name at the top of a page, with what can be done with it.
class _Head extends StatelessWidget {
  const _Head(this.title, {required this.about, required this.onBack, this.actions = const []});

  final String title, about;
  final VoidCallback? onBack;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.fromLTRB(onBack == null ? 14 : 4, 8, 14, 8),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 10,
      children: [
        Row(
          children: [
            if (onBack != null)
              IconButton(onPressed: onBack, icon: const Icon(Icons.arrow_back, size: 20), tooltip: 'Fleets'),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 2,
                children: [
                  Text(
                    title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(context).textTheme.titleLarge,
                  ),
                  Text(about, style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg3)),
                ],
              ),
            ),
          ],
        ),
        if (actions.isNotEmpty)
          Padding(
            padding: EdgeInsets.only(left: onBack == null ? 0 : 10),
            child: Wrap(spacing: 8, runSpacing: 8, children: actions),
          ),
      ],
    ),
  );
}

/// One line of a list, with what can be done with it at its end.
class _Row extends StatelessWidget {
  const _Row({required this.children, this.end = const []});

  final List<Widget> children, end;

  @override
  Widget build(BuildContext context) => Container(
    width: double.infinity,
    padding: const EdgeInsets.symmetric(vertical: 8),
    decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
    child: Wrap(
      spacing: 16,
      runSpacing: 8,
      alignment: WrapAlignment.spaceBetween,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Wrap(spacing: 10, runSpacing: 6, crossAxisAlignment: WrapCrossAlignment.center, children: children),
        if (end.isNotEmpty) Wrap(spacing: 8, runSpacing: 8, children: end),
      ],
    ),
  );
}

const _quiet = TextStyle(color: Hawk.fg2);

String? _nameIn(List<Machine> machines, String id) => machines.where((machine) => machine.id == id).firstOrNull?.name;

String _machineName(List<Machine> machines, String id) =>
    _nameIn(machines, id) ?? 'Machine ${id.substring(0, id.length.clamp(0, 8))}';

// --- A fleet ------------------------------------------------------------------------

class _FleetPane extends StatefulWidget {
  const _FleetPane({
    required this.client,
    required this.fleet,
    required this.id,
    required this.machines,
    required this.busy,
    required this.onChange,
    required this.onOpen,
    required this.onBack,
    required this.onAdd,
    required this.onChanged,
  });

  final Client client;
  final Fleet fleet;
  final String id;
  final List<Machine> machines;
  final bool busy;
  final MakeChange onChange;
  final void Function(OpenKind kind, String id) onOpen;
  final VoidCallback? onBack;
  final VoidCallback onAdd;

  /// Reads the lists again.
  final Future<void> Function() onChanged;

  @override
  State<_FleetPane> createState() => _FleetPaneState();
}

class _FleetPaneState extends State<_FleetPane> {
  final _name = TextEditingController();

  /// Whether the name is for a new one inside, and not this one's. Null if
  /// neither is being named.
  bool? _inside;

  /// Whose permissions are shown, and where.
  String? _asking;
  final _answer = GlobalKey();
  late String _place = _here;

  Fleet get _fleet => widget.fleet;
  String get _here => 'fleet:${widget.id}';

  @override
  void initState() {
    super.initState();
    _name.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _startNaming({required bool inside}) => setState(() {
    _inside = inside;
    _name.text = inside ? '' : _fleet.nameOf(widget.id);
  });

  Future<void> _submitName() async {
    final name = _name.text.trim();
    if (name.isEmpty) return;
    final done = _inside!
        ? await widget.onChange('add-fleet', [('id', widget.client.newId()), ('name', name), ('parent', widget.id)])
        : await widget.onChange('rename-fleet', [('id', widget.id), ('name', name)]);
    if (done != null && mounted) setState(() => _inside = null);
  }

  Future<void> _remove(String parent) async {
    if (await widget.onChange('remove-fleet', [('id', widget.id)]) != null) {
      widget.onOpen(OpenKind.fleet, parent);
    }
  }

  @override
  Widget build(BuildContext context) {
    final (fleet, id, busy) = (_fleet, widget.id, widget.busy);
    final (name, parent) = (fleet.nameOf(id), fleet.inner(id)?.parent);
    final own = [
      for (final machine in fleet.machines)
        if (machine.fleet == id) machine.id,
    ]..sort((a, b) => _machineName(widget.machines, a).compareTo(_machineName(widget.machines, b)));
    final inside = fleet.fleets.any((inner) => inner.parent == id);
    final all = fleet.machinesIn(id).length;
    final machines = {for (final machine in widget.machines) machine.id: machine};
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Head(
          name,
          about: '${parent == null ? '' : '${fleet.pathOf(parent)} · '}${counted(all, 'machine')}',
          onBack: widget.onBack,
          actions: [
            if (fleet.may(_here, 'machines.add'))
              HawkButton('Add a machine', look: Look.accent, onPressed: busy ? null : widget.onAdd),
            if (fleet.may(_here, 'fleets.create'))
              HawkButton('New fleet inside', onPressed: () => _startNaming(inside: true)),
            if (fleet.may('fleet:${parent ?? id}', 'fleets.create'))
              HawkButton('Rename', onPressed: () => _startNaming(inside: false)),
            if (parent != null && !inside && own.isEmpty && fleet.may(_here, 'fleets.remove'))
              ConfirmButton('Remove', confirm: 'Remove $name?', onConfirm: busy ? null : () => _remove(parent)),
          ],
        ),
        Padding(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (_inside case final isNew?) _naming(isNew ? 'A new fleet in $name' : 'Rename $name', isNew),
              ProposalsBlock(
                fleet,
                busy: busy,
                nameOfMachine: (id) => _machineName(widget.machines, id),
                onChange: widget.onChange,
              ),
              WaitingBlock([for (final id in fleet.machinesIn(id)) ?machines[id]]),
              Block(
                'Machines',
                children: [
                  if (own.isEmpty)
                    Text(inside ? 'None of its own; the fleets inside have theirs.' : 'None yet.', style: _quiet),
                  for (final machine in own) _machine(machine),
                ],
              ),
              if (fleet.may(_here, 'machines.add'))
                SetupFilesBlock(
                  fleet,
                  key: ValueKey('files $id'),
                  id: id,
                  client: widget.client,
                  busy: busy,
                  onChange: widget.onChange,
                  onChanged: widget.onChanged,
                ),
              if (fleet.may(_here, 'access.see')) ...[
                _groups(),
                OwnPermissionsBlock(
                  fleet,
                  client: widget.client,
                  place: _here,
                  name: name,
                  busy: busy,
                  onChange: widget.onChange,
                ),
                _people(),
                if (_asking case final person?) _whatCan(person),
              ],
              FleetSettingsBlock(
                client: widget.client,
                fleet: fleet,
                id: id,
                busy: busy,
                onSave: (settings) => widget.onChange('settings', [('id', id), ('settings', writeSettings(settings))]),
              ),
              if (parent == null) ...[
                SecondPersonBlock(fleet, client: widget.client, busy: busy, onChange: widget.onChange),
                HandOverBlock(fleet, client: widget.client, busy: busy, onChange: widget.onChange),
              ],
            ],
          ),
        ),
      ],
    );
  }

  Widget _naming(String title, bool isNew) => Block(
    title,
    children: [
      ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 420),
        child: Field(
          label: 'Name',
          hint: 'Paris',
          controller: _name,
          autofocus: true,
          last: true,
          onSubmitted: _submitName,
        ),
      ),
      Wrap(
        spacing: 8,
        children: [
          HawkButton(
            isNew ? 'Create' : 'Save',
            look: Look.primary,
            onPressed: widget.busy || _name.text.trim().isEmpty ? null : _submitName,
          ),
          HawkButton('Cancel', look: Look.ghost, onPressed: () => setState(() => _inside = null)),
        ],
      ),
    ],
  );

  Widget _machine(String id) {
    final machine = widget.machines.where((machine) => machine.id == id).firstOrNull;
    final targets = [
      if (_fleet.may(_here, 'machines.move'))
        for (final node in _fleet.tree)
          if (node.id != widget.id && _fleet.may('fleet:${node.id}', 'machines.move')) node.id,
    ];
    return _Row(
      end: [
        if (targets.isNotEmpty)
          Select<String?>(
            label: 'Move ${_machineName(widget.machines, id)} to another fleet',
            options: [(null, 'Move to…'), for (final target in targets) (target, _fleet.pathOf(target))],
            value: null,
            onChanged: widget.busy
                ? null
                : (into) {
                    if (into != null) unawaited(widget.onChange('move-machine', [('id', id), ('into', into)]));
                  },
          ),
      ],
      children: [
        if (machine != null) Dot(machine.online ? Hawk.ok : Hawk.idle),
        Text(_machineName(widget.machines, id)),
      ],
    );
  }

  Widget _groups() {
    final groups = _fleet.reaching(_here);
    return Block(
      'Groups',
      children: [
        if (groups.isEmpty) const Text('None. A group lets people in, all with the same permissions.', style: _quiet),
        for (final (:group, :from) in groups)
          _Row(
            end: [HawkButton('Open', small: true, onPressed: () => widget.onOpen(OpenKind.group, group.id))],
            children: [
              Text(group.name!, style: const TextStyle(fontWeight: FontWeight.w500)),
              if (from != null) Tag('From ${_fleet.nameOf(from)}'),
              Text(
                '${summary(group.permissions)}   ${counted(group.people.length, 'person', 'people')}',
                style: _quiet,
              ),
            ],
          ),
        if (_fleet.may(_here, 'access.groups'))
          HawkButton('New group', onPressed: () => widget.onOpen(OpenKind.newGroup, widget.id)),
      ],
    );
  }

  Widget _people() => Block(
    'People',
    children: [
      for (final (:key, :address, :through) in _fleet.peopleAt(_here, unixSeconds()))
        _Row(
          end: [
            HawkButton(
              key == _fleet.me ? 'What can you do here?' : 'What can they do here?',
              small: true,
              onPressed: () => _ask(_asking == key ? null : key),
            ),
          ],
          children: [
            Text(address, style: const TextStyle(fontWeight: FontWeight.w500)),
            if (key == _fleet.me) const Tag('You'),
            Text(through.join(', '), style: _quiet),
          ],
        ),
    ],
  );

  void _ask(String? person) {
    setState(() {
      _asking = person;
      _place = _here;
    });
    // It opens below everyone, which can be off the screen.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_answer.currentContext case final context?) unawaited(Scrollable.ensureVisible(context));
    });
  }

  /// On the fleet, or on one machine in it.
  Widget _whatCan(String person) {
    final place = _fleet.has(_place) ? _place : _here;
    final address = person == _fleet.owner
        ? _fleet.ownerAddress
        : [
            for (final group in _fleet.groups)
              for (final member in group.people)
                if (member.person == person) member.address,
          ].firstOrNull;
    final inside = [for (final id in _fleet.machinesIn(widget.id)) (id: id, name: _machineName(widget.machines, id))]
      ..sort((a, b) => a.name.compareTo(b.name));
    final all = _fleet.reasons(person, place, unixSeconds());
    return Block(
      key: _answer,
      person == _fleet.me ? 'What can you do here?' : 'What can $address do here?',
      children: [
        Select(
          label: 'On',
          options: [
            (_here, 'All of ${_fleet.nameOf(widget.id)}'),
            for (final (:id, :name) in inside) ('machine:$id', name),
          ],
          value: place,
          onChanged: (place) => setState(() => _place = place),
        ),
        if (all.isEmpty) const Text('Nothing.', style: _quiet),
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
                    children: [TextSpan(text: '   ${through.join(', ')}', style: _quiet)],
                  ),
                ),
                if (labels.isNotEmpty) Text(labels.join(', '), style: _quiet),
              ],
            ),
          ),
        const Prose('What a machine doesn\'t have, or its config leaves out, nobody can do there.'),
        HawkButton('Close', small: true, onPressed: () => _ask(null)),
      ],
    );
  }
}

// --- A group ------------------------------------------------------------------------

class _GroupPane extends StatefulWidget {
  const _GroupPane({
    required this.client,
    required this.fleet,
    required this.group,
    required this.inside,
    required this.machines,
    required this.busy,
    required this.onChange,
    required this.onOpen,
    required this.onBack,
  });

  final Client client;
  final Fleet fleet;

  /// Null for a new one, which covers the fleet [inside] at first.
  final Group? group;
  final String inside;
  final List<Machine> machines;
  final bool busy;
  final MakeChange onChange;
  final void Function(OpenKind kind, String id) onOpen;
  final VoidCallback? onBack;

  @override
  State<_GroupPane> createState() => _GroupPaneState();
}

class _GroupPaneState extends State<_GroupPane> {
  /// How many single machines are listed before there's something to find them
  /// by.
  static const _shown = 50;

  late final _name = TextEditingController(text: widget.group?.name);
  final _find = TextEditingController();
  late List<String> _permissions = widget.group?.permissions ?? sets.first.$2;
  late Set<String> _covers = {...?widget.group?.covers, if (widget.group == null) 'fleet:${widget.inside}'};
  late bool _single = _covers.any((place) => place.startsWith('machine:'));

  Fleet get _fleet => widget.fleet;

  @override
  void initState() {
    super.initState();
    for (final text in [_name, _find]) {
      text.addListener(() => setState(() {}));
    }
  }

  @override
  void dispose() {
    _name.dispose();
    _find.dispose();
    super.dispose();
  }

  Future<void> _submit(List<String> covers) async {
    final group = widget.group;
    final id = group?.id ?? widget.client.newId();
    final made = await widget.onChange('group', _fields(id, covers));
    if (made == Made.now) widget.onOpen(OpenKind.group, id);
    // It is still what it was.
    if (made == Made.proposed && group != null && mounted) {
      setState(() {
        _name.text = group.name ?? '';
        _permissions = group.permissions;
        _covers = {...group.covers};
      });
    }
  }

  List<(String, String)> _fields(String id, List<String> covers) => [
    ('id', id),
    ('name', _name.text.trim()),
    ('permissions', _permissions.join(',')),
    ('covers', covers.join(',')),
  ];

  @override
  Widget build(BuildContext context) {
    final group = widget.group;
    // One it covered may be gone since.
    final covers = [..._covers.where(_fleet.has)];
    final name = _name.text.trim();
    final changed =
        group == null || name != group.name || !same(_permissions, group.permissions) || !same(covers, group.covers);
    final mayChange = group == null || _fleet.gives('access.groups', group.id, [group.given], null);
    final allowed = _fleet.gives('access.groups', group?.id, [
      group?.given,
      (permissions: _permissions, covers: covers),
    ], null);
    final count = group?.people.length ?? 0;
    final who = count == 0 ? 'whoever is put in it' : counted(count, 'person', 'people');
    final complete = name.isNotEmpty && _permissions.isNotEmpty && covers.isNotEmpty;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Head(
          group?.name ?? 'New group',
          about: group == null
              ? 'People in it all have the same permissions'
              : '${summary(group.permissions)} on '
                    '${_fleet.coversText(group.covers, (id) => _nameIn(widget.machines, id))}',
          onBack: widget.onBack,
          actions: [
            if (group != null && mayChange)
              ConfirmButton(
                'Remove',
                confirm: count == 0 ? 'Remove it?' : 'Take it from $who?',
                onConfirm: widget.busy ? null : () => unawaited(widget.onChange('remove-group', [('id', group.id)])),
              ),
          ],
        ),
        Padding(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (group != null)
                ProposalsBlock(
                  _fleet,
                  busy: widget.busy,
                  nameOfMachine: (id) => _machineName(widget.machines, id),
                  onChange: widget.onChange,
                  only: (proposal) => proposal.fields['group'] == group.id || proposal.fields['id'] == group.id,
                ),
              if (group != null)
                _GroupPeople(
                  client: widget.client,
                  fleet: _fleet,
                  group: group,
                  busy: widget.busy,
                  onChange: widget.onChange,
                ),
              if (!mayChange)
                Block(
                  'What it may do',
                  children: [
                    Said(said(who, group.permissions, _fleet.machinesOf(group.id, group.covers).length)),
                    const Prose(
                      'You can\'t change it: that takes "Change groups", and all that it may do, everywhere it reaches.',
                    ),
                  ],
                )
              else
                Block(
                  group == null ? 'The group' : 'What it is',
                  children: [
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 420),
                      child: Field(
                        label: 'Name',
                        hint: 'Technicians',
                        controller: _name,
                        last: true,
                        onSubmitted: () {},
                      ),
                    ),
                    const Label('Covers'),
                    ..._coverFields(covers),
                    ?_keptOut(covers),
                    PermissionPicker(
                      value: _permissions,
                      fits: _everything,
                      most: _fleet.mine ? null : _fleet.mostAt(covers),
                      wide: covers.any((place) => place.startsWith('fleet:')),
                      onChanged: (permissions) => setState(() => _permissions = permissions),
                    ),
                    if (_permissions.isNotEmpty && covers.isNotEmpty && changed)
                      Said(said(who, _permissions, _fleet.machinesOf(group?.id, covers).length)),
                    TakesAnother.change(
                      widget.client,
                      _fleet,
                      'group',
                      group == null || !changed || !allowed || !complete ? null : _fields(group.id, covers),
                    ),
                    if (!allowed && covers.isNotEmpty)
                      const Text(
                        'You can\'t give more than you have yourself, or anywhere you may not change groups.',
                        style: TextStyle(color: Hawk.warn),
                      ),
                    Wrap(
                      spacing: 8,
                      children: [
                        HawkButton(
                          widget.busy
                              ? 'Signing…'
                              : group == null
                              ? 'Create the group'
                              : 'Save',
                          look: Look.primary,
                          onPressed: widget.busy || !changed || !allowed || !complete ? null : () => _submit(covers),
                        ),
                        if (group == null)
                          HawkButton(
                            'Cancel',
                            look: Look.ghost,
                            onPressed: () => widget.onOpen(OpenKind.fleet, widget.inside),
                          ),
                      ],
                    ),
                  ],
                ),
            ],
          ),
        ),
      ],
    );
  }

  Widget? _keptOut(List<String> covers) {
    final names = [
      for (final place in _fleet.keptOutOf(widget.group?.id, covers))
        if (place.substring(place.indexOf(':') + 1) case final id)
          place.startsWith('fleet:') ? _fleet.nameOf(id) : _machineName(widget.machines, id),
    ]..sort();
    if (names.isEmpty) return null;
    return Prose(
      'It doesn\'t reach ${names.length > 3 ? '${names.length} places' : listed(names)} in there, with only permissions '
      'of ${names.length == 1 ? 'its' : 'their'} own.',
    );
  }

  /// Fleets, each with all that's in it, and single machines.
  List<Widget> _coverFields(List<String> covers) {
    bool allowed(String place) => covers.contains(place) || _fleet.may(place, 'access.groups');
    Widget tick(String place, String name, {int depth = 0, String? hint}) {
      // In a fleet above that's ticked: it goes with that.
      final within = !covers.contains(place) && _fleet.reaches(widget.group?.id, covers, place);
      return Padding(
        padding: EdgeInsets.only(left: depth * 18),
        child: Check(
          name,
          hint: hint,
          value: covers.contains(place) || within,
          onChanged: within || !allowed(place)
              ? null
              : (on) => setState(() => _covers = on ? {...covers, place} : ({...covers}..remove(place))),
        ),
      );
    }

    final wanted = _find.text.trim().toLowerCase();
    final machines = [
      for (final machine in _fleet.machines)
        if ((id: machine.id, name: _machineName(widget.machines, machine.id)) case final one)
          if (covers.contains('machine:${one.id}') ||
              (allowed('machine:${one.id}') && one.name.toLowerCase().contains(wanted)))
            one,
    ];
    int chosen(String id) => covers.contains('machine:$id') ? 0 : 1;
    machines.sort((a, b) {
      final first = chosen(a.id) - chosen(b.id);
      return first != 0 ? first : a.name.compareTo(b.name);
    });
    return [
      Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final node in _fleet.tree)
            tick('fleet:${node.id}', '${node.name}  (${counted(node.all, 'machine')})', depth: node.depth),
        ],
      ),
      if (_fleet.machines.isNotEmpty)
        HawkButton(
          _single ? 'Hide single machines' : 'Single machines…',
          small: true,
          look: Look.ghost,
          onPressed: () => setState(() => _single = !_single),
        ),
      if (_single) ...[
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Entry(controller: _find, label: 'Find a machine', hint: 'Find a machine'),
        ),
        Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final (:id, :name) in machines.take(_shown))
              tick('machine:$id', name, hint: _fleet.pathOf(_fleet.fleetOf(id)!)),
            if (machines.length > _shown) Text('${machines.length - _shown} more: type a name.', style: _quiet),
          ],
        ),
      ],
    ];
  }
}

class _GroupPeople extends StatefulWidget {
  const _GroupPeople({
    required this.client,
    required this.fleet,
    required this.group,
    required this.busy,
    required this.onChange,
  });

  final Client client;
  final Fleet fleet;
  final Group group;
  final bool busy;
  final MakeChange onChange;

  @override
  State<_GroupPeople> createState() => _GroupPeopleState();
}

class _GroupPeopleState extends State<_GroupPeople> {
  final _email = TextEditingController();
  Term _term = const Term();

  /// The one the form is about, if it isn't somebody new.
  Member? _editing;
  String? _problem;
  KeyChanged? _changed;

  @override
  void initState() {
    super.initState();
    _email.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _email.dispose();
    super.dispose();
  }

  void _reset() => setState(() {
    _editing = null;
    _email.clear();
    _term = const Term();
  });

  Future<void> _submit() async {
    final email = _email.text.trim().toLowerCase();
    final (editing, group) = (_editing, widget.group);
    if (email.isEmpty) return setState(() => _problem = 'Enter the email of their account.');
    setState(() => _problem = null);
    try {
      final (:from, :until) = _term.limits;
      if (!widget.fleet.gives('access.people', group.id, [group.given], until)) {
        throw 'They can\'t be in it for longer than you have all this yourself.';
      }
      final (:address, :key) = editing == null
          ? await personBy(widget.client, email)
          : (address: editing.address, key: editing.person);
      if (key == widget.fleet.owner) throw 'That\'s the fleet\'s owner, who may do everything already.';
      final done = await widget.onChange('put', _fields(key, address, (from: from, until: until)));
      if (done != null && mounted) _reset();
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _problem = describe(error);
        if (error is KeyChanged) _changed = error;
      });
    }
  }

  List<(String, String)> _fields(String person, String address, Limits limits) => [
    ('group', widget.group.id),
    ('person', person),
    ('address', address),
    ('from', '${limits.from ?? '-'}'),
    ('until', '${limits.until ?? '-'}'),
  ];

  /// Beside the form; dates that don't fit are said on saving.
  List<(String, String)>? get _asked {
    if (_email.text.trim().isEmpty) return null;
    try {
      // Whose key it is doesn't matter yet: the owner is in no group.
      return _fields(_editing?.person ?? widget.fleet.owner, _email.text.trim(), _term.limits);
    } catch (_) {
      return null;
    }
  }

  @override
  Widget build(BuildContext context) {
    final (group, editing, now) = (widget.group, _editing, unixSeconds());
    final may = widget.fleet.gives('access.people', group.id, [group.given], now);
    final people = [...group.people]..sort((a, b) => a.address.compareTo(b.address));
    final email = _email.text.trim();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Block(
          'People',
          children: [
            if (people.isEmpty) const Text('Nobody yet.', style: _quiet),
            for (final member in people)
              _Row(
                end: [
                  if (may) ...[
                    HawkButton(
                      'Change',
                      small: true,
                      onPressed: widget.busy
                          ? null
                          : () => setState(() {
                              _editing = member;
                              _email.text = member.address;
                              _term = Term.asItIs((from: member.from, until: member.until));
                            }),
                    ),
                    ConfirmButton(
                      'Take out',
                      confirm: 'Confirm',
                      small: true,
                      onConfirm: widget.busy
                          ? null
                          : () => unawaited(widget.onChange('take', [('group', group.id), ('person', member.person)])),
                    ),
                  ],
                ],
                children: [
                  Text(member.address, style: const TextStyle(fontWeight: FontWeight.w500)),
                  if (member.person == widget.fleet.me) const Tag('You'),
                  ...knownKey(widget.client, member.address, member.person),
                  if (member.from case final from? when from > now) const Tag('Scheduled'),
                  if (member.until case final until? when until <= now) const Tag('Over'),
                  Text(switch (describeLimits(from: member.from, until: member.until)) {
                    '' => 'until taken out',
                    final limits => limits,
                  }, style: Hawk.mono.copyWith(fontSize: 11, color: Hawk.fg2)),
                ],
              ),
          ],
        ),
        if (_problem case final problem?)
          Padding(padding: const EdgeInsets.only(bottom: 16), child: ErrorNote(problem)),
        if (_changed case final changed?)
          KeyChangedBlock(
            changed,
            client: widget.client,
            onDone: (trusted) => setState(() {
              _changed = null;
              if (trusted) _problem = null;
            }),
          ),
        if (may)
          Block(
            editing == null ? 'Put someone in it' : 'Change for how long ${editing.address} is in it',
            children: [
              if (editing == null)
                ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 420),
                  child: Field(
                    label: 'Account email',
                    hint: 'name@example.com',
                    controller: _email,
                    keyboard: TextInputType.emailAddress,
                    last: true,
                    onSubmitted: _submit,
                  ),
                ),
              TermFields(_term, onChanged: (term) => setState(() => _term = term)),
              if (email.isNotEmpty)
                Said(said(email, group.permissions, widget.fleet.machinesOf(group.id, group.covers).length)),
              TakesAnother.change(widget.client, widget.fleet, 'put', _asked),
              Wrap(
                spacing: 8,
                children: [
                  HawkButton(
                    widget.busy
                        ? 'Signing…'
                        : editing == null
                        ? 'Put in the group'
                        : 'Save',
                    look: Look.primary,
                    onPressed: widget.busy ? null : _submit,
                  ),
                  if (editing != null) HawkButton('Cancel', look: Look.ghost, onPressed: _reset),
                ],
              ),
            ],
          ),
      ],
    );
  }
}
