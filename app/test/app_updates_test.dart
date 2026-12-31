import 'dart:ui' show AppExitResponse;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/app_updates.dart';
import 'package:hawk/kept.dart';
import 'package:hawk/src/rust/api.dart';

import 'fake_client.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late FakeUpdater updater;
  late AppUpdates updates;

  setUp(() {
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    kept = Kept(FakeVault());
    updater = FakeUpdater()..next = const AppUpdate(version: '1.1.0');
    updates = AppUpdates(updater, every: null);
  });
  tearDown(() {
    updates.dispose();
    debugDefaultTargetPlatformOverride = null;
  });

  void choose(UpdatePolicy policy) => kept.updates = (policy: policy, channel: '', url: '', key: '');

  Future<void> start() async {
    updates.start();
    await pumpEventQueue();
  }

  Future<void> close() async => expect(await ServicesBinding.instance.handleRequestAppExit(), AppExitResponse.exit);

  test('one is only told of, unless it was chosen otherwise', () async {
    await start();
    expect((updates.found?.version, updates.ready), ('1.1.0', false));
    await close();
    expect(updater.calls, ['look']);
  });

  test('fetched by itself, and installed when the app closes', () async {
    choose(UpdatePolicy.auto);
    await start();
    expect(updates.ready, isTrue);
    expect(updater.calls, ['look', 'fetch 1.1.0']);
    await close();
    expect(updater.calls.last, 'install');
    // Closing isn't kept from happening by it.
    updater.error = 'the disk is full';
    await close();
  });

  test('or at once, when that is asked', () async {
    choose(UpdatePolicy.auto);
    await start();
    await updates.install();
    expect(updater.calls, ['look', 'fetch 1.1.0', 'install and restart', 'quit']);
    // It's done: not once more as the app closes.
    await close();
    expect(updater.calls.last, 'quit');
  });

  test('another program\'s to install is never fetched', () async {
    choose(UpdatePolicy.auto);
    updater.by = UpdatesBy.packageManager;
    await start();
    expect(updater.calls, ['look']);
  });

  test('a phone closes the app itself, and only when that is asked', () async {
    choose(UpdatePolicy.auto);
    updater.restarts = false;
    await start();
    expect(updates.ready, isTrue);
    await close();
    expect(updater.calls, ['look', 'fetch 1.1.0']);
    await updates.install();
    expect(updater.calls.skip(2), ['install and restart']);
    // They said no, or it went wrong: it can be tried again.
    expect((updates.ready, updates.busy), (true, false));
    updater.fail('the phone\'s storage is full');
    expect(updates.problem, 'the phone\'s storage is full');
    await updates.install();
    expect((updates.problem, updater.calls.last), (null, 'install and restart'));
  });

  test('nothing is looked for if it is off', () async {
    choose(UpdatePolicy.off);
    await start();
    expect(updater.calls, isEmpty);
    // Until it's asked for.
    await updates.look();
    expect(updates.found, isNotNull);
  });

  test('what went wrong is only said to who asked', () async {
    updater.error = 'no network';
    await start();
    expect(updates.problem, isNull);
    await updates.look();
    expect((updates.problem, updates.newest, updates.busy), ('no network', false, false));
  });

  test('a newer one takes the place of what was fetched', () async {
    choose(UpdatePolicy.auto);
    await start();
    updates.notNow();
    updater.next = const AppUpdate(version: '1.2.0');
    await updates.look();
    expect((updates.found?.version, updates.ready, updates.later), ('1.2.0', false, false));
  });
}
