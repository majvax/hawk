import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/machine_groups.dart';
import 'package:hawk/src/rust/api.dart';

import 'fake_client.dart';

void main() {
  Fleet list(String owner, String name) => Fleet(
    id: 'top',
    owner: owner,
    ownerAddress: 'you@example.com',
    me: 'me',
    proposals: const [],
    keys: const [],
    groups: const [],
    fleets: [
      InnerFleet(id: 'top', name: name),
      const InnerFleet(id: 'paris', name: 'Paris', parent: 'top'),
      const InnerFleet(id: 'front', name: 'Front desk', parent: 'paris'),
    ],
    machines: const [
      ListedMachine(id: 'PC', fleet: 'top'),
      ListedMachine(id: 'Till', fleet: 'front'),
    ],
  );
  List<Object> shown(List<MachineGroup> groups) => [
    for (final (:name, :machines) in groups) [name, for (final machine in machines) machine.name],
  ];

  test('a fleet goes by its path, and a person\'s own by whose it is', () {
    expect(fleetNames(list('me', 'you@example.com')), {'PC': 'Your machines', 'Till': 'Paris / Front desk'});
    expect(fleetNames(list('them', 'you@example.com'))['PC'], 'Shared by you@example.com');
    expect(fleetNames(list('them', 'Company')).values, ['Company', 'Company / Paris / Front desk']);
  });

  test('machines are grouped by fleet, those in none last', () {
    final machines = [
      machine('Till'),
      machine('New', added: false),
      machine('PC'),
      machine('Studio', permissions: named('View only')),
    ];
    expect(shown(groupMachines(machines, GroupBy.fleet, {'Till': 'Paris', 'PC': 'Your machines'})), [
      ['Paris', 'Till'],
      ['Shared by friend@example.com', 'Studio'],
      ['Your machines', 'PC'],
      ['Not added yet', 'New'],
    ]);
  });

  test('a machine is under each of its tags, whatever their case', () {
    final machines = [
      machine('A', tags: ['Office', 'Windows']),
      machine('B', tags: ['office']),
      machine('C'),
    ];
    expect(shown(groupMachines(machines, GroupBy.tag, const {})), [
      ['Office', 'A', 'B'],
      ['Windows', 'A'],
      ['Without a tag', 'C'],
    ]);
    expect(shown(groupMachines(machines, GroupBy.none, const {})), [
      ['', 'A', 'B', 'C'],
    ]);
    expect(groupMachines(const [], GroupBy.none, const {}), isEmpty);
  });
}
