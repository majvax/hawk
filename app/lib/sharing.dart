import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'groups.dart';
import 'main.dart';
import 'own_permissions.dart';
import 'people.dart';
import 'permission_picker.dart';
import 'permissions.dart';
import 'proposals.dart';
import 'relay.dart';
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
  final _email = TextEditingController();
  late final Timer _refresh;
  List<Share>? _shares;

  /// The one it's in, with the groups that reach it.
  Fleet? _list;
  String? _error;
  bool _busy = false;

  /// What was just signed is only proposed.
  bool _proposed = false;

  KeyChanged? _changed;

  /// The one the form is about, if it isn't a new one.
  Share? _editing;
  late List<String> _permissions = _usual;
  Term _term = const Term();
  bool _once = false;
  final _formKey = GlobalKey();
  final _noteKey = GlobalKey();

  Client get _client => widget.client;
  String get _fleet => widget.machine.fleet!;

  /// To start from: without a screen there's nothing to view.
  List<String> get _usual => firstSet(widget.machine.hasPart);

  @override
  void initState() {
    super.initState();
    _email.addListener(() => setState(() {}));
    unawaited(_load());
    // Shares get used up, and are changed on other devices.
    _refresh = Timer.periodic(const Duration(seconds: 30), (_) => _load());
  }

  @override
  void dispose() {
    _refresh.cancel();
    _email.dispose();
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
      if (mounted) setState(() => _proposed = made == Made.proposed);
      // That's said at the top, with what was proposed.
      if (_proposed) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (_noteKey.currentContext case final note?) unawaited(Scrollable.ensureVisible(note));
        });
      }
      return made;
    } catch (error) {
      if (mounted) {
        setState(() {
          _error = describe(error);
          if (error is KeyChanged) _changed = error;
        });
      }
      return null;
    } finally {
      if (mounted) setState(() => _busy = false);
    }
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

  void _reset() => setState(() {
    _editing = null;
    _email.clear();
    _permissions = _usual;
    _term = const Term();
    _once = false;
  });

  /// Opens the form with a share's terms.
  void _edit(Share share) {
    setState(() {
      _editing = share;
      _email.text = share.address;
      _permissions = share.permissions;
      _term = Term.asItIs((from: share.from, until: share.until));
      _once = share.once;
      _error = null;
    });
    final form = _formKey.currentContext;
    if (form != null) unawaited(Scrollable.ensureVisible(form, duration: const Duration(milliseconds: 200)));
  }

  Future<void> _submit() async {
    final email = _email.text.trim().toLowerCase();
    if (email.isEmpty) return setState(() => _error = 'Enter the email of their account.');
    final Limits limits;
    try {
      limits = _term.limits;
    } catch (error) {
      return setState(() => _error = describe(error));
    }
    if (_permissions.isEmpty) return setState(() => _error = 'Tick what they may do.');
    final editing = _editing;
    if (_list case final fleet?) {
      final before = editing == null ? null : fleet.group(editing.id)?.given;
      if (!fleet.gives('access.share', editing?.id, [
        before,
        (permissions: _permissions, covers: [_place]),
      ], limits.until)) {
        return setState(() => _error = 'That\'s more than you have here yourself, or for longer.');
      }
    }
    final (permissions, once) = (_permissions, _once);
    final done = await _run(() async {
      final (:address, :key) = await personBy(_client, email);
      // One share for each person: another takes its place.
      final before = editing ?? _shares?.where((share) => share.address == address).firstOrNull;
      return _client.share(
        fleet: _fleet,
        machine: widget.machine.id,
        share: Share(
          id: before?.id ?? _client.newId(),
          person: key,
          address: address,
          permissions: permissions,
          from: limits.from,
          until: limits.until,
          once: once,
          used: false,
        ),
      );
    });
    if (done != null && mounted) _reset();
  }

  /// Beside the form; what doesn't fit is said on saving.
  Widget _takesAnother(Fleet fleet) {
    final email = _email.text.trim().toLowerCase();
    Share? share;
    try {
      final before = _editing ?? _shares?.where((share) => share.address == email).firstOrNull;
      final limits = _term.limits;
      if (email.isNotEmpty && _permissions.isNotEmpty) {
        share = Share(
          id: before?.id ?? 'new',
          // Whose key it is doesn't matter yet: the owner has no share.
          person: before?.person ?? fleet.owner,
          address: email,
          permissions: _permissions,
          from: limits.from,
          until: limits.until,
          once: _once,
          used: false,
        );
      }
    } catch (_) {
      // The dates.
    }
    return TakesAnother(
      fleet,
      about: share == null
          ? null
          : [share.id, share.address, ...share.permissions, share.from, share.until, share.once].join(' '),
      ask: () => _client.shareTakesAnother(fleet: _fleet, machine: widget.machine.id, share: share!),
    );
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
        if (_changed case final changed?)
          KeyChangedBlock(
            changed,
            client: _client,
            onDone: (trusted) => setState(() {
              _changed = null;
              if (trusted) _error = null;
            }),
          ),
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
        if (widget.machine.may('access.share')) _form(),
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
      const Prose('Change them under Fleets.'),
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

  Widget _form() {
    final editing = _editing;
    return Block(
      key: _formKey,
      editing == null ? 'Share with someone' : 'Change what ${editing.address} may do',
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
        TermFields(
          _term,
          onChanged: (term) => setState(() => _term = term),
          more: [Check('One visit only', value: _once, onChanged: (on) => setState(() => _once = on))],
        ),
        PermissionPicker(
          value: _permissions,
          fits: widget.machine.hasPart,
          most: widget.machine.mine ? null : widget.machine.permissions,
          onChanged: (permissions) => setState(() => _permissions = permissions),
        ),
        if (_list case final fleet?) _takesAnother(fleet),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            HawkButton(
              _busy
                  ? 'Signing…'
                  : editing == null
                  ? 'Share'
                  : 'Save',
              look: Look.primary,
              onPressed: _busy ? null : _submit,
            ),
            if (editing != null) HawkButton('Cancel', look: Look.ghost, onPressed: _reset),
          ],
        ),
        const Prose(
          'They need an account on this relay first. What isn\'t ticked, the machine refuses, and its config still has '
          'the last word. Access that runs out ends a live view too; one visit only is over once they leave. The app '
          'signs each share into the fleet\'s list of changes, and the machine checks the signature itself.',
        ),
      ],
    );
  }
}
