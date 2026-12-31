import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'groups.dart';
import 'main.dart';
import 'own_permissions.dart';
import 'people.dart';
import 'permissions.dart';
import 'proposals.dart';
import 'relay.dart';
import 'share_form.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'waiting.dart';
import 'widgets.dart';

// Who a machine is shared with, for those who may see or change it, as in
// dashboard/src/pages/MachineAccess.tsx.
//
// Every share is a change to the fleet's list that's signed here, and so is
// taking one back: the machine reads that list itself, so the relay can't let
// anyone in. A person's key is kept the first time it's seen, and another one
// later is refused until it's been checked with them.

class SharingPanel extends StatefulWidget {
  const SharingPanel({super.key, required this.client, required this.machine});

  final Client client;
  final Machine machine;

  @override
  State<SharingPanel> createState() => _SharingPanelState();
}

class _SharingPanelState extends State<SharingPanel> {
  late final Timer _refresh;
  List<Share>? _shares;

  /// The one it's in, with the groups that reach it.
  Fleet? _list;
  String? _error;
  bool _busy = false;

  /// What was just signed is only proposed.
  bool _proposed = false;

  /// The one the form is about, if it isn't a new one.
  Share? _editing;

  /// How many were, to start the form anew.
  int _done = 0;
  final _formKey = GlobalKey();
  final _noteKey = GlobalKey();

  Client get _client => widget.client;
  String get _fleet => widget.machine.fleet!;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    // Shares get used up, and are changed on other devices.
    _refresh = Timer.periodic(const Duration(seconds: 30), (_) => _load());
  }

  @override
  void dispose() {
    _refresh.cancel();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final shares = await _client.shares(fleet: _fleet, machine: widget.machine.id);
      final fleets = await _client.fleets();
      if (!mounted) return;
      setState(() {
        _shares = shares;
        _list = fleets.all.where((fleet) => fleet.id == _fleet).firstOrNull;
      });
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  /// Null if it wasn't done.
  Future<Made?> _run(Future<Made> Function() act) async {
    setState(() {
      _busy = true;
      _error = null;
      _proposed = false;
    });
    try {
      final made = await confirmed(context, _client, act);
      if (made != null) await _load();
      if (made != null) _said(made);
      return made;
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
      return null;
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _said(Made made) {
    if (!mounted) return;
    setState(() => _proposed = made == Made.proposed);
    if (!_proposed) return;
    // That's said at the top, with what was proposed.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_noteKey.currentContext case final note?) unawaited(Scrollable.ensureVisible(note));
    });
  }

  Future<Made?> _change(String kind, List<(String, String)> fields) =>
      _run(() => _client.changeFleet(fleet: _fleet, kind: kind, fields: fields));

  Future<Made?> _give(Share share) =>
      _run(() => _client.share(fleet: _fleet, machine: widget.machine.id, share: share));

  Future<Made?> _revoke(Share share) => _run(() async {
    await _client.unshare(fleet: _fleet, share: share.id);
    return Made.now;
  });

  /// Pushes a temporary share's end back by an hour, from now if it's over.
  Future<Made?> _extend(Share share) {
    final end = share.until!;
    final now = unixSeconds();
    return _give(_as(share, until: (end > now ? end : now) + 3600));
  }

  static Share _as(Share share, {required int until}) => Share(
    id: share.id,
    person: share.person,
    address: share.address,
    permissions: share.permissions,
    from: share.from,
    until: until,
    once: share.once,
    used: share.used,
  );

  /// Opens the form with a share's terms.
  void _edit(Share share) {
    setState(() {
      _editing = share;
      _error = null;
    });
    final form = _formKey.currentContext;
    if (form != null) unawaited(Scrollable.ensureVisible(form, duration: const Duration(milliseconds: 200)));
  }

  String get _place => 'machine:${widget.machine.id}';

  bool _mayChange(Share share) =>
      _list?.gives('access.share', share.id, [_list?.group(share.id)?.given], unixSeconds()) ?? widget.machine.mine;

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final shares = _shares;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_error case final error?) Padding(padding: const EdgeInsets.only(bottom: 16), child: ErrorNote(error)),
        if (_proposed)
          Padding(
            key: _noteKey,
            padding: const EdgeInsets.only(bottom: 16),
            child: const Said('$proposedText here and under Fleets.'),
          ),
        if (_list case final fleet?)
          ProposalsBlock(
            fleet,
            busy: _busy,
            nameOfMachine: (_) => widget.machine.name,
            only: (proposal) => proposal.fields['machine'] == widget.machine.id || proposal.fields['place'] == _place,
            onChange: _change,
          ),
        WaitingBlock([widget.machine], one: true),
        Block(
          'Shared with',
          children: [
            if (shares == null && _error == null) const Text('Loading…', style: TextStyle(color: Hawk.fg2)),
            if (shares != null && shares.isEmpty)
              Text(
                widget.machine.mine ? 'Only you. Share it below.' : 'Shared with nobody by itself.',
                style: const TextStyle(color: Hawk.fg2),
              ),
            for (final share in shares ?? const <Share>[]) _entry(share),
          ],
        ),
        if (_list?.reaching(_place) case final groups? when groups.isNotEmpty) _groups(groups),
        if (_list case final fleet? when widget.machine.may('access.see'))
          OwnPermissionsBlock(
            fleet,
            client: _client,
            place: _place,
            name: widget.machine.name,
            busy: _busy,
            onChange: _change,
          ),
        if (_list case final fleet? when widget.machine.may('access.share')) _form(fleet),
      ],
    );
  }

  Widget _groups(List<Reaching> groups) => Block(
    'Groups that reach it',
    children: [
      for (final (:group, :from) in groups)
        Text.rich(
          TextSpan(
            text: group.name,
            children: [
              TextSpan(
                text: [
                  '',
                  summary(group.permissions, widget.machine.hasPart),
                  counted(group.people.length, 'person', 'people'),
                  from == null ? 'this machine' : 'through ${_list!.nameOf(from)}',
                ].join('   '),
                style: const TextStyle(color: Hawk.fg2),
              ),
            ],
          ),
        ),
      const Prose('Change them on the Fleets page.'),
    ],
  );

  Widget _entry(Share share) {
    final limits = describeLimits(from: share.from, until: share.until, once: share.once);
    final over = share.used || (share.until != null && share.until! <= unixSeconds());
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(border: Border.all(color: Hawk.line)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 10,
        children: [
          Wrap(
            spacing: 10,
            runSpacing: 6,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(share.address, style: const TextStyle(fontWeight: FontWeight.w500)),
              ...knownKey(_client, share.address, share.person),
              if (share.from case final from? when from > unixSeconds()) const Tag('Scheduled'),
              if (over) const Tag('Over'),
            ],
          ),
          Tooltip(
            message: share.permissions.join(', '),
            child: Text.rich(
              TextSpan(
                text: summary(share.permissions, widget.machine.hasPart),
                children: [
                  TextSpan(
                    text: '   ${limits.isEmpty ? 'until revoked' : limits}',
                    style: Hawk.mono.copyWith(fontSize: 11, color: Hawk.fg2),
                  ),
                ],
              ),
            ),
          ),
          if (_mayChange(share))
            Wrap(
              spacing: 8,
              runSpacing: 8,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                HawkButton('Change', small: true, onPressed: _busy ? null : () => _edit(share)),
                if (share.until != null)
                  HawkButton('+1 h', small: true, onPressed: _busy ? null : () => _extend(share)),
                ConfirmButton('Revoke', confirm: 'Confirm', small: true, onConfirm: () => _revoke(share)),
              ],
            ),
        ],
      ),
    );
  }

  Widget _form(Fleet fleet) {
    final editing = _editing;
    final machine = widget.machine;
    return Block(
      key: _formKey,
      editing == null ? 'Share with someone' : 'Change what ${editing.address} may do',
      children: [
        ShareForm(
          key: ValueKey((editing?.id, _done)),
          client: _client,
          fleet: fleet,
          targets: [(id: machine.id, name: machine.name, machine: machine)],
          before: editing,
          onChanged: _load,
          onDone: (made) {
            setState(() {
              _editing = null;
              _done++;
            });
            _said(made);
          },
          actions: [
            if (editing != null)
              HawkButton('Cancel', look: Look.ghost, onPressed: () => setState(() => _editing = null)),
          ],
        ),
        const Prose(
          'They need an account on this relay first. The machine checks each share itself, and what it allows still has '
          'the last word. Access that runs out ends a live view too; one visit only is over once they leave.',
        ),
      ],
    );
  }
}
