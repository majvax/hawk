import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/machine_filter.dart';

import 'fake_client.dart';

void main() {
  final machines = [
    machine('Reception', tags: ['Office', 'Windows']),
    machine('Server', tags: ['office']),
    machine('Old laptop', tags: null),
  ];
  List<String> found(String text, [List<String> tags = const []]) => [
    for (final machine in MachineFilter(text: text, tags: tags).of(machines)) machine.name,
  ];

  test('words find machines by name, host, owner or tag', () {
    expect(const MachineFilter().of(machines), same(machines));
    expect(found('  LAP '), ['Old laptop']);
    expect(found('office'), ['Reception', 'Server']);
    expect(found('windows recep'), ['Reception']);
    expect(found('windows laptop'), isEmpty);
    expect(found('you@'), hasLength(3));
  });

  test('a machine has all the chosen tags', () {
    expect(found('', ['OFFICE']), ['Reception', 'Server']);
    expect(found('', ['office', 'windows']), ['Reception']);
    expect(found('server', ['windows']), isEmpty);
  });

  test('tags are counted and toggled whatever their case', () {
    expect(tagCounts(machines), [('Office', 2), ('Windows', 1)]);
    expect(toggleTag(['Office'], 'Home'), ['Office', 'Home']);
    expect(toggleTag(['Office', 'Home'], 'office'), ['Home']);
  });
}
