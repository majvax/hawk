import 'accounts.dart';
import 'permissions.dart';
import 'src/rust/api.dart';

// Fleets inside fleets, and groups, as the Fleets page shows them, as in
// dashboard/src/groups.ts: worked out from a top fleet's list. The list's own
// rules (client/src/fleet.rs) have the last word on what may be changed.

/// A fleet, how deep it's in the top one, and how many machines are in it,
/// with those inside.
typedef Node = ({String id, String name, int depth, int all});

/// A group that reaches a place, and the fleet above that it comes from; null
/// if it covers that place itself.
typedef Reaching = ({Group group, String? from});

/// By name: "Owner", or "Shared" for a share.
typedef Person = ({String key, String address, List<String> through});

/// Those of a part that come from the same groups are together.
typedef Reason = ({String section, List<String> labels, List<String> through});

String counted(int count, String what, [String? many]) => '$count ${count == 1 ? what : many ?? '${what}s'}';

/// "Paris, Lyon and Reception".
String listed(List<String> all) =>
    all.length < 2 ? all.join() : '${all.sublist(0, all.length - 1).join(', ')} and ${all.last}';

/// What a company's fleet will have in it. Never "and 1 more": there'd have
/// been room for its name. As in dashboard/src/company.ts.
String withSites(List<String> sites) => sites.isEmpty
    ? ''
    : ', with ${listed(sites.length <= 4 ? sites : [...sites.take(3), '${sites.length - 3} more'])} inside';

int _byName(String a, String b) => a.toLowerCase().compareTo(b.toLowerCase());

/// Whether someone who's in it is now.
bool _current(Member member, int now) =>
    (member.from == null || member.from! <= now) && (member.until == null || now < member.until!);

extension Tree on Fleet {
  bool get mine => owner == me;

  InnerFleet? inner(String id) => fleets.where((fleet) => fleet.id == id).firstOrNull;

  String nameOf(String id) => inner(id)?.name ?? '';

  String? fleetOf(String machine) => machines.where((listed) => listed.id == machine).firstOrNull?.fleet;

  Group? group(String id) => groups.where((group) => group.id == id).firstOrNull;

  /// Each fleet, followed by those inside it.
  List<Node> get tree {
    List<Node> from(String id, int depth) {
      final children = [
        for (final fleet in fleets)
          if (fleet.parent == id) fleet,
      ]..sort((a, b) => _byName(a.name, b.name));
      final inside = [for (final child in children) ...from(child.id, depth + 1)];
      final own = machines.where((machine) => machine.fleet == id).length;
      final all = inside.where((node) => node.depth == depth + 1).fold(own, (sum, node) => sum + node.all);
      return [(id: id, name: nameOf(id), depth: depth, all: all), ...inside];
    }

    return from(id, 0);
  }

  /// It and those above, the top one first.
  List<String> above(String id) {
    final all = <String>[];
    for (String? next = id; next != null; next = inner(next)?.parent) {
      all.insert(0, next);
    }
    return all;
  }

  /// "Company / Paris".
  String pathOf(String id) => above(id).map(nameOf).join(' / ');

  bool has(String place) => place.startsWith('machine:') ? fleetOf(_id(place)) != null : inner(_id(place)) != null;

  /// What a place is in; null for the top fleet, or if it isn't there.
  String? aboveOf(String place) => place.startsWith('machine:') ? fleetOf(_id(place)) : inner(_id(place))?.parent;

  /// With only permissions of its own, the groups from above that still reach
  /// it, by id. Null while they all do.
  List<String>? ownOf(String place) => place.startsWith('machine:')
      ? machines.where((listed) => listed.id == _id(place)).firstOrNull?.own
      : inner(_id(place))?.own;

  /// With this said there of those from above.
  Fleet withOwn(String place, List<String>? own) => Fleet(
    id: id,
    owner: owner,
    ownerAddress: ownerAddress,
    me: me,
    fleets: [
      for (final one in fleets)
        if ('fleet:${one.id}' == place)
          InnerFleet(id: one.id, name: one.name, parent: one.parent, settings: one.settings, own: own)
        else
          one,
    ],
    machines: [
      for (final one in machines)
        if ('machine:${one.id}' == place) ListedMachine(id: one.id, fleet: one.fleet, own: own) else one,
    ],
    groups: groups,
    secondPerson: secondPerson,
    proposals: proposals,
  );

  /// Whether a group that covers this gets there. Its id is null for one
  /// that's new.
  bool reaches(String? group, Iterable<String> covers, String place) {
    if (!has(place)) return false;
    for (String? at = place; at != null;) {
      if (covers.contains(at)) return true;
      if (ownOf(at) case final kept? when !kept.contains(group)) return false;
      final above = aboveOf(at);
      at = above == null ? null : 'fleet:$above';
    }
    return false;
  }

  /// Where a group that covers this gives something that doesn't come from
  /// above: what it covers, and what lets it in though it has only permissions
  /// of its own.
  Iterable<String> _felt(String? group, Iterable<String> covers) => [
    ...covers,
    for (final place in _places)
      if (ownOf(place) case final kept? when kept.contains(group) && reaches(group, covers, place)) place,
  ];

  List<String> get _places => [
    for (final fleet in fleets) 'fleet:${fleet.id}',
    for (final machine in machines) 'machine:${machine.id}',
  ];

  /// All that's in a fleet, with those inside it.
  List<String> machinesIn(String id) => [
    for (final machine in machines)
      if (above(machine.fleet).contains(id)) machine.id,
  ];

  /// What a group that covers this gets to; its id is null for one that's new.
  List<String> machinesOf(String? group, Iterable<String> covers) => [
    for (final machine in machines)
      if (reaches(group, covers, 'machine:${machine.id}')) machine.id,
  ];

  /// The groups that cover what a place is in, by name, and would reach it by
  /// that, whether they do or not. Those that cover the place itself always do.
  List<({Group group, String from})> comingTo(String place) => [
    if (aboveOf(place) case final above?)
      for (final (:group, :from) in reaching('fleet:$above'))
        if (!group.covers.contains(place)) (group: group, from: from ?? above),
  ];

  /// Where a group that covers this would get to, if it weren't for a place
  /// that has only permissions of its own.
  List<String> keptOutOf(String? group, Iterable<String> covers) => [
    for (final place in _places)
      if (aboveOf(place) case final above?)
        if (reaches(group, covers, 'fleet:$above') && !reaches(group, covers, place)) place,
  ];

  /// Whether this account may keep a group out of what's in [above], or let it
  /// in: it could do so where the group comes from.
  bool mayKeepOut(Group group, String above, int? until) {
    final now = unixSeconds();
    return this.above(above).where((id) => group.covers.contains('fleet:$id')).every((id) {
      final mine = held(me, 'fleet:$id', now, until);
      return _has(mine, 'access.own') && group.permissions.every((each) => _has(mine, each));
    });
  }

  /// The groups that reach a place, by name; shares aren't among them.
  List<Reaching> reaching(String place) {
    final fleet = place.startsWith('machine:') ? fleetOf(_id(place)) : _id(place);
    final places = fleet == null ? const <String>[] : above(fleet).reversed;
    return [
      for (final group in groups)
        if (group.name != null && reaches(group.id, group.covers, place))
          (
            group: group,
            from: group.covers.contains(place)
                ? null
                : places.where((id) => group.covers.contains('fleet:$id')).firstOrNull,
          ),
    ]..sort((a, b) => _byName(a.group.name!, b.group.name!));
  }

  /// Everyone who may do anything there now, by address.
  List<Person> peopleAt(String place, int now) {
    final people = <String, Person>{
      owner: (key: owner, address: ownerAddress, through: ['Owner']),
    };
    for (final group in groups) {
      if (!reaches(group.id, group.covers, place)) continue;
      for (final member in group.people) {
        if (!_current(member, now)) continue;
        final person = people[member.person] ??= (key: member.person, address: member.address, through: []);
        final name = group.name ?? 'Shared';
        if (!person.through.contains(name)) person.through.add(name);
      }
    }
    return [...people.values]..sort((a, b) => a.address.compareTo(b.address));
  }

  /// What someone may do there now, part by part, with where it comes from.
  List<Reason> reasons(String person, String place, int now) {
    if (person == owner) {
      return [
        (section: 'Everything', labels: const [], through: const ['Owner']),
      ];
    }
    final theirs = [
      for (final group in groups)
        if (reaches(group.id, group.covers, place) &&
            group.people.any((one) => one.person == person && _current(one, now)))
          group,
    ];
    final names = accountsIn([for (final group in theirs) ...group.permissions]);
    bool all(String part) => true;
    final rows = <Reason>[];
    for (final section in [...sectionsFor(all, wide: place.startsWith('fleet:')), ...accountSections(names, all)]) {
      final from = <String, Reason>{};
      for (final tick in section.ticks) {
        final through = {
          for (final group in theirs)
            if (_has(group.permissions, tick.id)) group.name ?? 'Shared',
        }.toList()..sort();
        if (through.isEmpty) continue;
        (from[through.join('\n')] ??= (section: section.name, labels: [], through: through)).labels.add(tick.label);
      }
      rows.addAll(from.values);
    }
    return rows;
  }

  /// What someone has there at [now], and keeps until [until] at least: null
  /// for good.
  List<String> held(String person, String place, int now, int? until) => person == owner
      ? const ['*', '*@*']
      : {
          for (final group in groups)
            if (reaches(group.id, group.covers, place))
              for (final member in group.people)
                if (member.person == person &&
                    _current(member, now) &&
                    (member.until == null || (until != null && until <= member.until!)))
                  ...group.permissions,
        }.toList();

  /// Whether this account may there, now.
  bool may(String place, String permission) {
    final now = unixSeconds();
    return _has(held(me, place, now, now), permission);
  }

  /// Whether this account may give what each of these is, or take it: it has
  /// all of that itself, everywhere it reaches. Given, it doesn't outlast its
  /// own: null for good. The group's id is null for one that's new.
  bool gives(
    String permission,
    String? id,
    List<({List<String> permissions, Iterable<String> covers})?> given,
    int? until,
  ) {
    final all = given.nonNulls;
    final now = unixSeconds();
    return all.expand((one) => _felt(id, one.covers)).every((place) {
      final mine = held(me, place, now, until);
      return _has(mine, permission) && all.every((one) => one.permissions.every((each) => _has(mine, each)));
    });
  }

  /// What this account has in all of these places alike: the most it may give
  /// there.
  List<String> mostAt(Iterable<String> places) {
    final now = unixSeconds();
    final each = [for (final place in places) held(me, place, now, now)];
    return [
      for (final one in {for (final held in each) ...held})
        if (each.every((held) => _has(held, one))) one,
    ];
  }

  /// "Paris, Lyon and 2 machines".
  String coversText(List<String> covers, String? Function(String machine) nameOfMachine) {
    final fleets = [
      for (final place in covers)
        if (place.startsWith('fleet:')) nameOf(_id(place)),
    ]..sort(_byName);
    final machines = [
      for (final place in covers)
        if (place.startsWith('machine:')) nameOfMachine(_id(place)),
    ];
    final named = [...machines.nonNulls]..sort(_byName);
    final all = named.length == machines.length && named.length <= 2;
    return listed([
      ...fleets,
      if (machines.isNotEmpty) ...all ? named : [counted(machines.length, 'machine')],
    ]);
  }
}

String _id(String place) => place.substring(place.indexOf(':') + 1);

// Under a name that [Tree.has] doesn't hide.
const _has = has;

extension Given on Group {
  ({List<String> permissions, Iterable<String> covers}) get given => (permissions: permissions, covers: covers);
}

int unixSeconds() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

/// What the list calls it (client/src/fleet.rs).
List<(String, String)> ownFields(String place, List<String>? own) => [
  ('place', place),
  ('on', own == null ? '0' : '1'),
  ('kept', ([...?own]..sort()).join(',')),
];

/// What it comes to, in words, the most that can be done first.
List<String> phrases(List<String> may) {
  final whose = ['system', 'any', 'password', 'user', for (final name in accountsIn(may)) 'account:$name'];
  String called(String one) => switch (one) {
    'system' => 'System',
    'any' => 'any account',
    'password' => 'any account they know the password of',
    'user' => 'the signed-in user',
    _ => accountName(one)!,
  };
  String as(String name) => listed([
    for (final one in whose)
      // Files are never System's.
      if (has(may, '$name@$one') && (one != 'system' || !name.startsWith('files.')))
        if (one == 'system' || one == 'any' || !has(may, '$name@any')) called(one),
  ]);
  // Those done as the same accounts are said together.
  final does = <String, List<String>>{};
  for (final (what, name) in const [
    ('open a terminal', 'terminal.open'),
    ('run scripts', 'scripts.run'),
    ('get files', 'files.get'),
    ('send files', 'files.send'),
    ('end processes', 'health.end'),
  ]) {
    if (as(name) case final accounts when accounts.isNotEmpty) (does[accounts] ??= []).add(what);
  }
  bool some(List<String> names) => names.any((name) => has(may, name));
  return [
    for (final MapEntry(key: accounts, value: what) in does.entries) '${listed(what)} as $accounts',
    if (some(['screen.control'])) 'use the mouse and keyboard' else if (some(['screen.watch'])) 'watch the screen',
    if (some(['access.groups', 'access.people', 'access.share', 'access.own'])) 'give others access',
    if (some(['machines.add', 'machines.move', 'machines.remove'])) 'add, move or remove machines',
    if (some(['fleets.create', 'fleets.remove'])) 'change the fleets inside',
    if (some(['config.loosen'])) 'change what the machines allow' else if (some(['config.change'])) 'change the config',
    if (some(['power.shut-down', 'power.restart', 'power.sleep', 'power.sign-out', 'power.lock'])) 'use the power menu',
    if (some(['activity.see', 'viewers.see', 'access.see'])) 'see who does what',
    if (some(['health.numbers', 'health.processes', 'health.hardware', 'health.programs', 'alerts.see']))
      'see how it\'s doing',
    if (some(['*'])) 'do what a later Hawk adds',
  ];
}

/// Said before it's signed: "This lets ana@example.com open a terminal as any
/// account on 14 machines."
String said(String who, List<String> may, int machines) {
  final (what, where) = (phrases(may), counted(machines, 'machine'));
  return what.isEmpty
      ? 'This lets $who see $where in their list, and no more.'
      : 'This lets $who ${listed(what)} on $where.';
}
