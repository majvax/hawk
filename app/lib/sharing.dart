import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'format.dart';
import 'kept.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

// Who a machine is shared with, for its owner, as in
// dashboard/src/pages/MachineAccess.tsx.
//
// Each share is signed here, and so is taking one back: the machine checks the
// signatures itself, so the relay can't add anyone. A person's key is kept the
// first time it's seen, and another one later is refused until the owner has
// checked it with them.

class Share {
  Share(Json json)
    : userId = json['userId']! as int,
      email = json['email']! as String,
      publicKey = json['publicKey'] as String?,
      grant = (json['grant'] as Json?)?['statement'] as String?,
      terms = ShareTerms(
        role: json['role']! as String,
        startsAt: json['startsAt'] as int?,
        expiresAt: json['expiresAt'] as int?,
        singleView: json['singleView']! as bool,
        analytics: json['analytics']! as bool,
      );

  final int userId;
  final String email;

  /// Null until they've signed in once.
  final String? publicKey;

  /// What was signed for it.
  final String? grant;
  final ShareTerms terms;
}

int _now() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

/// "until 14:30 · one viewing".
String describeTerms(ShareTerms terms) => [
  if (terms.startsAt case final starts? when starts > _now()) 'from ${formatShortTime(starts)}',
  if (terms.expiresAt case final ends?) 'until ${formatShortTime(ends)}',
  if (terms.singleView) 'one viewing',
].join(' · ');

ShareTerms _with(ShareTerms terms, {String? role, int? expiresAt, bool? analytics}) => ShareTerms(
  role: role ?? terms.role,
  startsAt: terms.startsAt,
  expiresAt: expiresAt ?? terms.expiresAt,
  singleView: terms.singleView,
  analytics: analytics ?? terms.analytics,
);

/// How long, in seconds.
const _forever = 0;
const _until = -1;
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

  late String _role = _roles.first.$1;
  int _duration = _forever;
  int? _ends;
  bool _later = false;
  int? _starts;
  bool _singleView = false;
  bool _analytics = false;

  Client get _client => widget.client;
  String get _relay => _client.relay();
  String get _path => '/api/machines/${Uri.encodeComponent(widget.machine.id)}/shares';

  /// Without a screen there's nothing to view or control.
  List<Choice<String>> get _roles => [
    if (widget.machine.hasScreen) ...const [('view', 'View only'), ('control', 'Can control')],
    ('dev', 'Terminal only'),
  ];

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    // Shares start, end and get used up by themselves.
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
      final shares = await _client.get(_path) as List;
      if (mounted) setState(() => _shares = [for (final share in shares) Share(share as Json)]);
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

  Future<bool> _share(String email, ShareTerms terms, String? before) => _run(() async {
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
    final grant = _client.signShare(machine: widget.machine.id, recipient: key, terms: terms, before: before);
    await _client.send('PUT', _path, {
      'email': address,
      'role': terms.role,
      'startsAt': terms.startsAt,
      'expiresAt': terms.expiresAt,
      'singleView': terms.singleView,
      'analytics': terms.analytics,
      'grant': _signed(grant),
    });
  });

  Future<bool> _revoke(Share share) => _run(() async {
    final (key, grant) = (share.publicKey, share.grant);
    final revocation = key == null || grant == null
        ? null
        : _client.signRevocation(machine: widget.machine.id, recipient: key, before: grant);
    await _client.send('DELETE', '$_path/${share.userId}', {
      'revocation': revocation == null ? null : _signed(revocation),
    });
  });

  static Json _signed(Signed signed) => {'statement': signed.statement, 'signature': signed.signature};

  Future<void> _submit() async {
    final email = _email.text.trim().toLowerCase();
    if (email.isEmpty) return setState(() => _error = 'Enter the email of their account.');
    // A time not chosen mustn't quietly become "now" or "until revoked".
    if ((_later && _starts == null) || (_duration == _until && _ends == null)) {
      return setState(() => _error = 'Choose the date and time.');
    }
    final starts = _later ? _starts : null;
    final terms = ShareTerms(
      role: _role,
      startsAt: starts,
      expiresAt: switch (_duration) {
        _forever => null,
        _until => _ends,
        _ => (starts ?? _now()) + _duration,
      },
      singleView: _singleView,
      analytics: _analytics,
    );
    final before = _shares?.where((share) => share.email == email).firstOrNull?.grant;
    if (await _share(email, terms, before) && mounted) _email.clear();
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
    final terms = share.terms;
    void change(ShareTerms terms) => unawaited(_share(share.email, terms, share.grant));
    final window = describeTerms(terms);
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
              Text(share.email, style: const TextStyle(fontWeight: FontWeight.w500)),
              ..._key(share),
              if (terms.startsAt case final starts? when starts > _now()) const Tag('Scheduled'),
              Text(window.isEmpty ? 'until revoked' : window, style: Hawk.mono.copyWith(fontSize: 11, color: Hawk.fg2)),
            ],
          ),
          Wrap(
            spacing: 12,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Segmented<String>(
                options: _roles,
                value: terms.role,
                onChanged: _busy ? null : (role) => change(_with(terms, role: role)),
              ),
              if (widget.machine.hasMetrics)
                Check(
                  'Analytics',
                  value: terms.analytics,
                  onChanged: _busy ? null : (on) => change(_with(terms, analytics: on)),
                ),
              if (terms.expiresAt case final ends?)
                HawkButton(
                  '+1 h',
                  onPressed: _busy
                      ? null
                      : () => change(_with(terms, expiresAt: (ends > _now() ? ends : _now()) + 3600)),
                ),
              ConfirmButton('Revoke', confirm: 'Confirm', onConfirm: () => _revoke(share)),
            ],
          ),
        ],
      ),
    );
  }

  List<Widget> _key(Share share) {
    final key = share.publicKey;
    if (key == null) return const [Tag('No key yet', tone: Hawk.warn)];
    final print = _client.fingerprint(key: key);
    final known = kept.owners(_relay)[share.email];
    return [
      Tooltip(
        message: 'Fingerprint $print',
        child: Text(print.split(' ').take(2).join(' '), style: Hawk.mono.copyWith(color: Hawk.fg2)),
      ),
      if (known != null && known != key)
        const Tag('Changed', tone: Hawk.err)
      else if (kept.isVerified(_relay, share.email, key))
        const Tag('Verified', tone: Hawk.ok)
      else if (share.grant == null)
        const Tag('Unsigned', tone: Hawk.warn),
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
    return Block(
      'Share with someone',
      children: [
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
            Segmented(options: _roles, value: _role, onChanged: (role) => setState(() => _role = role)),
            Select(
              label: 'For how long',
              options: _durations,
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
            Check('One viewing only', value: _singleView, onChanged: (on) => setState(() => _singleView = on)),
            if (widget.machine.hasMetrics)
              Check('Analytics', value: _analytics, onChanged: (on) => setState(() => _analytics = on)),
          ],
        ),
        HawkButton(_busy ? 'Sharing…' : 'Share', look: Look.primary, onPressed: _busy ? null : _submit),
        const Prose(
          'They need an account on this relay first. View only can watch the screen but never send input. A temporary '
          'share is revoked when it runs out, cutting off a live view; one viewing only ends the share once they stop '
          'watching. Analytics lets them see the machine\'s health and its processes. Sharing again with the same '
          'person replaces the terms. The app signs each share, and the machine checks the signature itself.',
        ),
      ],
    );
  }
}
