import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/kept.dart';

import 'fake_client.dart';

const relay = 'https://relay.example.com';

void main() {
  test('what was kept is there the next time', () async {
    final vault = FakeVault();
    final first = Kept(vault);
    await first.load();
    expect((first.session, first.email), (null, ''));
    expect(first.owners(relay), isEmpty);
    await first.signedIn(FakeClient(), pin: 'pin', email: 'you@example.com');
    await first.ownerSeen(relay, 'friend@example.com', 'one');
    first.pickShell('m1', (shell: 'fish', account: 'user', bits: null));
    first.pickShell('m2', (shell: 'cmd', account: 'system', bits: 32));
    await first.ownerSeen('https://other.example.com', 'friend@example.com', 'two');

    final next = Kept(vault);
    await next.load();
    expect((next.session, next.relay, next.pin, next.email), ('the session', relay, 'pin', 'you@example.com'));
    expect(next.owners(relay), {'friend@example.com': 'one'});
    expect(next.owners('https://other.example.com'), {'friend@example.com': 'two'});
    expect(next.shell('m1'), (shell: 'fish', account: 'user', bits: null));
    expect(next.shell('m2'), (shell: 'cmd', account: 'system', bits: 32));
    expect(next.shell('m3'), null);
  });

  test('a list of changes doesn\'t go back', () async {
    final vault = FakeVault();
    final first = Kept(vault);
    await first.listSeen(relay, 'home', 7);
    await first.listSeen(relay, 'home', 5);
    await first.listSeen(relay, 'other', 2);
    await first.listSeen('https://other.example.com', 'home', 1);
    expect(first.lists(relay), {'home': 7, 'other': 2});
    // Nor by one that was seen while the keyring was locked.
    vault.locked = true;
    final next = Kept(vault);
    await expectLater(next.listSeen(relay, 'home', 6), throwsA(anything));
    await expectLater(next.listSeen(relay, 'other', 3), throwsA(anything));
    vault.locked = false;
    await next.load();
    expect(next.lists(relay), {'home': 7, 'other': 3});
  });

  test('the sound stays off once turned off', () async {
    final vault = FakeVault();
    final first = Kept(vault);
    expect(first.muted, false);
    first.muted = true;
    await first.signedOut(byThem: true);
    final next = Kept(vault);
    await next.load();
    expect(next.muted, true);
  });

  test('what couldn\'t be read at the start isn\'t lost', () async {
    final vault = FakeVault(
      jsonEncode({
        'session': 'old',
        'owners': {
          relay: {'friend@example.com': 'seen first', 'other@example.com': 'theirs'},
        },
      }),
    );
    final before = vault.text;
    vault.locked = true;
    final kept = Kept(vault);
    await expectLater(kept.load(), throwsA(anything));
    await expectLater(kept.signedIn(FakeClient(), pin: '', email: 'you@example.com'), throwsA(anything));
    await expectLater(kept.ownerSeen(relay, 'friend@example.com', 'seen later'), throwsA(anything));
    expect(vault.text, before);

    vault.locked = false;
    await kept.ownerSeen(relay, 'new@example.com', 'new');
    expect(vault.all['session'], 'the session');
    // The first key seen for someone stays the one to go by.
    expect(kept.owners(relay), {
      'friend@example.com': 'seen first',
      'other@example.com': 'theirs',
      'new@example.com': 'new',
    });
  });

  test('a code stays until its machine is verified, or for a week', () async {
    final vault = FakeVault();
    final kept = Kept(vault)..load();
    await kept.codeMade('one', 'CODE1', fleet: 'home', into: 'paris');
    await kept.codeMade('two', 'CODE2', fleet: 'home', into: 'paris');
    final later = Kept(vault);
    await later.load();
    expect((later.code('one')?.code, later.code('two')?.code, later.code('three')?.code), ('CODE1', 'CODE2', null));
    expect(later.code('one'), (code: 'CODE1', fleet: 'home', into: 'paris'));
    await later.codeDone('one');
    expect((later.code('one')?.code, later.code('two')?.code), (null, 'CODE2'));

    final day = const Duration(days: 1).inMilliseconds;
    final now = DateTime.now().millisecondsSinceEpoch;
    final codes = {
      'recent': {'code': 'RECENT', 'fleet': 'home', 'into': 'home', 'made': now - 6 * day},
      'old': {'code': 'OLD', 'fleet': 'home', 'into': 'home', 'made': now - 8 * day},
      'odd': 5,
    };
    final old = Kept(vault..text = jsonEncode({'codes': codes}));
    await old.load();
    expect((old.code('recent')?.code, old.code('old')?.code, old.code('odd')?.code), ('RECENT', null, null));
    await old.codeMade('new', 'NEW', fleet: 'home', into: 'paris');
    expect((vault.all['codes']! as Map).keys, ['recent', 'new']);
  });

  test('a code made while the keyring was locked isn\'t lost', () async {
    final vault = FakeVault(
      jsonEncode({
        'codes': {
          'before': {'code': 'BEFORE', 'fleet': 'home', 'into': 'home', 'made': DateTime.now().millisecondsSinceEpoch},
        },
      }),
    );
    vault.locked = true;
    final kept = Kept(vault);
    await expectLater(kept.codeMade('now', 'NOW', fleet: 'home', into: 'paris'), throwsA(anything));
    expect(kept.code('now')?.code, 'NOW');
    vault.locked = false;
    await kept.codeMade('next', 'NEXT', fleet: 'home', into: 'paris');
    expect((vault.all['codes']! as Map).keys, ['before', 'now', 'next']);
  });

  test('a store with something else in it is as good as empty', () async {
    for (final text in ['', 'nonsense', '[]', '{"owners": 3, "shells": {"m1": 1}, "email": 5}']) {
      final kept = Kept(FakeVault(text));
      await kept.load();
      expect((kept.session, kept.email, kept.shell('m1')), (null, '', null));
      expect(kept.owners(relay), isEmpty);
      await kept.signedIn(FakeClient(), pin: '', email: 'you@example.com');
      expect(kept.session, 'the session');
    }
  });
}
