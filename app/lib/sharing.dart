import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'format.dart';
import 'kept.dart';
import 'main.dart';
import 'permission_picker.dart';
import 'permissions.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

// Who a machine is shared with, for its owner, as in
// dashboard/src/pages/MachineAccess.tsx.
//
// Every share is a change to the fleet's list that's signed here, and so is
// taking one back: the machine reads that list itself, so the relay can't let
// anyone in. A person's key is kept the first time it's seen, and another one
// later is refused until the owner has checked it with them.

int _now() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

/// "until 14:30 · one visit".
String describeLimits({required int? from, required int? until, bool once = false}) => [
  if (from != null && from > _now()) 'from ${formatShortTime(from)}',
  if (until != null) 'until ${formatShortTime(until)}',
  if (once) 'one visit',
].join(' · ');

/// How long, in seconds.
const _forever = 0;
const _until = -1;

/// As it was, for a share that's changed.
const _same = -2;
const _durations = [
  (_forever, 'Until revoked'),
  (30 * 60, 'For 30 minutes'),
  (3600, 'For 1 hour'),
  (2 * 3600, 'For 2 hours'),
  (8 * 3600, 'For 8 hours'),
  (86400, 'For 1 day'),
  (7 * 86400, 'For 1 week'),
  (_until, 'Until a set time…'),
];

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
  String? _error;
  bool _busy = false;

  /// Whose key isn't the one kept for them, and that new one.
  ({String email, String key})? _changed;

  /// The one the form is about, if it isn't a new one.
  Share? _editing;
  late List<String> _permissions = _usual;
  int _duration = _forever;
  int? _ends;
  bool _later = false;
  int? _starts;
  bool _once = false;
  final _formKey = GlobalKey();

  Client get _client => widget.client;
  String get _relay => _client.relay();
  String get _fleet => widget.machine.fleet!;

  /// The set to start from: without a screen there's nothing to view.
  List<String> get _usual => fitting(sets[widget.machine.hasScreen ? 0 : 2].$2, widget.machine.hasPart);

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
    _email.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final shares = await _client.shares(fleet: _fleet, machine: widget.machine.id);
      if (mounted) setState(() => _shares = shares);
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
    }
  }

  /// Whether it was done.
  Future<bool> _run(Future<void> Function() act) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final done = await confirmed(context, _client, () async {
        await act();
        return true;
      });
      if (done ?? false) await _load();
      return done ?? false;
    } catch (error) {
      if (mounted) setState(() => _error = describe(error));
      return false;
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// Their address and key, if the key is the one kept for them.
  Future<({String address, String key})> _person(String email) async {
    final person = await _client.send('POST', '/api/users/lookup', {'email': email}) as Json;
    final (address, key) = (person['email']! as String, person['publicKey'] as String?);
    if (key == null) {
      throw 'That account hasn\'t set up its key yet. Ask them to sign in once, then share again.';
    }
    if (kept.owners(_relay)[address] == null) {
      // This may find an earlier key, in a keyring that was locked until now.
      await tryKeeping(kept.ownerSeen(_relay, address, key));
      if (kept.owners(_relay)[address] == key) _client.trust(email: address, key: key);
    }
    if (kept.owners(_relay)[address] != key) {
      if (mounted) setState(() => _changed = (email: address, key: key));
      throw '$address\'s key changed since it was first seen here.';
    }
    return (address: address, key: key);
  }

  Future<bool> _give(Share share) => _run(() => _client.share(fleet: _fleet, machine: widget.machine.id, share: share));

  Future<bool> _revoke(Share share) => _run(() => _client.unshare(fleet: _fleet, share: share.id));

  /// Pushes a temporary share's end back by an hour, from now if it's over.
  Future<bool> _extend(Share share) {
    final end = share.until!;
    return _give(_as(share, until: (end > _now() ? end : _now()) + 3600));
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
    _duration = _forever;
    _later = false;
    _once = false;
  });

  /// Opens the form with a share's terms.
  void _edit(Share share) {
    setState(() {
      _editing = share;
      _email.text = share.address;
      _permissions = share.permissions;
      _duration = _same;
      _later = false;
      _once = share.once;
      _error = null;
    });
    final form = _formKey.currentContext;
    if (form != null) unawaited(Scrollable.ensureVisible(form, duration: const Duration(milliseconds: 200)));
  }

  Future<void> _submit() async {
    final email = _email.text.trim().toLowerCase();
    if (email.isEmpty) return setState(() => _error = 'Enter the email of their account.');
    // A time not chosen mustn't quietly become "now" or "until revoked".
    if ((_later && _starts == null) || (_duration == _until && _ends == null)) {
      return setState(() => _error = 'Choose the date and time.');
    }
    if (_permissions.isEmpty) return setState(() => _error = 'Tick what they may do.');
    final editing = _editing;
    final starts = _later ? _starts : null;
    final from = _duration == _same && !_later ? editing?.from : starts;
    final until = switch (_duration) {
      _same => editing?.until,
      _forever => null,
      _until => _ends,
      _ => (starts ?? _now()) + _duration,
    };
    if (until != null && until <= (from != null && from > _now() ? from : _now())) {
      return setState(() => _error = 'It would be over before it starts: choose a later end.');
    }
    final (permissions, once) = (_permissions, _once);
    final done = await _run(() async {
      final (:address, :key) = await _person(email);
      // One share for each person: another takes its place.
      final before = editing ?? _shares?.where((share) => share.address == address).firstOrNull;
      await _client.share(
        fleet: _fleet,
        machine: widget.machine.id,
        share: Share(
          id: before?.id ?? _client.newShareId(),
          person: key,
          address: address,
          permissions: permissions,
          from: from,
          until: until,
          once: once,
          used: false,
        ),
      );
    });
    if (done && mounted) _reset();
  }

  Future<void> _trust(String email, String key) async {
    _client.trust(email: email, key: key);
    await tryKeeping(kept.verified(_relay, email, key));
    if (!mounted) return;
    setState(() {
      _changed = null;
      _error = null;
    });
  }

  Future<int?> _pickTime() async {
    final now = DateTime.now();
    final day = await showDatePicker(
      context: context,
      initialDate: now,
      firstDate: now,
      lastDate: now.add(const Duration(days: 365)),
    );
    if (day == null || !mounted) return null;
    final time = await showTimePicker(context: context, initialTime: TimeOfDay.fromDateTime(now));
    if (time == null) return null;
    return DateTime(day.year, day.month, day.day, time.hour, time.minute).millisecondsSinceEpoch ~/ 1000;
  }

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final shares = _shares;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_error case final error?) Padding(padding: const EdgeInsets.only(bottom: 16), child: ErrorNote(error)),
        if (_changed case final changed?) _keyChange(changed.email, changed.key),
        Block(
          'Shared with',
          children: [
            if (shares == null && _error == null) const Text('Loading…', style: TextStyle(color: Hawk.fg2)),
            if (shares != null && shares.isEmpty)
              const Text('Only you. Share it below.', style: TextStyle(color: Hawk.fg2)),
            for (final share in shares ?? const <Share>[]) _entry(share),
          ],
        ),
        _form(),
      ],
    );
  }

  Widget _keyChange(String email, String key) {
    Widget fingerprint(String label, String key) => Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(width: 90, child: Label(label)),
        Expanded(
          child: Text(_client.fingerprint(key: key), style: Hawk.mono),
        ),
      ],
    );
    return Block(
      'Check their key',
      children: [
        Prose(
          '$email\'s key isn\'t the one first seen here. It may be a new device or a reset account, or someone between '
          'you and them. Compare fingerprints with them some other way before trusting it.',
        ),
        fingerprint('First seen', kept.owners(_relay)[email]!),
        fingerprint('Now', key),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            HawkButton('They confirmed the new one', onPressed: () => _trust(email, key)),
            HawkButton('Not now', look: Look.ghost, onPressed: () => setState(() => _changed = null)),
          ],
        ),
      ],
    );
  }

  Widget _entry(Share share) {
    final limits = describeLimits(from: share.from, until: share.until, once: share.once);
    final over = share.used || (share.until != null && share.until! <= _now());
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
              ..._key(share),
              if (share.from case final from? when from > _now()) const Tag('Scheduled'),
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
          Wrap(
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              HawkButton('Change', small: true, onPressed: _busy ? null : () => _edit(share)),
              if (share.until != null) HawkButton('+1 h', small: true, onPressed: _busy ? null : () => _extend(share)),
              ConfirmButton('Revoke', confirm: 'Confirm', small: true, onConfirm: () => _revoke(share)),
            ],
          ),
        ],
      ),
    );
  }

  List<Widget> _key(Share share) {
    final print = _client.fingerprint(key: share.person);
    final known = kept.owners(_relay)[share.address];
    return [
      Tooltip(
        message: 'Fingerprint $print',
        child: Text(print.split(' ').take(2).join(' '), style: Hawk.mono.copyWith(color: Hawk.fg2)),
      ),
      if (known != null && known != share.person)
        const Tag('Changed', tone: Hawk.err)
      else if (kept.isVerified(_relay, share.address, share.person))
        const Tag('Verified', tone: Hawk.ok),
    ];
  }

  Widget _form() {
    Widget time(String label, int? value, ValueChanged<int> onPicked) => HawkButton(
      value == null ? label : formatTime(value),
      onPressed: () async {
        final picked = await _pickTime();
        if (picked != null && mounted) setState(() => onPicked(picked));
      },
    );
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
        Wrap(
          spacing: 12,
          runSpacing: 10,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Select(
              label: 'For how long',
              options: [
                if (editing != null)
                  (
                    _same,
                    'As it is: ${switch (describeLimits(from: editing.from, until: editing.until)) {
                      '' => 'until revoked',
                      final limits => limits,
                    }}',
                  ),
                ..._durations,
              ],
              value: _duration,
              onChanged: (duration) => setState(() => _duration = duration),
            ),
            if (_duration == _until) time('Choose the end', _ends, (at) => _ends = at),
          ],
        ),
        Wrap(
          spacing: 16,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Check('Start later', value: _later, onChanged: (on) => setState(() => _later = on)),
            if (_later) time('Choose the start', _starts, (at) => _starts = at),
            Check('One visit only', value: _once, onChanged: (on) => setState(() => _once = on)),
          ],
        ),
        PermissionPicker(
          value: _permissions,
          fits: widget.machine.hasPart,
          onChanged: (permissions) => setState(() => _permissions = permissions),
        ),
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
          'signs each share into your fleet\'s list of changes, and the machine checks the signature itself.',
        ),
      ],
    );
  }
}
