import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/permissions.dart';

import 'fake_client.dart';

void main() {
  final all = [
    for (final section in [...sections, ...accountSections(const [], (_) => true)])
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
              r'\{\s*id: "([^"]+)",\s*label: "([^"]+)"(?:,\s*hint:\s*"([^"]+)")?(?:,\s*needs: "([^"]+)")?(?:,\s*feature: "([^"]+)")?(,\s*wide: true)?',
            )
            .allMatches(dashboard.substring(from, dashboard.indexOf('const TICKS')))
            .map((match) => [match[1], match[2], match[3], match[4], match[5], match[6] != null])
            .toList();
    expect([
      for (final section in sections)
        for (final tick in section.ticks) [tick.id, tick.label, tick.hint, tick.needs, tick.part, tick.wide],
    ], theirs);
    // And what's done as an account, with how that's put.
    String quoted(String? text) => text == null ? '' : '"$text"';
    for (final Tick(:id, :label, :hint, :needs, :part) in accountTicks) {
      final start = dashboard.indexOf('{ name: "$id", label: "$label"');
      final theirs = start < 0 ? '' : dashboard.substring(start, dashboard.indexOf('}', start));
      expect(theirs, allOf(contains(quoted(hint)), contains(quoted(needs)), contains('feature: "$part"')), reason: id);
      expect(theirs.contains('hint:'), hint != null, reason: id);
    }
    for (final section in accountSections(const ['web'], (_) => true)) {
      expect(dashboard, contains(': "${section.hint}"'), reason: section.whose);
    }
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
    expect(ticked(everything, 'machine.rename', on: false).toSet(), {
      ...all.where((id) => id != 'machine.rename' && !id.endsWith('@user') && !id.endsWith('@password')),
    });
    expect(ticked(everything, 'machine.rename', on: true), everything);
    // What there's no tick for stays.
    expect(ticked(['terminal.open@account:web'], 'power.lock', on: true), contains('terminal.open@account:web'));
  });

  test('accounts are ticked each by itself', () {
    bool everywhere(String part) => true;
    const web = '@account:web';
    expect(ticked([], 'files.drop', on: true), ['files.drop', 'files.send@user']);
    final some = ticked(['terminal.open@user'], 'files.get$web', on: true);
    expect(some, ['terminal.open@user', 'files.get$web', 'files.see$web']);
    expect(
      [for (final section in accountSections(accountsIn(some), everywhere)) section.name],
      ['As the signed-in user', 'As web', 'As any account, with its password', 'As any account', 'As System'],
    );
    expect(withoutAccount(some, 'web'), ['terminal.open@user']);
    // In "any account" already, and gone with it, like what needed it.
    final any = ticked([], 'files.see@any', on: true);
    expect((implied(any, 'files.see$web'), implied(any, 'files.see@any')), (true, false));
    final both = ticked(any, 'files.get$web', on: true);
    expect(both, ['files.see@any', 'files.get$web']);
    expect(ticked(both, 'files.see@any', on: false), isEmpty);
    // Files are never System's.
    expect(all.where((id) => id.endsWith('@system')), [
      'terminal.open@system',
      'scripts.run@system',
      'health.end@system',
    ]);
    expect(['kim', r'CORP\helper desk'].map(nameProblem), [null, null]);
    for (final name in ['root', 'System', r'NT AUTHORITY\SYSTEM', 'a,b', 'a\nb', 'x' * 201]) {
      expect(nameProblem(name), isNotNull, reason: name);
    }
    // Nothing that opens a terminal is ticked by itself.
    expect(
      (summary(firstSet(everywhere)), summary(firstSet((part) => part != 'screen'))),
      ('View only', 'Health only'),
    );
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
      for (final section in [...sectionsFor(noScreen), ...accountSections(const [], noScreen)])
        for (final tick in section.ticks) tick.id,
    ];
    expect((ticks.contains('files.send@user'), ticks.contains('files.drop')), (true, false));
    expect(summary(['screen.watch', 'power.lock']), 'Screen, Power');
    expect((summary(['*', '*@*']), summary([])), ('Owner', 'None'));
    expect(summary(['terminal.open@account:web', 'files.see@account:web']), 'Files, Terminal and scripts (as web)');
    expect(
      summary(['terminal.open@user', 'scripts.run@any', 'terminal.open@system']),
      'Terminal and scripts (also as any account, System)',
    );
    expect(summary(['terminal.open@password']), 'Terminal and scripts (as any account with its password)');
  });

  test('an account that takes its password', () {
    const given = ['scripts.run@password', 'scripts.run@account:web', 'terminal.open@any'];
    bool takes(String name, String account) => takesPassword(given, name, account);
    expect((takes('scripts.run', 'account:kim'), takes('scripts.run', 'account:web')), (true, false));
    expect((takes('scripts.run', 'user'), takes('scripts.run', 'system')), (false, false));
    expect(takes('terminal.open', 'account:kim'), false);
    expect((withPassword(given, 'scripts.run'), withPassword(given, 'terminal.open')), (true, false));
    // It's part of "any account", and there's no process ended that way.
    expect(implied(ticked([], 'terminal.open@any', on: true), 'terminal.open@password'), true);
    expect(all.where((id) => id.endsWith('@password')), [
      for (final name in ['terminal.open', 'scripts.run', 'files.see', 'files.get', 'files.send']) '$name@password',
    ]);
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
