import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/permissions.dart';

import 'fake_client.dart';

void main() {
  final all = [
    for (final section in sections)
      for (final tick in section.ticks) tick.id,
  ];

  test('they\'re the ones machines go by, and in the dashboard\'s words', () {
    final names = RegExp(
      r'^pub const \w+: &str = "([^"]+)";',
      multiLine: true,
    ).allMatches(File('../client/src/may.rs').readAsStringSync()).map((match) => match[1]!).toSet();
    expect(names.length, greaterThan(30));
    expect({for (final id in all) id.split('@').first}, names);

    final dashboard = File('../dashboard/src/permissions.ts').readAsStringSync();
    final from = dashboard.indexOf('export const SECTIONS');
    final theirs =
        RegExp(
              r'\{\s*id: "([^"]+)",\s*label: "([^"]+)"(?:,\s*hint:\s*"([^"]+)")?(?:,\s*needs: "([^"]+)")?(?:,\s*feature: "([^"]+)")?',
            )
            .allMatches(dashboard.substring(from, dashboard.indexOf('const TICKS')))
            .map((match) => [match[1], match[2], match[3], match[4], match[5]])
            .toList();
    expect([
      for (final section in sections)
        for (final tick in section.ticks) [tick.id, tick.label, tick.hint, tick.needs, tick.part],
    ], theirs);
    for (final (name, set) in sets.where((set) => set.$2 != everything)) {
      expect(set.where((permission) => !all.contains(permission)), isEmpty, reason: name);
      expect(dashboard, contains('name: "$name"'));
    }
    expect(all.where((id) => !has(everything, id)), isEmpty);
  });

  test('a tick brings what it needs, and takes along what needs it', () {
    expect(ticked([], 'screen.control', on: true), ['screen.control', 'screen.watch']);
    expect(ticked(['screen.watch', 'screen.control', 'power.lock'], 'screen.watch', on: false), ['power.lock']);
    // One less than everything is all the others, each by itself.
    expect(ticked(everything, 'machine.rename', on: false).toSet(), {...all}..remove('machine.rename'));
    expect(ticked(everything, 'machine.rename', on: true), everything);
    // What there's no tick for stays.
    expect(ticked(['terminal.open@account:web'], 'power.lock', on: true), contains('terminal.open@account:web'));
  });

  test('in a word or two', () {
    for (final (name, permissions) in sets) {
      expect(summary(permissions), name);
    }
    bool noScreen(String part) => part != 'screen';
    // Without a screen there's nothing to view or control, nor to drop files on.
    final offered = setsFor(noScreen);
    expect([for (final (name, _) in offered) name], ['Terminal only', 'Health only', 'Technician', 'Administrators']);
    for (final (name, permissions) in offered) {
      expect(summary(permissions, noScreen), name);
    }
    final ticks = [
      for (final section in sectionsFor(noScreen))
        for (final tick in section.ticks) tick.id,
    ];
    expect((ticks.contains('files.send'), ticks.contains('files.drop')), (true, false));
    expect(summary(['screen.watch', 'power.lock']), 'Screen, Power');
    expect((summary(['*', '*@*']), summary([])), ('Owner', 'None'));
  });

  test('what a machine lets this account do', () {
    final theirs = machine('theirs', permissions: ['scripts.run@user', 'health.numbers']);
    expect((theirs.may('health.numbers'), theirs.may('health.history')), (true, false));
    expect((hasAsAny(theirs.permissions, 'scripts.run'), hasAsAny(theirs.permissions, 'health.end')), (true, false));
    expect(has(['terminal.open@any'], 'terminal.open@account:web'), true);
    expect(has(['terminal.open@any'], 'terminal.open@system'), false);
    expect((machine('mine').access, theirs.access), ('Owner', 'Terminal and scripts, Health'));
    expect(machine('new', added: false).access, 'Not added yet');
  });
}
