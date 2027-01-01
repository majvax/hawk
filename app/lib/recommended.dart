/// What a machine should allow until whoever has it wants more: Hawk's own
/// recommendation, with what the relay recommends on top. Only what's stricter
/// than Hawk's counts of that. The table is client/src/recommended.rs's:
/// change them together, client/tests/recommended.json holds them to it.
library;

/// The values are the loosest first: as in the machine's config, by name, and
/// what it lets someone do that the next one doesn't.
typedef Recommendation = ({String key, String label, List<(String, String, String)> values, String hawk});

/// Something that lets people do more than is recommended.
typedef Looser = ({String key, String label, String name, String opens, String recommended, bool byRelay});

const List<Recommendation> recommendations = [
  (
    key: 'shell.enabled',
    label: 'Terminals and scripts',
    values: [('true', 'On', 'Anyone who gets into your Hawk account can run programs here.'), ('false', 'Off', '')],
    hawk: 'false',
  ),
  (
    key: 'shell.system',
    label: 'Terminals as System',
    values: [
      (
        'true',
        'On',
        'Anyone who gets into your Hawk account can take over this whole computer, every account on it included.',
      ),
      ('false', 'Off', ''),
    ],
    hawk: 'false',
  ),
  (
    key: 'files.enabled',
    label: 'Files',
    values: [
      (
        'true',
        'On',
        'Anyone who gets into your Hawk account can put files on this computer, and take those in its Hawk folder.',
      ),
      ('false', 'Off', ''),
    ],
    hawk: 'false',
  ),
  (
    key: 'displays.shareable',
    label: 'Screens',
    values: [
      ('all', 'All of them', 'Whoever watches can see every screen, not only the main one.'),
      ('primary', 'Only the main one', ''),
    ],
    hawk: 'all',
  ),
  (
    key: 'clipboard.mode',
    label: 'Clipboard',
    values: [
      ('sync', 'Every copy is sent', 'Whoever is connected gets everything you copy here, passwords too.'),
      ('pull', 'Read when asked', 'Whoever is connected can read what you last copied here.'),
      ('off', 'Off', ''),
    ],
    hawk: 'pull',
  ),
  (
    key: 'update.policy',
    label: 'New versions of Hawk',
    values: [
      ('auto', 'By themselves', 'New versions install without asking you. Only those signed by Hawk do.'),
      ('notify', 'When you say so', ''),
    ],
    hawk: 'notify',
  ),
  (
    key: 'remote.loosen',
    label: 'Turning these on from afar',
    values: [
      (
        'auto',
        'At once',
        'Anyone who gets into your Hawk account can turn on terminals, files and the rest, with nobody at this computer.',
      ),
      (
        'wait',
        'After a wait',
        'This computer\'s fleet can turn on terminals, files and the rest a day later, with nobody at this computer.',
      ),
      ('machine', 'Never', ''),
    ],
    hawk: 'machine',
  ),
  (
    key: 'remote.access',
    label: 'New access counts',
    values: [
      ('auto', 'At once', 'Someone who is given access here has it before anyone can stop it.'),
      ('wait', 'After a wait', 'Someone who is given access here has it a day later, unless it\'s stopped.'),
      ('accept', 'Once accepted', ''),
    ],
    hawk: 'auto',
  ),
];

int _place(Recommendation one, String? value) => one.values.indexWhere((each) => each.$1 == value);

int _at(Recommendation one, Map<String, String> relay) {
  final (hawk, said) = (_place(one, one.hawk), _place(one, relay[one.key]));
  return said > hawk ? said : hawk;
}

/// Every setting as it's recommended.
Map<String, String> recommended(Map<String, String> relay) => {
  for (final one in recommendations) one.key: one.values[_at(one, relay)].$1,
};

/// Of what a relay recommends, what counts.
Map<String, String> stricter(Map<String, String> relay) => {
  for (final one in recommendations)
    if (_at(one, relay) > _place(one, one.hawk)) one.key: one.values[_at(one, relay)].$1,
};

/// Where [now] lets people do more. What it leaves out doesn't.
List<Looser> looserThan(Map<String, String> now, Map<String, String> relay) => [
  for (final one in recommendations)
    if (one.key != 'shell.system' || now['shell.enabled'] == 'true')
      if ((_place(one, now[one.key]), _at(one, relay)) case (final at, final should) when at >= 0 && at < should)
        (
          key: one.key,
          label: one.label,
          name: one.values[at].$2,
          opens: one.values[at].$3,
          recommended: one.values[should].$1,
          byRelay: should > _place(one, one.hawk),
        ),
];

/// As a relay answers, in `settings`.
Map<String, String> readRecommended(Object? said) => stricter({
  if (said is Map)
    for (final MapEntry(:key, :value) in said.entries)
      if (key is String && value is String) key: value,
});

/// "Off": what a value is called.
String recommendedName(String key, String value) =>
    recommendations
        .where((one) => one.key == key)
        .expand((one) => one.values)
        .where((one) => one.$1 == value)
        .firstOrNull
        ?.$2 ??
    value;

/// What a machine is for: it fills its settings in, and is nothing more. The
/// machine only ever knows of the settings. The name is for a command line,
/// and the values are where it's otherwise than Hawk recommends.
typedef Profile = ({String name, String label, String about, Map<String, String> values});

const List<Profile> profiles = [
  (name: 'recommended', label: 'Recommended', about: 'Its screen, mouse and keyboard, and little else.', values: {}),
  (
    name: 'personal',
    label: 'Personal',
    about: 'Your own computer: its terminals and files too.',
    values: {'shell.enabled': 'true', 'files.enabled': 'true'},
  ),
  (
    name: 'server',
    label: 'Server',
    about: 'One with nobody at it: terminals as System and files too, and its fleet can turn on more, a day later.',
    values: {'shell.enabled': 'true', 'shell.system': 'true', 'files.enabled': 'true', 'remote.loosen': 'wait'},
  ),
  (
    name: 'family',
    label: 'Family PC',
    about: 'Someone else\'s, that you help with: as recommended, but it updates by itself, and people you share it with wait a day.',
    values: {'update.policy': 'auto', 'remote.access': 'wait'},
  ),
];

/// What it says itself. Where that's stricter than Hawk, a relay may be
/// stricter still.
Map<String, String> ownOf(Profile profile, Map<String, String> relay) => {
  for (final one in recommendations)
    if (_place(one, profile.values[one.key]) case final says when says >= 0)
      one.key: one.values[says > _place(one, one.hawk) && _at(one, relay) > says ? _at(one, relay) : says].$1,
};

/// Every setting: the rest is as recommended.
Map<String, String> settingsOf(Profile profile, Map<String, String> relay) => {
  ...recommended(relay),
  ...ownOf(profile, relay),
};

/// The one these are as, of those there are; none if they're somebody's own.
Profile? profileOf(Map<String, String> now, Map<String, String> relay) {
  final counts = [
    for (final (:key, label: _, values: _, hawk: _) in recommendations)
      if (now.containsKey(key) && (key != 'shell.system' || now['shell.enabled'] == 'true')) key,
  ];
  if (counts.isEmpty) return null;
  return profiles.where((profile) {
    final wanted = settingsOf(profile, relay);
    return counts.every((key) => now[key] == wanted[key]);
  }).firstOrNull;
}
