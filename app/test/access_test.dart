import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/access.dart';
import 'package:hawk/permissions.dart';
import 'package:hawk/src/rust/api.dart';

List<String> named(String name) => sets.firstWhere((set) => set.$1 == name).$2;
bool all(String part) => true;

/// Paris in Company, with two machines, and one at the top. Technicians reach
/// all of it; Ben was among them, and Max will be. Lee was given one machine,
/// and another for a visit. As in dashboard/src/accessTable.test.ts.
Fleet company({bool visited = false}) {
  Member person(String name, {int? from, int? until}) =>
      Member(person: name, address: '$name@example.com', from: from, until: until);
  Group share(String id, String machine, String who, List<String> permissions, {bool once = false}) => Group(
    id: id,
    permissions: permissions,
    covers: ['machine:$machine'],
    people: [person(who)],
    once: once,
    used: once && visited,
  );
  return Fleet(
    id: 'top',
    owner: 'kim',
    ownerAddress: 'kim@example.com',
    me: 'kim',
    fleets: const [
      InnerFleet(id: 'top', name: 'Company'),
      InnerFleet(id: 'paris', name: 'Paris', parent: 'top'),
    ],
    machines: const [
      ListedMachine(id: 'm0', fleet: 'top'),
      ListedMachine(id: 'm1', fleet: 'paris'),
      ListedMachine(id: 'm2', fleet: 'paris'),
    ],
    groups: [
      Group(
        id: 'tech',
        name: 'Technicians',
        permissions: named('Can control'),
        covers: const ['fleet:top'],
        people: [person('ana'), person('ben', until: 500), person('max', from: 9999999999)],
        once: false,
        used: false,
      ),
      share('s1', 'm1', 'lee', named('Can watch')),
      share('s2', 'm2', 'lee', named('Can watch'), once: true),
      share('s3', 'm1', 'ana', const ['terminal.open@user']),
    ],
    proposals: const [],
    keys: const [],
  );
}

void main() {
  const now = 1000;

  test('everyone with something there, the owner first', () {
    List<String> who(String id, List<String> machines, {bool visited = false}) => [
      for (final person in company(visited: visited).peopleOf(id, machines, now)) person.address.split('@').first,
    ];
    expect(who('top', ['m0', 'm1', 'm2']), ['kim', 'ana', 'lee', 'max']);
    expect(who('top', ['m0']), ['kim', 'ana', 'max']);
    expect(who('paris', ['m2'], visited: true), ['kim', 'ana', 'max']);
  });

  test('a cell says what they may do, and why', () {
    Cell cell(String who, String machine, {bool visited = false}) =>
        cellOf(company(visited: visited).accessOf(who, machine, now), all);
    expect(cell('ana', 'm0'), (text: 'Can control', note: 'Technicians', later: false));
    // Both together.
    expect(cell('ana', 'm1'), (text: 'Can control +', note: 'Technicians', later: false));
    expect(cell('lee', 'm1'), (text: 'Can watch', note: '', later: false));
    expect(cell('lee', 'm2'), (text: 'Can watch', note: 'one visit', later: false));
    expect(cell('lee', 'm2', visited: true), (text: '', note: 'Over', later: false));
    expect(cell('lee', 'm0'), (text: '', note: '', later: false));
    expect(cell('ben', 'm0'), (text: '', note: '', later: false));
    final (:text, :note, :later) = cell('max', 'm0');
    expect((text, later), ('Can control', true));
    expect(note, startsWith('Technicians from '));
  });

  test('the share is the one of that machine', () {
    final share = company().accessOf('lee', 'm2', now).share!.share;
    expect((share.id, share.once), ('s2', true));
    expect(company().accessOf('ana', 'm2', now).share, isNull);
    expect(company().shareWith('lee@example.com', 'm1')?.id, 's1');
    expect(company().shareWith('lee@example.com', 'm0'), isNull);
  });

  test('finding people, or machines', () {
    (List<String>, List<String>) find(String text) {
      final found = finding(text, ['ana', 'ben'], ['Bench', 'Desk'], person: (one) => one, machine: (one) => one);
      return (found.people, found.machines);
    }

    expect(find('').toString(), '([ana, ben], [Bench, Desk])');
    expect(find('desk').toString(), '([ana, ben], [Desk])');
    expect(find(' BEN').toString(), '([ben], [Bench])');
    expect(find('zoe').toString(), '([], [])');
  });

  test('the largest set there is in it, where there\'s little room', () {
    for (final (name, permissions) in sets) {
      expect(levelOf(permissions), name);
    }
    bool noScreen(String part) => part != 'screen';
    expect(levelOf([...named('Can watch'), 'power.lock']), 'Can watch +');
    expect(levelOf(['power.lock']), 'Power');
    expect(levelOf(['*', '*@*']), 'Owner');
    // What a machine doesn't have isn't said.
    expect(levelOf([...named('Can watch'), 'power.lock'], noScreen), 'Power');
    expect(levelOf(named('Can watch'), noScreen), '');
    expect(levelOf(named('Full control'), noScreen), 'Full control');
    // What's chosen at first is something they may give.
    expect(firstSet(all, most: named('Health only')), named('Health only'));
    expect(firstSet(all, most: ['power.lock']), isEmpty);
  });
}
