import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/activity.dart';
import 'package:hawk/format.dart';

// dashboard/src/activity.test.ts in Dart: change them together.

Happening event(String kind, [Map<String, Object?> details = const {}, Map<String, Object?> more = const {}]) =>
    Happening({
      'id': 1,
      'at': 0,
      'kind': kind,
      'userId': 2,
      'userEmail': 'bob@example.com',
      'details': details,
      ...more,
    });

void main() {
  test('what happened, and by whom', () {
    expect(event('shell_used').label, 'Used a shell');
    expect(event('something_new').label, 'something new');
    expect(event('power').actor, 'bob@example.com');
    const nobody = {'userId': null, 'userEmail': null};
    expect(event('backup_taken', {'terminal': true}, nobody).actor, 'the relay\'s terminal');
    expect(event('sign_in_failed', {}, nobody).actor, isNull);
  });

  test('categories ask for their kinds, everything for none', () {
    expect(Category.all.kinds, isEmpty);
    expect(Category.sessions.kinds, ['view_started', 'view_ended', 'view_rejected', 'view_elevated']);
    expect(Category.actions.kinds, containsAll(['ctrl_alt_del', 'end_process']));
    expect(Category.account.kinds, isNot(contains('power')));
  });

  test('the query carries only what\'s set', () {
    expect(activityPath(), '/api/audit');
    expect(activityPath(everyone: true, limit: 50), '/api/admin/audit?limit=50');
    expect(activityPath(machine: 'a b', before: 40, limit: 50), '/api/audit?machine=a+b&before=40&limit=50');
    expect(
      activityPath(category: Category.machines, since: 10),
      '/api/audit?kind=recommendation_changed%2Cmachine_enrolled%2Cmachine_renamed%2Cmachine_removed%2Cmachine_moved%2Cfleet_created%2Cfleet_renamed%2Cfleet_settings_changed%2Cfleet_removed%2C'
      'group_created%2Cgroup_changed%2Cgroup_removed%2Cgroup_joined%2Cgroup_left%2Cchange_proposed%2Cchange_agreed%2Cproposal_dropped%2Csecond_person_changed%2Cshare_granted%2Cshare_revoked&since=10',
    );
  });

  test('bytes and durations', () {
    expect([340, 1536, 50 * 1024 * 1024].map(formatBytes), ['340 B', '1.5 KB', '50 MB']);
    expect([8, 192, 3840].map(formatDuration), ['8s', '3m 12s', '1h 04m']);
  });

  test('details in a few words', () {
    final cases = {
      event('sign_in'): '',
      event('sign_in', {'factor': 'totp', 'newAddress': true}): 'with a code · from a new address',
      event('sign_in', {'newBrowser': true}): 'from a new browser',
      event('sign_in', {'newAddress': true, 'newBrowser': true}): 'from a new address and browser',
      event('sign_in', {'recoveryCode': true}): 'with a recovery code',
      event('sign_in', {'trustedDevice': true}): 'on a trusted browser',
      event('sign_in_failed', {'reason': 'wrong password'}): 'wrong password',
      event('view_ended', {'seconds': 192, 'filesDown': 2048}, {'through': 'share'}): '3m 12s · files ↓ 2.0 KB',
      event(
        'share_granted',
        {'singleView': true, 'permissions': 'screen.watch,screen.sound,clipboard.read'},
        {'subjectId': 3, 'subjectEmail': 'al@example.com'},
      ): 'al@example.com · View only · one visit',
      event('power', {}, {'through': 'owner'}): 'as the owner',
      event('machine_renamed', {'name': 'Study'}): 'to "Study"',
      event('mfa_added', {'factor': 'passkey', 'name': 'YubiKey'}): 'passkey · "YubiKey"',
      event('step_up', {'factor': 'passkey'}): 'with a passkey',
      event('mfa_policy_changed', {'trustedDeviceDays': 0}): 'no trusted browsers',
      event('mfa_policy_changed', {'trustedDeviceDays': 1}): 'browsers trusted for 1 day',
      event('mfa_policy_changed', {'trustedDeviceDays': 7}): 'browsers trusted for 7 days',
    };
    for (final MapEntry(key: happening, value: words) in cases.entries) {
      expect(happening.details, words);
    }
  });
}
