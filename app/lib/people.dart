import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'format.dart';
import 'groups.dart';
import 'kept.dart';
import 'main.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

// Giving somebody something: whose account it is, by its email, with the key
// first seen for it, and for how long. For shares and for groups, as in
// dashboard/src/pages/People.tsx.

// --- Whose account --------------------------------------------------------------

/// Somebody whose key isn't the one first seen for them.
class KeyChanged {
  const KeyChanged(this.email, this.key);

  final String email, key;

  @override
  String toString() => '$email\'s key changed since it was first seen here.';
}

/// Their address and key, if the key is the one kept for them.
Future<({String address, String key})> personBy(Client client, String email) async {
  final person = await client.send('POST', '/api/users/lookup', {'email': email}) as Json;
  final (address, key) = (person['email']! as String, person['publicKey'] as String?);
  if (key == null) {
    throw 'That account hasn\'t set up its key yet. Ask them to sign in once, then try again.';
  }
  await asFirstSeen(client, address, key);
  return (address: address, key: key);
}

/// Throws [KeyChanged] if that isn't the key kept for them.
Future<void> asFirstSeen(Client client, String address, String key) async {
  final relay = client.relay();
  if (kept.owners(relay)[address] == null) {
    // This may find an earlier key, in a keyring that was locked until now.
    await tryKeeping(kept.ownerSeen(relay, address, key));
    if (kept.owners(relay)[address] == key) client.trust(email: address, key: key);
  }
  if (kept.owners(relay)[address] != key) throw KeyChanged(address, key);
}

/// Both keys, to compare with them.
class KeyChangedBlock extends StatelessWidget {
  const KeyChangedBlock(this.changed, {super.key, required this.client, required this.onDone});

  final KeyChanged changed;
  final Client client;

  /// Once it's decided, with whether the new one is trusted now.
  final ValueChanged<bool> onDone;

  Future<void> _trust() async {
    final KeyChanged(:email, :key) = changed;
    client.trust(email: email, key: key);
    await tryKeeping(kept.verified(client.relay(), email, key));
    onDone(true);
  }

  @override
  Widget build(BuildContext context) {
    final KeyChanged(:email, :key) = changed;
    Widget fingerprint(String label, String key) => Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(width: 90, child: Label(label)),
        Expanded(
          child: Text(client.fingerprint(key: key), style: Hawk.mono),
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
        fingerprint('First seen', kept.owners(client.relay())[email]!),
        fingerprint('Now', key),
        Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            HawkButton('They confirmed the new one', onPressed: _trust),
            HawkButton('Not now', look: Look.ghost, onPressed: () => onDone(false)),
          ],
        ),
      ],
    );
  }
}

/// Somebody's key, as it's known here: its fingerprint, and whether it's the
/// one first seen for them.
List<Widget> knownKey(Client client, String address, String key) {
  final print = client.fingerprint(key: key);
  final known = kept.owners(client.relay())[address];
  return [
    Tooltip(
      message: 'Fingerprint $print',
      child: Text(print.split(' ').take(2).join(' '), style: Hawk.mono.copyWith(color: Hawk.fg2)),
    ),
    if (known != null && known != key)
      const Tag('Changed', tone: Hawk.err)
    else if (kept.isVerified(client.relay(), address, key))
      const Tag('Verified', tone: Hawk.ok),
  ];
}

// --- For how long -----------------------------------------------------------------

/// Unix seconds; null for right away, and for good.
typedef Limits = ({int? from, int? until});

/// "until 14:30 · one visit".
String describeLimits({required int? from, required int? until, bool once = false}) => [
  if (from != null && from > unixSeconds()) 'from ${formatShortTime(from)}',
  if (until != null) 'until ${formatShortTime(until)}',
  if (once) 'one visit',
].join(' · ');

/// How long, in seconds.
const _forever = 0;
const _until = -1;

/// As it was, for something that's changed.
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

/// What's chosen in [TermFields].
class Term {
  const Term() : this._(_forever, null, false, null, null);
  const Term._(this._duration, this._ends, this._later, this._starts, this._before);

  /// What it was, to change it.
  const Term.asItIs(Limits before) : this._(_same, null, false, null, before);

  final int _duration;
  final int? _ends, _starts;
  final bool _later;
  final Limits? _before;

  Term _with({int? duration, int? ends, bool? later, int? starts}) =>
      Term._(duration ?? _duration, ends ?? _ends, later ?? _later, starts ?? _starts, _before);

  /// Throws what's wrong with it: a time not chosen mustn't quietly become
  /// "now" or "until revoked".
  Limits get limits {
    if ((_later && _starts == null) || (_duration == _until && _ends == null)) throw 'Choose the date and time.';
    final now = unixSeconds();
    final starts = _later ? _starts : null;
    final from = _duration == _same && !_later ? _before?.from : starts;
    final until = switch (_duration) {
      _same => _before?.until,
      _forever => null,
      _until => _ends,
      _ => (starts ?? now) + _duration,
    };
    if (until != null && until <= (from != null && from > now ? from : now)) {
      throw 'It would be over before it starts: choose a later end.';
    }
    return (from: from, until: until);
  }
}

class TermFields extends StatelessWidget {
  const TermFields(this.term, {super.key, required this.onChanged, this.more = const []});

  final Term term;
  final ValueChanged<Term> onChanged;

  /// To tick beside "Start later".
  final List<Widget> more;

  static Future<int?> _pick(BuildContext context) async {
    final now = DateTime.now();
    final day = await showDatePicker(
      context: context,
      initialDate: now,
      firstDate: now,
      lastDate: now.add(const Duration(days: 365)),
    );
    if (day == null || !context.mounted) return null;
    final time = await showTimePicker(context: context, initialTime: TimeOfDay.fromDateTime(now));
    if (time == null) return null;
    return DateTime(day.year, day.month, day.day, time.hour, time.minute).millisecondsSinceEpoch ~/ 1000;
  }

  @override
  Widget build(BuildContext context) {
    Widget time(String label, int? value, Term Function(int at) picked) => HawkButton(
      value == null ? label : formatTime(value),
      onPressed: () async {
        final at = await _pick(context);
        if (at != null && context.mounted) onChanged(picked(at));
      },
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 10,
      children: [
        Wrap(
          spacing: 12,
          runSpacing: 10,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Select(
              label: 'For how long',
              options: [
                if (term._before case (:final from, :final until))
                  (
                    _same,
                    'As it is: ${switch (describeLimits(from: from, until: until)) {
                      '' => 'until revoked',
                      final limits => limits,
                    }}',
                  ),
                ..._durations,
              ],
              value: term._duration,
              onChanged: (duration) => onChanged(term._with(duration: duration)),
            ),
            if (term._duration == _until) time('Choose the end', term._ends, (at) => term._with(ends: at)),
          ],
        ),
        Wrap(
          spacing: 16,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Check(
              'Start later',
              value: term._later,
              onChanged: (on) => onChanged(term._with(later: on)),
            ),
            if (term._later) time('Choose the start', term._starts, (at) => term._with(starts: at)),
            ...more,
          ],
        ),
      ],
    );
  }
}

/// What's about to be signed, in full.
class Said extends StatelessWidget {
  const Said(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) => Container(
    constraints: const BoxConstraints(maxWidth: 640),
    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
    decoration: const BoxDecoration(
      border: Border(left: BorderSide(color: Hawk.fg, width: 2)),
    ),
    child: Text(text, style: const TextStyle(height: 1.5)),
  );
}
