import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/proposals.dart';
import 'package:hawk/src/rust/api.dart';

import 'pages_test.dart' show company;

Proposal proposal(String kind, Map<String, String> fields, {bool mayDrop = false}) =>
    Proposal(number: 9, by: 'key of ana', time: 0, kind: kind, fields: fields, mayAgree: false, mayDrop: mayDrop);

void main() {
  test('a proposal says what it comes to', () {
    String told(String kind, Map<String, String> fields) =>
        proposalText(company(), proposal(kind, fields), (id) => 'the $id');
    expect(
      told('settings', {'id': 'paris', 'settings': '+shell.enabled=true'}),
      'Paris: Terminals on, for 2 machines.',
    );
    expect(
      told('put', {'group': 'it', 'address': 'lee@example.com', 'from': '-', 'until': '-'}),
      allOf(
        startsWith('Put lee@example.com in “Paris IT”. This lets lee@example.com watch the screen'),
        endsWith('on 2 machines. For how long: until it\'s taken back.'),
      ),
    );
    expect(
      told('share', {
        'machine': 'linux-box',
        'address': 'lee@example.com',
        'permissions': 'power.lock',
        'from': '-',
        'until': '-',
        'once': '1',
      }),
      startsWith(
        'Share the linux-box with lee@example.com. This lets lee@example.com use the power menu on 1 machine. For',
      ),
    );
    expect(
      told('group', {'id': 'it', 'name': 'Paris', 'permissions': 'power.lock', 'covers': 'fleet:home'}),
      'Change the group “Paris”, for Example Ltd. This lets 1 person use the power menu on 3 machines.',
    );
    expect(
      told('move-machine', {'id': 'linux-box', 'into': 'lyon'}),
      'Move the linux-box to Lyon, whose settings let people do more.',
    );
    expect(
      told('own', {'place': 'machine:linux-box', 'on': '0', 'kept': ''}),
      'Let groups from above reach the linux-box, which has only permissions of its own.',
    );
    expect(
      told('offer', {'address': 'lee@example.com', 'stays': ''}),
      'Hand Example Ltd over to lee@example.com, with 3 machines. Once they take it, you@example.com can\'t reach it any '
      'more.',
    );
    expect(
      told('offer', {'address': 'lee@example.com', 'stays': 'x'}),
      endsWith('until the new owner says otherwise.'),
    );
    expect(told('second-person', {'machines': '-', 'hours': '-'}), contains('One person is enough'));
    expect(
      told('second-person', {'machines': '10', 'hours': '72'}),
      allOf(contains('access to 10 machines or more, and'), endsWith('alone after 3 days.')),
    );
  });

  test('those with no say in it only see it with "See who has access"', () {
    Fleet as(String me, {bool mayDrop = false}) {
      final Fleet(:id, :owner, :ownerAddress, :fleets, :machines, :groups) = company();
      return Fleet(
        id: id,
        owner: owner,
        ownerAddress: ownerAddress,
        me: me,
        fleets: fleets,
        machines: machines,
        groups: groups,
        proposals: [proposal('settings', const {}, mayDrop: mayDrop)],
      );
    }

    expect(proposalsFor(as('key of ana')), hasLength(1));
    expect(proposalsFor(as('key of kim')), isEmpty);
    expect(proposalsFor(as('key of kim', mayDrop: true)), hasLength(1));
  });
}
