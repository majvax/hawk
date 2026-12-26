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
