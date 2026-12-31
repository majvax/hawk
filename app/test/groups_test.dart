import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/groups.dart';
import 'package:hawk/src/rust/api.dart';

/// Company with Paris and Lyon; a machine in each, one in Paris's lab and one
/// at the top. National IT has everything, Paris IT is in Paris, and Lee was
/// given one machine. As in dashboard/src/groups.test.ts.
Fleet company({String me = 'kim'}) {
  Group group(String? name, List<String> permissions, List<String> covers, List<Member> people) =>
      Group(id: 'id of $name', name: name, permissions: permissions, covers: covers, people: people);
  Member person(String name, {int? from, int? until}) =>
      Member(person: name, address: '$name@example.com', from: from, until: until);
  return Fleet(
    id: 'top',
    owner: 'kim',
    ownerAddress: 'kim@example.com',
    me: me,
    fleets: const [
      InnerFleet(id: 'top', name: 'Company'),
      InnerFleet(id: 'paris', name: 'Paris', parent: 'top'),
      InnerFleet(id: 'lyon', name: 'Lyon', parent: 'top'),
      InnerFleet(id: 'lab', name: 'Lab', parent: 'paris'),
    ],
    machines: const [
      ListedMachine(id: 'm0', fleet: 'top'),
      ListedMachine(id: 'm1', fleet: 'paris'),
      ListedMachine(id: 'm2', fleet: 'lyon'),
      ListedMachine(id: 'm3', fleet: 'lab'),
    ],
    groups: [
      group('National IT', ['*', '*@any'], ['fleet:top'], [person('ana')]),
      group('Paris IT', ['screen.watch', 'terminal.open@user', 'health.numbers'], ['fleet:paris', 'machine:m2'], [
        person('ana'),
        person('ben', until: 100),
      ]),
      group(null, ['terminal.open@account:web'], ['machine:m1'], [person('lee', from: 50)]),
    ],
  );
}

void main() {
  final fleet = company();

  test('fleets inside fleets: a tree, by name, with how many machines', () {
    expect(fleet.tree.map((node) => (node.name, node.depth, node.all)), [
      ('Company', 0, 4),
      ('Lyon', 1, 1),
      ('Paris', 1, 2),
      ('Lab', 2, 1),
    ]);
    expect(fleet.above('lab'), ['top', 'paris', 'lab']);
    expect(fleet.pathOf('lab'), 'Company / Paris / Lab');
  });

  test('groups reach what\'s inside, and say where they come from', () {
    List<(String?, String?)> at(String place) => [
      for (final (:group, :from) in fleet.reaching(place)) (group.name, from),
    ];
    expect(at('fleet:top'), [('National IT', null)]);
    expect(at('fleet:paris'), [('National IT', 'top'), ('Paris IT', null)]);
    expect(at('machine:m3'), [('National IT', 'top'), ('Paris IT', 'paris')]);
    expect(at('machine:m2'), [('National IT', 'top'), ('Paris IT', null)]);
    expect(at('machine:gone'), isEmpty);
    final covers = fleet.groups[1].covers;
    expect(fleet.machinesOf('id of Paris IT', covers), ['m1', 'm2', 'm3']);
    expect(fleet.machinesIn('paris'), ['m1', 'm3']);
    expect(fleet.coversText(covers, (_) => 'Reception'), 'Paris and Reception');
    expect(fleet.coversText(covers, (_) => null), 'Paris and 1 machine');
  });

  test('groups from above come to a place, whether they reach it or not', () {
    List<(String?, String)> coming(Fleet fleet, String place) => [
      for (final (:group, :from) in fleet.comingTo(place)) (group.name, from),
    ];
    expect(coming(fleet, 'machine:m1'), [('National IT', 'top'), ('Paris IT', 'paris')]);
    expect(coming(fleet.withOwn('machine:m1', []), 'machine:m1'), coming(fleet, 'machine:m1'));
    // Not what covers it itself, nor what's kept out further up.
    expect(coming(fleet, 'machine:m2'), [('National IT', 'top')]);
    expect(coming(fleet.withOwn('fleet:paris', []), 'machine:m1'), [('Paris IT', 'paris')]);
    expect(coming(fleet, 'fleet:top'), isEmpty);
  });

  test('with only permissions of its own, a group has to be kept', () {
    const it = 'id of Paris IT';
    final (lab, kept) = (fleet.withOwn('fleet:lab', []), fleet.withOwn('fleet:lab', [it]));
    final covers = fleet.group(it)!.covers;
    expect(lab.reaching('machine:m3'), isEmpty);
    expect([for (final one in kept.reaching('machine:m3')) one.group.name], ['Paris IT']);
    expect(lab.machinesOf(it, covers), ['m1', 'm2']);
    expect(lab.machinesIn('paris'), ['m1', 'm3']);
    expect([for (final one in lab.peopleAt('machine:m3', 20)) one.address], ['kim@example.com']);
    expect(lab.held('ana', 'machine:m3', 20, 20), isEmpty);
    expect(lab.keptOutOf(it, covers), ['fleet:lab']);
    expect(kept.keptOutOf(it, covers), isEmpty);
    // One that's new isn't among those kept.
    expect(kept.keptOutOf(null, covers), ['fleet:lab']);
  });

  test('those who are kept out don\'t let themselves in', () {
    const it = 'id of Paris IT';
    bool put(Fleet fleet) => fleet.gives('access.people', it, [fleet.group(it)!.given], unixSeconds());
    final ana = company(me: 'ana');
    expect(put(ana), isTrue);
    expect(put(ana.withOwn('fleet:lab', [])), isTrue, reason: 'it isn\'t there either');
    expect(put(ana.withOwn('fleet:lab', [it])), isFalse);
    expect(put(ana.withOwn('fleet:lab', ['id of National IT', it])), isTrue);
    final national = ana.group('id of National IT')!;
    expect(ana.mayKeepOut(national, 'paris', null), isTrue);
    expect(company(me: 'ben').mayKeepOut(national, 'paris', null), isFalse);
  });

  test('everyone there now, and through what', () {
    List<String> at(String place, int now) => [
      for (final person in fleet.peopleAt(place, now)) '${person.address}: ${person.through.join(', ')}',
    ];
    expect(at('machine:m1', 20), [
      'ana@example.com: National IT, Paris IT',
      'ben@example.com: Paris IT',
      'kim@example.com: Owner',
    ]);
    // Ben's time is over, and Lee's has come.
    expect(at('machine:m1', 100), [
      'ana@example.com: National IT, Paris IT',
      'kim@example.com: Owner',
      'lee@example.com: Shared',
    ]);
  });

  test('what one of them may do, and where it comes from', () {
    List<String> of(String person, String place, int now) => [
      for (final (:section, :labels, :through) in fleet.reasons(person, place, now))
        '$section: ${labels.join(', ')} (${through.join(', ')})',
    ];
    expect(of('ben', 'machine:m1', 20), [
      'Screen: Watch the screen (Paris IT)',
      'Health: Numbers (Paris IT)',
      'As the signed-in user: Terminal (Paris IT)',
    ]);
    expect(of('ben', 'machine:m1', 100), isEmpty);
    expect(of('lee', 'machine:m1', 100), ['As web: Terminal (Shared)']);
    expect(of('kim', 'machine:m1', 20), ['Everything:  (Owner)']);
    final ana = of('ana', 'machine:m1', 20);
    expect(ana.first, 'Screen: Watch the screen (National IT, Paris IT)');
    expect(ana[1], startsWith('Screen: Sound, '));
    // Moving machines is about fleets, not about one machine.
    expect(ana.join(), isNot(contains('Move machines')));
    expect(of('ana', 'fleet:top', 20).join(), allOf(contains('Move machines'), isNot(contains('As System'))));
  });

  test('nobody gives more than they have, or for longer', () {
    bool may(String me, String permissions, String place, {int? until}) =>
        company(me: me).gives('access.groups', null, [
          (permissions: permissions.split(','), covers: [place]),
        ], until);
    expect(may('ana', 'terminal.open@any', 'fleet:paris'), isTrue);
    expect(may('ana', 'terminal.open@system', 'fleet:paris'), isFalse);
    expect(may('ben', 'screen.watch', 'fleet:paris'), isFalse);
    expect(may('kim', '*,*@any,*@system', 'fleet:top'), isTrue);
    // Ben's time there ends at 100.
    expect(fleet.held('ben', 'fleet:paris', 20, 100), contains('screen.watch'));
    for (final until in [101, null]) {
      expect(fleet.held('ben', 'fleet:paris', 20, until), isEmpty);
    }
    // In two places, what they have in both.
    final both = company(me: 'ana').mostAt(['fleet:paris', 'fleet:lyon']);
    expect(both, containsAll(['*', '*@any', 'screen.watch']));
    expect(company(me: 'lee').mostAt(['machine:m1', 'machine:m2']), isEmpty);
  });

  test('in words, the most first and each account once', () {
    expect(
      phrases(['screen.watch', 'screen.control', 'terminal.open@any', 'terminal.open@user', 'files.get@account:web']),
      ['open a terminal as any account', 'get files as web', 'use the mouse and keyboard'],
    );
    expect(phrases(['terminal.open@user', 'scripts.run@user', 'files.send@user', 'power.lock']), [
      'open a terminal, run scripts and send files as the signed-in user',
      'use the power menu',
    ]);
    expect(
      phrases(['*', '*@any', '*@system']).first,
      'open a terminal, run scripts and end processes as System and any account',
    );
    expect(phrases(['terminal.open@password', 'terminal.open@user']), [
      'open a terminal as any account they know the password of and the signed-in user',
    ]);
    expect(said('Ana', ['terminal.open@any'], 14), 'This lets Ana open a terminal as any account on 14 machines.');
    expect(said('Ana', [], 2), 'This lets Ana see 2 machines in their list, and no more.');
  });
}
