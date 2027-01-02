import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/alerts.dart';
import 'package:hawk/app_updates.dart';
import 'package:hawk/chart.dart';
import 'package:hawk/controls.dart';
import 'package:hawk/fleet_settings_block.dart';
import 'package:hawk/groups.dart' show Tree;
import 'package:hawk/kept.dart';
import 'package:hawk/machine_alerts.dart';
import 'package:hawk/machines_page.dart';
import 'package:hawk/sign_in_page.dart';
import 'package:hawk/local_files.dart';
import 'package:hawk/main.dart';
import 'package:hawk/relay_settings.dart';
import 'package:hawk/relay.dart';
import 'package:hawk/shells.dart';
import 'package:hawk/src/rust/api.dart';
import 'package:hawk/terminal_pane.dart';
import 'package:hawk/machine_settings.dart';
import 'package:hawk/theme.dart';
import 'package:hawk/touch_view.dart';
import 'package:hawk/two_factor.dart';
import 'package:hawk/widgets.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_client.dart';

/// Example Ltd with Paris and Lyon: Paris IT is in Paris, with Kim, and
/// National IT everywhere, with Ana.
Fleet company({
  String me = 'my key',
  SecondPerson? rule,
  List<Proposal> proposals = const [],
  Offer? offer,
  List<FleetKey> keys = const [],
}) => Fleet(
  id: 'home',
  owner: 'my key',
  ownerAddress: me == 'my key' ? 'you@example.com' : 'owner@example.com',
  me: me,
  secondPerson: rule,
  proposals: proposals,
  offer: offer,
  keys: keys,
  fleets: const [
    InnerFleet(id: 'home', name: 'Example Ltd'),
    InnerFleet(id: 'paris', name: 'Paris', parent: 'home'),
    InnerFleet(id: 'lyon', name: 'Lyon', parent: 'home'),
  ],
  machines: const [
    ListedMachine(id: 'Living room PC', fleet: 'paris'),
    ListedMachine(id: 'linux-box', fleet: 'paris'),
    ListedMachine(id: 'Old laptop', fleet: 'lyon'),
  ],
  groups: [
    const Group(
      id: 'national',
      name: 'National IT',
      permissions: ['screen.watch', 'power.lock', 'access.see', 'access.people', 'access.groups'],
      covers: ['fleet:home'],
      people: [Member(person: 'key of ana', address: 'ana@example.com')],
      once: false,
      used: false,
    ),
    Group(
      id: 'it',
      name: 'Paris IT',
      permissions: named('Can watch'),
      covers: const ['fleet:paris'],
      people: const [Member(person: 'key of kim', address: 'kim@example.com')],
      once: false,
      used: false,
    ),
  ],
);

const phone = Size(390, 780);
const desktop = Size(1280, 800);

/// Set to a folder to get a picture of each page there.
const pictures = String.fromEnvironment('PICTURES');

Future<void> picture(WidgetTester tester, String name) async {
  if (pictures.isEmpty) return;
  await expectLater(find.byType(HawkApp), matchesGoldenFile(Uri.file('$pictures/$name.png')));
}

void main() {
  setUpAll(() async {
    final sans = FontLoader('IBM Plex Sans');
    for (final weight in ['Regular', 'Medium', 'SemiBold', 'Bold']) {
      sans.addFont(rootBundle.load('fonts/IBMPlexSans-$weight.ttf'));
    }
    final mono = FontLoader('IBM Plex Mono')..addFont(rootBundle.load('fonts/IBMPlexMono-Regular.ttf'));
    final icons = FontLoader('MaterialIcons')..addFont(rootBundle.load('fonts/MaterialIcons-Regular.otf'));
    await Future.wait([sans.load(), mono.load(), icons.load()]);
  });

  late FakeUpdater updater;
  setUp(() {
    kept = Kept(FakeVault());
    updater = FakeUpdater();
    updates = AppUpdates(updater, every: null);
    addTearDown(() => updates.dispose());
    Hawk.look.value = Hawk.accents.first.$1;
  });

  void sized(WidgetTester tester, Size size) {
    tester.view.devicePixelRatio = 2;
    tester.view.physicalSize = size * 2;
    addTearDown(tester.view.reset);
  }

  Future<FakeClient> open(WidgetTester tester, Size size, List<Machine> machines, {bool encrypted = true}) async {
    sized(tester, size);
    final client = FakeClient(encrypted: encrypted);
    await tester.pumpWidget(
      HawkApp(
        home: MachinesPage(client: client, account: 'you@example.com'),
      ),
    );
    client.show(machines);
    await tester.pumpAndSettle();
    return client;
  }

  Future<void> press(WidgetTester tester, String text) async {
    await tester.ensureVisible(find.text(text).first);
    await tester.pumpAndSettle();
    await tester.tap(find.text(text).first);
    await tester.pumpAndSettle();
  }

  /// A machine's own tab: its Settings go by the same name as the page of
  /// the bar above.
  Future<void> tab(WidgetTester tester, String name) async {
    final tabs = find.byWidgetPredicate((one) => one is HawkTabs);
    final tab = find.descendant(of: tabs, matching: find.text(name)).last;
    await tester.ensureVisible(tab);
    await tester.pumpAndSettle();
    await tester.tap(tab);
    await tester.pumpAndSettle();
  }

  /// Its alerts, from its settings.
  Future<void> alertsOf(WidgetTester tester) async {
    await tab(tester, 'SETTINGS');
    await tester.ensureVisible(find.text('CHANGE'));
    await tester.pumpAndSettle();
    await press(tester, 'CHANGE');
  }

  /// One of the few settings of a machine that come first.
  Future<void> pick(WidgetTester tester, String setting, String value) async {
    final option = find.descendant(
      of: find.widgetWithText(SettingRow, setting),
      matching: find.descendant(of: find.byType(Segmented<String>), matching: find.text(value)),
    );
    await tester.ensureVisible(option);
    await tester.pumpAndSettle();
    await tester.tap(option);
    await tester.pumpAndSettle();
  }

  /// More of a machine's overview.
  Future<void> detail(WidgetTester tester, String name) async {
    await press(tester, 'HARDWARE AND PROGRAMS');
    if (name != 'Hardware and programs') await press(tester, name);
  }

  final few = [
    machine('Living room PC', watching: ['friend@example.com']),
    machine('linux-box', hasScreen: false),
    machine('Studio', permissions: named('Can control')),
    machine('Old laptop', online: false),
  ];
  final both = TargetPlatformVariant({TargetPlatform.android, TargetPlatform.linux});

  testWidgets('signing in fits both sizes', (tester) async {
    for (final (name, size) in [('phone', phone), ('desktop', desktop)]) {
      sized(tester, size);
      await tester.pumpWidget(const HawkApp());
      await tester.pumpAndSettle();
      expect(find.text('LOG IN'), findsOneWidget);
      await picture(tester, 'sign-in-$name-${debugDefaultTargetPlatformOverride!.name}');
    }
  }, variant: both);

  testWidgets('a new version is told of below the status bar', (tester) async {
    sized(tester, phone);
    tester.view.padding = FakeViewPadding(top: 40 * tester.view.devicePixelRatio);
    addTearDown(tester.view.resetPadding);
    await tester.pumpWidget(const HawkApp());
    await tester.pumpAndSettle();
    final logo = tester.getTopLeft(find.byType(Wordmark).first).dy;
    updater.next = const AppUpdate(version: '1.1.0');
    await updates.look();
    await tester.pumpAndSettle();
    final notice = find.textContaining('Hawk 1.1.0 is out');
    expect(tester.getTopLeft(notice).dy, greaterThanOrEqualTo(40));
    // Room for the bar is only made once.
    final below = tester.getBottomLeft(find.byType(UpdateNotice)).dy;
    expect(tester.getTopLeft(find.byType(Wordmark).first).dy, moreOrLessEquals(below + logo - 40, epsilon: 1));
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a phone is told that installing closes the app', (tester) async {
    updater.restarts = false;
    updater.next = const AppUpdate(version: '1.1.0');
    kept.updates = (policy: UpdatePolicy.auto, channel: '', url: '', key: '');
    await open(tester, phone, few);
    // As the start page does.
    updates.start();
    await tester.pumpAndSettle();
    expect(find.textContaining('Hawk 1.1.0 is ready. Installing it closes the app'), findsOneWidget);
    await tester.tap(find.bySemanticsLabel('Settings').first);
    await tester.pumpAndSettle();
    expect(find.text('Fetch it'), findsOneWidget);
    await tester.ensureVisible(find.text('App updates'));
    await tester.pumpAndSettle();
    await picture(tester, 'app-updates-android');
    await press(tester, 'INSTALL 1.1.0');
    expect(updater.calls, ['look', 'fetch 1.1.0', 'install and restart']);
    updater.fail('the phone\'s storage is full');
    await tester.pumpAndSettle();
    expect(find.textContaining('the phone\'s storage is full'), findsWidgets);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  for (final (name, size) in [('phone', phone), ('desktop', desktop)]) {
    testWidgets('a new version is told of, and installed when asked, on a $name', (tester) async {
      sized(tester, size);
      updater.next = const AppUpdate(version: '1.1.0', notes: 'https://example.com/v1.1.0');
      await tester.pumpWidget(const HawkApp());
      await tester.pumpAndSettle();
      expect(find.textContaining('Hawk 1.1.0 is out; you have 1.0.0.'), findsOneWidget);
      expect(find.text('LOG IN'), findsOneWidget);
      await press(tester, 'WHAT\'S NEW');
      updater.error = 'the disk is full';
      await press(tester, 'INSTALL AND RESTART');
      expect(find.textContaining('(the disk is full)'), findsOneWidget);
      updater.error = null;
      await press(tester, 'INSTALL AND RESTART');
      expect(updater.calls, [
        'look',
        'open https://example.com/v1.1.0',
        'fetch 1.1.0',
        'fetch 1.1.0',
        'install and restart',
        'quit',
      ]);
      await press(tester, 'LATER');
      expect(find.textContaining('is out'), findsNothing);
    }, variant: TargetPlatformVariant.only(TargetPlatform.windows));

    testWidgets('how the app is kept up to date, on a $name', (tester) async {
      await open(tester, size, few);
      await tester.tap(size == phone ? find.bySemanticsLabel('Settings').first : find.text('SETTINGS').first);
      await tester.pumpAndSettle();
      expect(find.textContaining('This app is version 1.0.0.'), findsOneWidget);
      await press(tester, 'LOOK FOR A NEW VERSION');
      expect(find.text('This is the newest.'), findsOneWidget);
      await press(tester, 'Beta');
      expect(find.text('This is the newest.'), findsNothing);
      await press(tester, 'Install it');
      final feed = find.widgetWithText(Entry, 'https://…/hawk-{channel}.json');
      await tester.ensureVisible(feed);
      await tester.enterText(feed, 'https://example.org/hawk-{channel}.json');
      await tester.pump();
      await press(tester, 'SAVE');
      updater.next = const AppUpdate(version: '1.1.0-rc.1', notes: 'https://example.com/v1.1.0-rc.1');
      await press(tester, 'LOOK FOR A NEW VERSION');
      expect(updater.calls, ['look', 'look beta https://example.org/hawk-{channel}.json']);
      expect(kept.updates.policy, UpdatePolicy.auto);
      await tester.ensureVisible(find.text('App updates'));
      await tester.pumpAndSettle();
      await picture(tester, 'app-updates-$name');
      await press(tester, 'INSTALL 1.1.0-RC.1 AND RESTART');
      expect(updater.calls.skip(2), ['fetch 1.1.0-rc.1', 'install and restart', 'quit']);
      updater.error = 'couldn\'t reach the release feed';
      await press(tester, 'Stable');
      await press(tester, 'LOOK FOR A NEW VERSION');
      expect(find.text('couldn\'t reach the release feed'), findsOneWidget);
    }, variant: TargetPlatformVariant.only(TargetPlatform.linux));
  }

  testWidgets('people ask for an account where they can', (tester) async {
    sized(tester, phone);
    final client = FakeClient();
    await tester.pumpWidget(HawkApp(home: SignInPage(create: ({required relay, pin}) => client)));
    Future<void> fill(int field, String text) => tester.enterText(find.byType(TextField).at(field), text);

    await fill(0, '');
    await press(tester, 'JOIN WITHOUT ONE');
    expect(find.textContaining('address first'), findsWidgets);
    await fill(0, 'relay.example.com');
    await press(tester, 'JOIN WITHOUT ONE');
    expect(find.textContaining('by invitation only'), findsOneWidget);

    client.who = WhoCanJoin.approved;
    client.waits = const Waits(confirm: true, approval: true);
    client.operators = const OperatorsSee(machines: true, actions: false);
    await press(tester, 'JOIN WITHOUT ONE');
    expect(find.text('Ask for an account'), findsOneWidget);
    expect(find.text('The names of your machines, and which are online'), findsOneWidget);
    expect(find.textContaining('They aren\'t shown what\'s done on them, but'), findsOneWidget);
    await fill(0, 'kim@example.com');
    await fill(1, 'long enough now');
    await fill(2, 'long enough now');
    await fill(3, 'Kim, from work');
    await picture(tester, 'ask-to-join');
    await press(tester, 'ASK FOR IT');
    expect(client.calls, ['kim@example.com signed up with long enough now, as Kim, from work']);
    expect(find.text('Check your email'), findsOneWidget);
    expect(find.textContaining('a link to kim@example.com'), findsOneWidget);
    expect(find.textContaining('has to approve'), findsOneWidget);
    await press(tester, 'GO TO SIGN IN');
    expect(find.text('Sign in'), findsOneWidget);
    expect(find.text('https://relay.example.com'), findsOneWidget);

    // Not through the invite's step.
    client.who = WhoCanJoin.anyone;
    await press(tester, 'JOIN WITHOUT ONE');
    expect(find.text('Create your account'), findsOneWidget);
    await press(tester, 'BACK');
    expect(find.text('Sign in'), findsOneWidget);
  });

  testWidgets('an invite makes an account', (tester) async {
    sized(tester, debugDefaultTargetPlatformOverride == TargetPlatform.android ? phone : desktop);
    kept = Kept(FakeVault());
    final client = FakeClient(encrypted: false);
    final relays = <(String, String?)>[];
    await tester.pumpWidget(
      HawkApp(
        home: SignInPage(
          create: ({required relay, pin}) {
            relays.add((relay, pin));
            return client;
          },
        ),
      ),
    );
    Future<void> fill(int field, String text) => tester.enterText(find.byType(EditableText).at(field), text);

    await press(tester, 'I HAVE AN INVITE');
    await fill(0, 'http://relay.example.com/invite/used');
    await press(tester, 'CONTINUE');
    // The relay's warning comes first here too.
    await press(tester, 'CANCEL');
    expect(find.text('Use an invite'), findsOneWidget);
    await press(tester, 'CONTINUE');
    await press(tester, 'GO ON');
    expect(find.textContaining('already used'), findsOneWidget);

    client.invitesAdmin = true;
    await fill(0, 'http://relay.example.com/invite/good');
    await fill(1, 'the pin');
    await press(tester, 'CONTINUE');
    await press(tester, 'GO ON');
    expect(relays.last, ('http://relay.example.com/invite/good', 'the pin'));
    expect(find.text('Create the admin account'), findsOneWidget);
    expect(find.textContaining('Nobody can recover'), findsOneWidget);
    await press(tester, 'BACK');
    client
      ..invitesAdmin = false
      ..invited = 'kim@example.com';
    await press(tester, 'CONTINUE');
    await press(tester, 'GO ON');
    // Only the password and once more.
    expect(find.text('The invite is for kim@example.com.'), findsOneWidget);
    expect(find.byType(EditableText), findsNWidgets(2));
    await press(tester, 'BACK');
    client.invited = null;
    await press(tester, 'CONTINUE');
    await press(tester, 'GO ON');
    expect(find.text('Create your account'), findsOneWidget);
    expect(find.textContaining('already used'), findsNothing);
    await picture(tester, 'sign-up-${debugDefaultTargetPlatformOverride!.name}');

    await fill(0, 'new@example.com');
    await fill(1, 'too short');
    await fill(2, 'too short');
    await press(tester, 'CREATE ACCOUNT');
    expect(find.textContaining('at least 10 characters'), findsOneWidget);
    await fill(1, 'long enough now');
    await press(tester, 'CREATE ACCOUNT');
    expect(find.textContaining('aren\'t the same'), findsOneWidget);
    expect(client.calls, isEmpty);
    await fill(2, 'long enough now');
    await press(tester, 'CREATE ACCOUNT');
    expect(client.calls.first, 'new@example.com signed up with long enough now');
    client.show(const []);
    await tester.pumpAndSettle();
    expect(find.byType(MachinesPage), findsOneWidget);
    expect(kept.email, 'new@example.com');
  }, variant: both);

  testWidgets('the app starts signed in, until the session is over', (tester) async {
    sized(tester, desktop);
    final before = FakeVault();
    await Kept(before).signedIn(FakeClient(), pin: '', email: 'you@example.com');
    kept = Kept(before);
    final client = FakeClient();
    final resumed = <String>[];
    Client resume(String session) {
      resumed.add(session);
      return client;
    }

    await tester.pumpWidget(HawkApp(home: StartPage(resume: resume)));
    client.show(few);
    await tester.pumpAndSettle();
    expect(resumed, ['the session']);
    expect(find.text('Living room PC'), findsOneWidget);
    expect(find.text('you@example.com'), findsOneWidget);

    client.events.add(const AppEvent.signedOut(reason: 'the session is over: sign in again', over: true));
    await tester.pumpAndSettle();
    expect(find.textContaining('session is over'), findsOneWidget);
    // All that's left to type is the password.
    expect(find.text('https://relay.example.com'), findsOneWidget);
    expect(find.text('you@example.com'), findsOneWidget);
    await tester.pump();
    expect(tester.widget<EditableText>(find.byType(EditableText).last).focusNode.hasFocus, isTrue);
    expect(before.all['session'], null);
    await picture(tester, 'signed-out-desktop');
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('a relay the app is too old for doesn\'t end the session', (tester) async {
    final vault = FakeVault();
    kept = Kept(vault);
    await kept.signedIn(FakeClient(), pin: '', email: 'you@example.com');
    final client = await open(tester, phone, few);
    client.events.add(const AppEvent.signedOut(reason: 'this relay is newer than the app', over: false));
    await tester.pumpAndSettle();
    expect(find.text('LOG IN'), findsOneWidget);
    expect(vault.all['session'], 'the session');
  }, variant: both);

  testWidgets('a session that can\'t be read means signing in', (tester) async {
    for (final vault in [FakeVault('{"session": "x"}'), FakeVault()..locked = true, FakeVault('not json')]) {
      sized(tester, phone);
      kept = Kept(vault);
      await tester.pumpWidget(
        HawkApp(
          key: UniqueKey(),
          home: StartPage(resume: (_) => throw 'broken'),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('LOG IN'), findsOneWidget);
    }
  }, variant: both);

  testWidgets('logging out forgets the session, and who it was', (tester) async {
    final vault = FakeVault();
    kept = Kept(vault);
    await kept.signedIn(FakeClient(), pin: 'pin', email: 'you@example.com');
    final client = await open(tester, phone, few);
    client.events.add(const AppEvent.ownerSeen(email: 'friend@example.com', key: 'a2V5'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('SETTINGS'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('LOG OUT'));
    await tester.pumpAndSettle();
    expect(client.calls, ['log out']);
    expect(find.text('https://relay.example.com'), findsOneWidget);
    expect(find.text('you@example.com'), findsNothing);
    expect(vault.text, isNot(contains('you@example.com')));
    expect(vault.text, isNot(contains('the session')));
    expect(kept.owners('https://relay.example.com'), {'friend@example.com': 'a2V5'});
  }, variant: both);

  testWidgets('a phone shows the list, then one machine, and Back returns', (tester) async {
    await open(tester, phone, few);
    expect(find.text('CONNECT'), findsNWidgets(3));
    await picture(tester, 'list-phone');
    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    expect(find.text('CONNECT'), findsOneWidget);
    expect(find.text('linux-box'), findsNothing);
    await picture(tester, 'machine-phone');
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    expect(find.text('linux-box'), findsWidgets);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a wide window shows all the machines, then one', (tester) async {
    // As a system without the app's video part answers.
    tester.binding.defaultBinaryMessenger.setMockMessageHandler('hawk/video', (_) async => null);
    final client = await open(tester, desktop, few);
    expect(find.text('3 of 4 online'), findsOneWidget);
    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    expect(find.text('Old laptop'), findsNothing);
    // Its own page looks at it, which nobody is told of.
    expect(client.calls, ['look at Living room PC']);
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    expect(find.textContaining('on this system yet'), findsOneWidget);
    expect(client.calls.skip(1), ['stop', 'watch Living room PC without its screen']);
    await picture(tester, 'view-unsupported');
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('the keyboard goes from the chosen machine to its Connect', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMessageHandler('hawk/video', (_) async => null);
    await open(tester, desktop, [machine('Living room PC')]);
    // The four pages, log out, the list, the five other times, adding one,
    // the machine.
    for (var i = 0; i < 13; i++) {
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    }
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    // Back to them, then Connect.
    for (var i = 0; i < 2; i++) {
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    }
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    expect(find.textContaining('on this system yet'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('a machine without a screen offers none', (tester) async {
    await open(tester, phone, few);
    await tester.tap(find.text('linux-box').first);
    await tester.pumpAndSettle();
    expect(find.text('CONNECT'), findsNothing);
    expect(find.textContaining('has no screen'), findsOneWidget);
  }, variant: both);

  testWidgets('an offline machine can\'t be connected to', (tester) async {
    final client = await open(tester, phone, few);
    await tester.tap(find.text('Old laptop'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    expect(client.calls, isEmpty);
    expect(find.text('Last seen'), findsOneWidget);
  }, variant: both);

  testWidgets('nothing to show yet, on a relay without TLS', (tester) async {
    await open(tester, phone, [], encrypted: false);
    expect(find.text('No machines yet'), findsOneWidget);
    expect(find.text('No TLS'), findsOneWidget);
    await picture(tester, 'empty-phone');
  }, variant: both);

  testWidgets('the live view: watching, then taking control', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    final client = await open(tester, phone, few);
    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    expect(client.calls, ['look at Living room PC', 'stop', 'watch Living room PC']);

    const stats = Stats(received: 60, shown: 60, kbps: 8200, decodeMs: 1.2, roundTripMs: 24);
    client.events
      ..add(
        const AppEvent.watching(
          permissions: owners,
          shell: true,
          clipboard: true,
          pictures: true,
          files: true,
          metrics: true,
        ),
      )
      ..add(const AppEvent.stats(stats: stats));
    await tester.pumpAndSettle();
    expect(find.text('LIVE'), findsOneWidget);
    await picture(tester, 'live-phone');

    await tester.tap(find.text('TAKE CONTROL'));
    await tester.pumpAndSettle();
    await picture(tester, 'code-phone');
    await tester.enterText(find.byType(TextField).last, '123456');
    await tester.tap(find.text('CONFIRM'));
    await tester.pumpAndSettle();
    expect(client.calls.last, 'code 123456');

    client.events.add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    expect(find.text('CONTROL'), findsOneWidget);
    await picture(tester, 'control-phone');

    await tester.tap(find.bySemanticsLabel('Disconnect').first);
    await tester.pumpAndSettle();
    // Back on its page.
    expect(client.calls.skip(client.calls.length - 2), ['stop', 'look at Living room PC']);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('fingers: a touchpad or a touchscreen, and the keys a phone lacks', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    final client = await open(tester, phone, few);
    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    client.events.add(
      const AppEvent.watching(
        permissions: owners,
        shell: false,
        clipboard: false,
        pictures: false,
        files: false,
        metrics: true,
      ),
    );
    await tester.pumpAndSettle();
    var screen = tester.getRect(find.byType(TouchView));
    final middle = screen.center;
    const click = ['left down', 'left up'];
    client.calls.clear();

    Rect shown() => tester.getRect(find.byType(Texture));
    Future<void> pinch() async {
      final one = await tester.startGesture(middle - const Offset(40, 0));
      final two = await tester.startGesture(middle + const Offset(40, 0));
      await one.moveBy(const Offset(-40, 0));
      await two.moveBy(const Offset(40, 0));
      await one.up();
      await two.up();
      await tester.pumpAndSettle();
    }

    // Who only watches can look closer, and that's all.
    expect(find.text('TRACKPAD'), findsNothing);
    expect(find.text('FIT'), findsNothing);
    await tester.tapAt(middle);
    await pinch();
    expect(shown().width, closeTo(phone.width * 2, 0.01));
    expect(client.pointer, isNull);
    expect(client.calls, isEmpty);
    await tester.tap(find.text('FIT'));
    await tester.pumpAndSettle();
    expect(shown().width, phone.width);
    expect(find.text('FIT'), findsNothing);

    // A touchpad, on a phone: anywhere on the screen, black included.
    client.events.add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    screen = tester.getRect(find.byType(TouchView));
    await tester.dragFrom(screen.topLeft + const Offset(20, 20), const Offset(39, 0));
    await tester.pumpAndSettle();
    final (x, y) = client.pointer!;
    expect(x, greaterThanOrEqualTo(0.6));
    expect(y, 0.5);
    expect(client.calls, isEmpty);
    await tester.tapAt(screen.bottomCenter - const Offset(0, 20));
    expect(client.calls, click);
    expect(client.pointer, (x, y));
    // Held, then dragged.
    client.calls.clear();
    final held = await tester.startGesture(middle);
    await tester.pump(const Duration(milliseconds: 500));
    expect(client.calls, ['left down']);
    await held.moveBy(const Offset(0, 20));
    await held.up();
    expect(client.calls, click);
    expect(client.pointer!.$2, greaterThan(y));

    // Zoomed in, the picture follows the pointer.
    await pinch();
    final before = shown().left;
    await tester.dragFrom(middle, const Offset(150, 0));
    await tester.pumpAndSettle();
    expect(shown().left, lessThan(before));
    await tester.tap(find.text('FIT'));
    await tester.pumpAndSettle();

    // Or where it's touched, zoomed or not, which is remembered.
    await tester.tap(find.text('TOUCH'));
    await tester.pumpAndSettle();
    expect(kept.trackpad, isFalse);
    client.calls.clear();
    await pinch();
    final at = shown().topLeft + Offset(shown().width * 0.4, shown().height * 0.25);
    await tester.tapAt(at);
    expect(client.calls, click);
    expect(client.pointer!.$1, closeTo(0.4, 1e-6));
    expect(client.pointer!.$2, closeTo(0.25, 1e-6));
    await tester.longPressAt(at);
    expect(client.calls.skip(2), ['right down', 'right up']);
    await tester.tap(find.text('TRACKPAD'));
    await tester.tap(find.text('FIT'));
    await tester.pumpAndSettle();

    // The keys come with the keyboard. What's held is for the next one.
    expect(find.text('Ctrl'), findsNothing);
    await tester.tap(find.text('KEYBOARD'));
    await tester.pumpAndSettle();
    client.calls.clear();
    await picture(tester, 'keys-phone');
    // The modifiers all fit.
    expect(tester.getRect(find.text('Win')).right, lessThan(phone.width));
    Future<void> type(String text) async {
      tester.testTextInput.enterText('\u200b\u200b$text');
      await tester.pumpAndSettle();
    }

    await type('hé');
    await tester.tap(find.text('Ctrl'));
    await tester.pumpAndSettle();
    await type('C');
    await type('c');
    expect(client.calls, ['type hé', 'ControlLeft+C', 'type c']);
    client.calls.clear();
    await tester.tap(find.text('Alt'));
    await tester.tap(find.text('Tab'));
    expect(client.calls, ['AltLeft down', 'Tab down', 'Tab up', 'AltLeft up']);
    client.calls.clear();
    await tester.pumpAndSettle();
    await tester.tap(find.text('Win'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Win'));
    expect(client.calls, ['MetaLeft down', 'MetaLeft up']);
    // A touch on the picture leaves the keyboard up; Android's own way of
    // putting it away takes the keys too.
    await tester.tapAt(middle);
    await tester.pumpAndSettle();
    expect(find.text('Ctrl'), findsOneWidget);
    tester.view.viewInsets = const FakeViewPadding(bottom: 600);
    await tester.pumpAndSettle();
    expect(find.text('Ctrl'), findsOneWidget);
    tester.view.viewInsets = FakeViewPadding.zero;
    await tester.pumpAndSettle();
    expect(find.text('Ctrl'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('the sound: on, until it\'s turned off', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    final client = await open(tester, phone, few);
    Future<void> connect() async {
      await tester.tap(find.text('CONNECT'));
      await tester.pumpAndSettle();
    }

    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    await connect();
    expect(client.sound, true);

    // In the background a phone is silent, and a computer isn't.
    void go(List<AppLifecycleState> states) => states.forEach(tester.binding.handleAppLifecycleStateChanged);
    go([AppLifecycleState.inactive, AppLifecycleState.hidden]);
    expect(client.sound, debugDefaultTargetPlatformOverride == TargetPlatform.linux);
    go([AppLifecycleState.inactive, AppLifecycleState.resumed]);
    expect(client.sound, true);

    client.events.add(const AppEvent.soundFailed(reason: 'no speakers'));
    await tester.pumpAndSettle();
    expect(find.textContaining('no speakers'), findsOneWidget);

    await tester.tap(find.bySemanticsLabel('More').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Turn the sound off'));
    await tester.pumpAndSettle();
    expect(client.sound, false);
    await tester.tap(find.bySemanticsLabel('Disconnect').first);
    await tester.pumpAndSettle();
    client.sound = null;
    await connect();
    expect(client.sound, false);
    tester.view.physicalSize = desktop * 2;
    await tester.pumpAndSettle();
    expect(find.bySemanticsLabel('Sound off'), findsWidgets);
    go([AppLifecycleState.inactive, AppLifecycleState.hidden, AppLifecycleState.inactive, AppLifecycleState.resumed]);
    expect(client.sound, false);
  }, variant: both);

  testWidgets('a machine that sends no sound says so, until it does', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    final client = await open(tester, desktop, few);
    await press(tester, 'Living room PC');
    await press(tester, 'CONNECT');
    client.events.add(
      const AppEvent.watching(
        permissions: owners,
        shell: false,
        clipboard: true,
        pictures: true,
        files: false,
        metrics: true,
      ),
    );
    await tester.pumpAndSettle();
    expect(client.calls.last, 'outputs');
    AppEvent answer({required bool sound}) =>
        AppEvent.outputs(outputs: const [], selected: '', sound: sound, error: '');
    final none = find.bySemanticsLabel('No sound: this machine doesn\'t send it');
    expect(none, findsNothing);
    client.events.add(answer(sound: false));
    await tester.pumpAndSettle();
    expect(none, findsWidgets);
    expect(find.bySemanticsLabel('Sound on'), findsNothing);

    // Its stream starts over when that changes: it's asked again.
    client.calls.clear();
    client.events.add(const AppEvent.displays(displays: [], current: ''));
    await tester.pumpAndSettle();
    expect(client.calls, ['outputs']);
    client.events.add(answer(sound: true));
    await tester.pumpAndSettle();
    expect(none, findsNothing);
    expect(find.bySemanticsLabel('Sound on'), findsWidgets);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('a machine with a screen and no sound says so', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
    final client = await open(tester, phone, [machine('Linux desktop', hasSound: false)]);
    await press(tester, 'Linux desktop');
    await press(tester, 'CONNECT');
    client.events.add(
      const AppEvent.watching(
        permissions: owners,
        shell: false,
        clipboard: false,
        pictures: false,
        files: false,
        metrics: true,
      ),
    );
    await tester.pumpAndSettle();
    expect(client.calls, isNot(contains('outputs')));
    await tester.tap(find.bySemanticsLabel('More').first);
    await tester.pumpAndSettle();
    expect(find.text('No sound: this machine doesn\'t send it'), findsOneWidget);
    expect(find.text('Turn the sound off'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a machine that\'s gone while in use is said, but not to who removed it', (tester) async {
    final gone = find.textContaining('You can\'t use Living room PC any more');
    final client = await open(tester, phone, few);
    final others = [
      for (final machine in few)
        if (machine.name != 'Living room PC') machine,
    ];
    client.events.add(AppEvent.machines(machines: others));
    await tester.pumpAndSettle();
    expect(gone, findsNothing); // it wasn't in use

    Future<void> use() async {
      client.events.add(AppEvent.machines(machines: few));
      await tester.pumpAndSettle();
      await press(tester, 'Living room PC');
    }

    await use();
    client.events.add(AppEvent.machines(machines: others));
    await tester.pumpAndSettle();
    await picture(tester, 'machine-gone');
    expect(gone, findsOneWidget);
    await press(tester, 'OK');
    expect(gone, findsNothing);

    await use();
    await press(tester, 'CONNECT');
    client.events.add(const AppEvent.machines(machines: []));
    await tester.pumpAndSettle();
    await tester.tap(find.bySemanticsLabel('Disconnect').first);
    await tester.pumpAndSettle();
    expect(gone, findsOneWidget);
    expect(find.text('No machines yet'), findsOneWidget);

    await use();
    final id = few.firstWhere((machine) => machine.name == 'Living room PC').id;
    removing.add(id);
    addTearDown(() => removing.remove(id));
    client.events.add(AppEvent.machines(machines: others));
    await tester.pumpAndSettle();
    expect(gone, findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('the clipboard, both ways', (tester) async {
    String? mine = 'from here';
    tester.binding.defaultBinaryMessenger
      ..setMockMethodCallHandler(const MethodChannel('hawk/video'), (call) async => call.method == 'texture' ? 1 : null)
      ..setMockMethodCallHandler(SystemChannels.platform, (call) async {
        if (call.method == 'Clipboard.setData') mine = (call.arguments as Map)['text'] as String;
        return call.method == 'Clipboard.getData' && mine != null ? {'text': mine} : null;
      });
    final client = await open(tester, desktop, few);
    await tester.tap(find.text('Living room PC').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    client.events
      ..add(
        const AppEvent.watching(
          permissions: owners,
          shell: true,
          clipboard: true,
          pictures: false,
          files: true,
          metrics: true,
        ),
      )
      ..add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    client.calls.clear();

    Future<void> choose(String what) async {
      await tester.tap(find.bySemanticsLabel('More').first);
      await tester.pumpAndSettle();
      await picture(tester, 'more');
      await tester.tap(find.text(what));
      await tester.pumpAndSettle(const Duration(milliseconds: 250));
    }

    const v = ['KeyV down', 'KeyV up'];
    await choose('Paste my clipboard');
    expect(client.calls, ['paste from here', 'ControlLeft down', ...v, 'ControlLeft up']);
    client.calls.clear();

    // Ctrl+V: the text goes first, and Ctrl isn't pressed twice.
    Focus.of(tester.element(find.byType(Texture))).requestFocus();
    await tester.pump();
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
    await tester.pump(const Duration(milliseconds: 100));
    expect(client.calls, ['ControlLeft down', 'paste from here']);
    await tester.pump(const Duration(milliseconds: 150));
    expect(client.calls.skip(2), v);
    client.calls.clear();

    // With nothing here, it's the machine's own that's pasted.
    mine = null;
    await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
    await tester.pump(const Duration(milliseconds: 250));
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    expect(client.calls, [...v, 'ControlLeft up']);
    client.calls.clear();

    // More than a machine takes: not sent, and nothing else pasted instead.
    mine = 'é' * (128 * 1024 + 1);
    await choose('Paste my clipboard');
    expect(client.calls, isEmpty);
    expect(find.textContaining('256 KB at most'), findsOneWidget);

    await choose('Copy the machine\'s clipboard to mine');
    expect(client.calls, ['read the clipboard']);
    client.events.add(const AppEvent.clipboard(text: 'from the machine', pushed: false));
    await tester.pumpAndSettle();
    expect(mine, 'from the machine');
    expect(find.textContaining('is on yours now'), findsOneWidget);

    // Its owner lets every copy go out.
    client.events.add(const AppEvent.clipboard(text: 'a copy', pushed: true));
    await tester.pumpAndSettle();
    expect(mine, 'a copy');

    await choose('Copy the machine\'s clipboard to mine');
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.textContaining('didn\'t send'), findsOneWidget);

    // Watching only, on a machine that keeps its clipboard to itself.
    client.events
      ..add(
        const AppEvent.watching(
          permissions: ['screen.watch', 'screen.sound', 'clipboard.read'],
          shell: false,
          clipboard: false,
          pictures: false,
          files: false,
          metrics: true,
        ),
      )
      ..add(const AppEvent.elevated(elevated: false));
    await tester.pumpAndSettle();
    await tester.tap(find.bySemanticsLabel('More').first);
    await tester.pumpAndSettle();
    expect(find.text('Sound output'), findsOneWidget);
    expect(find.text('Copy the machine\'s clipboard to mine'), findsNothing);
    await tester.pumpAndSettle(const Duration(seconds: 5));
  }, variant: both);

  testWidgets('choosing the display', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    final client = await open(tester, phone, few);
    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();

    const main = PcDisplay(id: 'DISPLAY1', x: 0, y: 0, width: 2560, height: 1440, primary: true);
    const side = PcDisplay(id: 'DISPLAY2', x: -1080, y: -300, width: 1080, height: 1920, primary: false);
    Future<void> show(List<PcDisplay> displays, {bool canControl = true, String current = 'DISPLAY1'}) async {
      client.events
        ..add(
          AppEvent.watching(
            permissions: canControl ? owners : const ['screen.watch'],
            shell: false,
            clipboard: true,
            pictures: true,
            files: false,
            metrics: true,
          ),
        )
        ..add(AppEvent.displays(displays: displays, current: current));
      await tester.pumpAndSettle();
      await tester.tap(find.bySemanticsLabel('More').first);
      await tester.pumpAndSettle();
    }

    Future<void> close() async {
      await tester.tapAt(const Offset(10, 500));
      await tester.pumpAndSettle();
    }

    // Not with one, nor for who only watches.
    await show([main]);
    expect(find.text('Choose the display'), findsNothing);
    await close();
    await show([main, side], canControl: false);
    expect(find.text('Choose the display'), findsNothing);
    await close();

    await show([main, side]);
    await tester.tap(find.text('Choose the display'));
    await tester.pumpAndSettle();
    await picture(tester, 'displays-phone');
    // Where they sit: the second is left of the first, and taller.
    final (first, second) = (tester.getRect(find.text('1')), tester.getRect(find.text('2')));
    expect(second.right, lessThan(first.left));
    await tester.tap(find.text('2'));
    await tester.pumpAndSettle();
    expect(client.calls.last, 'show DISPLAY2');

    // The one it shows already isn't asked for.
    await show([main, side], current: 'DISPLAY2');
    await tester.tap(find.text('Choose the display'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('2'));
    await tester.pumpAndSettle();
    expect(client.calls.where((call) => call.startsWith('show')), ['show DISPLAY2']);

    await show([main, side]);
    await tester.tap(find.text('Choose the display'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('ALL DISPLAYS'));
    await tester.pumpAndSettle();
    expect(client.calls.last, 'show all');
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('the overview tells how every machine is, and leads to each', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMessageHandler('hawk/video', (_) async => null);
    final client = await open(tester, desktop, [
      ...few,
      machine('Reception', permissions: named('Can watch'), singleView: true),
      machine('Server', permissions: named('Terminal only'), hasScreen: false),
      machine('New PC', added: false),
    ]);
    expect(find.textContaining('up 2d 1h'), findsNWidgets(6));
    expect(find.textContaining('seen '), findsOneWidget);
    expect(find.textContaining('Can watch · one visit · friend@example.com'), findsOneWidget);
    expect(find.textContaining('watched by friend@example.com'), findsOneWidget);
    expect(find.text('NOT ADDED'), findsOneWidget);
    // One with no screen has its terminal.
    expect(find.text('TERMINAL'), findsNWidgets(2));
    // The offline one's is off.
    await press(tester, 'CONNECT');
    expect(client.calls.where((call) => call.startsWith('watch')), hasLength(1));
    await tester.tap(find.byTooltip('Disconnect'));
    await tester.pumpAndSettle();
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('a row of the overview opens its machine', (tester) async {
    await open(tester, desktop, few);
    await tester.tap(find.textContaining('Can control · friend@example.com'));
    await tester.pumpAndSettle();
    expect(find.text('Up for'), findsOneWidget);
    expect(find.text('2d 1h'), findsOneWidget);
    expect(find.text('Its key'), findsNothing); // It's not theirs.
  });

  testWidgets('pictures on the clipboard, both ways', (tester) async {
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async => null);
    final png = Uint8List.fromList([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2]);
    Uint8List? held = png;
    final written = <Object?>[];
    messenger.setMockMethodCallHandler(const MethodChannel('hawk/clipboard'), (call) async {
      if (call.method == 'read') return held;
      written.add(call.arguments);
      return null;
    });
    final client = await open(tester, phone, few);
    await press(tester, 'Living room PC');
    await press(tester, 'CONNECT');
    client.events
      ..add(
        const AppEvent.watching(
          permissions: owners,
          shell: false,
          clipboard: true,
          pictures: true,
          files: false,
          metrics: true,
        ),
      )
      ..add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    Future<void> choose(String what) async {
      await tester.tap(find.bySemanticsLabel('More').first);
      await tester.pumpAndSettle();
      await press(tester, what);
    }

    await choose('Paste my clipboard');
    expect(client.calls.last, 'paste a picture of 10 bytes');
    expect(find.text('Sending the picture to the machine…'), findsOneWidget);
    client.events.add(const AppEvent.picturePasted());
    await tester.pumpAndSettle();
    await tester.pump(const Duration(seconds: 1));
    // Ctrl+V only once it's there.
    expect(client.calls.sublist(client.calls.length - 4), [
      'ControlLeft down',
      'KeyV down',
      'KeyV up',
      'ControlLeft up',
    ]);
    await tester.pumpAndSettle();
    expect(find.text('The picture is on the machine\'s clipboard.'), findsOneWidget);

    client.calls.clear();
    await choose('Paste my clipboard');
    client.events.add(const AppEvent.picturePasted(failure: 'the machine didn\'t take it in time'));
    await tester.pumpAndSettle();
    expect(find.textContaining('didn\'t take it in time'), findsOneWidget);
    client.pictureProblem = 'the picture is 9.0 MB, and a machine takes 8 MB at most';
    await choose('Paste my clipboard');
    expect(find.textContaining('9.0 MB'), findsOneWidget);
    held = null;
    await choose('Paste my clipboard');
    expect(find.text('Your clipboard has no text or picture.'), findsOneWidget);
    expect(client.calls, ['paste a picture of 10 bytes']);

    await choose('Copy the machine\'s clipboard to mine');
    client.events.add(const AppEvent.pictureComing());
    await tester.pumpAndSettle();
    expect(find.text('Getting a picture from the machine…'), findsOneWidget);
    client.events.add(AppEvent.picture(png: png, pushed: false));
    await tester.pumpAndSettle();
    expect(written, [png]);
    expect(find.text('The machine\'s picture is on your clipboard now.'), findsOneWidget);
    client.events.add(const AppEvent.pictureTooLarge(pushed: true));
    await tester.pumpAndSettle();
    expect(find.textContaining('too large to send'), findsOneWidget);
    await tester.pumpAndSettle(const Duration(seconds: 6));
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('what else takes a fresh code can be confirmed without control', (tester) async {
    Future<void> watch(FakeClient client, List<String> permissions) async {
      await press(tester, 'Studio');
      await press(tester, 'CONNECT');
      client.events.add(
        AppEvent.watching(
          permissions: permissions,
          shell: false,
          clipboard: false,
          pictures: false,
          files: false,
          metrics: false,
        ),
      );
      await tester.pumpAndSettle();
    }

    final permissions = [...named('Can watch'), 'power.lock'];
    final client = await open(tester, desktop, [machine('Studio', permissions: permissions)]);
    await watch(client, permissions);
    expect(find.text('TAKE CONTROL'), findsNothing);
    expect(find.text('CONFIRM IT\'S YOU'), findsOneWidget);
    client.events.add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    expect(find.text('CONFIRM IT\'S YOU'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('choosing what the sound is taken from', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    final client = await open(tester, phone, few);
    await press(tester, 'Living room PC');
    await press(tester, 'CONNECT');
    AppEvent answer(String selected, {bool sound = true}) => AppEvent.outputs(
      outputs: const [
        SoundOutput(id: 'a', name: 'Speakers (Example Audio)', isDefault: true),
        SoundOutput(id: 'b', name: 'Headset (Example USB)', isDefault: false),
      ],
      selected: selected,
      sound: sound,
      error: '',
    );
    Future<void> ask() async {
      await tester.tap(find.bySemanticsLabel('More').first);
      await tester.pumpAndSettle();
      await press(tester, 'Sound output');
    }

    client.events.add(
      const AppEvent.watching(
        permissions: owners,
        shell: false,
        clipboard: true,
        pictures: true,
        files: false,
        metrics: true,
      ),
    );
    await tester.pumpAndSettle();
    await ask();
    expect(client.calls.last, 'outputs');
    expect(find.text('Asking the machine…'), findsOneWidget);
    client.events.add(answer(''));
    await tester.pumpAndSettle();
    // They're told to anyone, but picking one takes a fresh code.
    expect(find.text('Confirm it\'s you first to choose another.'), findsOneWidget);
    await press(tester, 'HEADSET (EXAMPLE USB)');
    expect(client.calls.last, 'outputs');
    await press(tester, 'CANCEL');

    client.events.add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    await ask();
    await picture(tester, 'outputs-phone');
    expect(find.text('DEFAULT (SPEAKERS (EXAMPLE AUDIO))'), findsOneWidget);
    await press(tester, 'HEADSET (EXAMPLE USB)');
    expect(client.calls.last, 'output b');
    client.events.add(answer('b'));
    await ask();
    await press(tester, 'DEFAULT (SPEAKERS (EXAMPLE AUDIO))');
    expect(client.calls.last, 'output ');

    client.events.add(answer('', sound: false));
    await ask();
    expect(find.text('This machine doesn\'t send its sound.'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('full screen, until the view is left', (tester) async {
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
    const window = MethodChannel('hawk/window');
    final asked = <Object?>[];
    messenger.setMockMethodCallHandler(window, (call) async {
      asked.add(call.arguments);
      return null;
    });
    await open(tester, desktop, few);
    await press(tester, 'Living room PC');
    await press(tester, 'CONNECT');
    await tester.tap(find.byTooltip('Full screen'));
    await tester.pumpAndSettle();
    expect(asked, [true]);
    await tester.tap(find.byTooltip('Exit full screen'));
    await tester.pumpAndSettle();
    expect(asked, [true, false]);

    // The desktop undoes it.
    await tester.tap(find.byTooltip('Full screen'));
    await tester.pumpAndSettle();
    await messenger.handlePlatformMessage(
      window.name,
      window.codec.encodeMethodCall(const MethodCall('fullScreen', false)),
      null,
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Full screen'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Disconnect'));
    await tester.pumpAndSettle();
    expect(asked, [true, false, true, true, false]);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('full screen on a phone hides the system\'s bars', (tester) async {
    final modes = <Object?>[];
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'SystemChrome.setEnabledSystemUIMode') modes.add(call.arguments);
      return null;
    });
    await open(tester, phone, few);
    await press(tester, 'Living room PC');
    await press(tester, 'CONNECT');
    await tester.tap(find.bySemanticsLabel('More').first);
    await tester.pumpAndSettle();
    await press(tester, 'Full screen');
    await tester.tap(find.byTooltip('Disconnect'));
    await tester.pumpAndSettle();
    expect(modes, ['SystemUiMode.immersiveSticky', 'SystemUiMode.edgeToEdge']);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('the quality and the power', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    final client = await open(tester, phone, few);
    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    client.events
      ..add(
        const AppEvent.watching(
          permissions: owners,
          shell: false,
          clipboard: true,
          pictures: true,
          files: false,
          metrics: true,
        ),
      )
      ..add(const AppEvent.quality(preset: 'auto', bitrate: 4000000, fps: 60));
    await tester.pumpAndSettle();
    Future<void> choose(List<String> what) async {
      await tester.tap(find.bySemanticsLabel('More').first);
      await tester.pumpAndSettle();
      for (final text in what) {
        await tester.tap(find.text(text).last);
        await tester.pumpAndSettle();
      }
    }

    // Quality changes no more than what's seen; power asks for a code first.
    await choose(['Quality']);
    await picture(tester, 'quality-phone');
    await tester.tap(find.text('BALANCED'));
    await tester.pumpAndSettle();
    expect(client.calls.last, 'quality balanced');
    await choose([]);
    expect(find.text('Power'), findsNothing);
    await tester.tapAt(const Offset(10, 500));
    await tester.pumpAndSettle();

    client.events.add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    await choose(['Power']);
    await picture(tester, 'power-phone');
    expect(find.text('SLEEP'), findsOneWidget);
    expect(find.text('HIBERNATE'), findsNothing);
    // On its side, the last of them is a scroll away.
    tester.view.physicalSize = Size(phone.height, phone.width) * tester.view.devicePixelRatio;
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('SHUT DOWN'));
    await tester.pumpAndSettle();
    expect(tester.getRect(find.text('SHUT DOWN')).bottom, lessThan(phone.width));
    tester.view.physicalSize = phone * tester.view.devicePixelRatio;
    await tester.pumpAndSettle();
    // Nothing is lost by locking it.
    await tester.tap(find.text('LOCK'));
    await tester.pumpAndSettle();
    expect(client.calls.last, 'power lock');
    expect(find.textContaining('Locked Living room PC'), findsOneWidget);

    await choose(['Power', 'RESTART']);
    expect(client.calls.last, 'power lock');
    expect(find.text('Restart Living room PC?'), findsOneWidget);
    await picture(tester, 'restart-phone');
    await tester.tap(find.text('CANCEL'));
    await tester.pumpAndSettle();
    expect(client.calls.last, 'power lock');
    await choose(['Power', 'RESTART', 'RESTART']);
    expect(client.calls.last, 'power restart');

    await choose(['Power', 'SEND CTRL+ALT+DEL']);
    expect(client.calls.last, 'Ctrl+Alt+Del');
    client.events.add(const AppEvent.sas(failure: 'A policy of Windows forbids it.'));
    await tester.pumpAndSettle();
    expect(find.text('Ctrl+Alt+Del wasn\'t pressed. A policy of Windows forbids it.'), findsOneWidget);
    // Or from a keyboard, where the machine gets no End.
    client.calls.clear();
    Focus.of(tester.element(find.byType(Texture))).requestFocus();
    await tester.pump();
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.end);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    expect(client.calls.where((call) => call == 'Ctrl+Alt+Del'), hasLength(1));
    expect(client.calls.where((call) => call.contains('End')), isEmpty);
    client.events.add(const AppEvent.sas());
    await tester.pumpAndSettle();
    // Without an answer, it says so.
    await choose(['Power', 'SEND CTRL+ALT+DEL']);
    await tester.pump(const Duration(seconds: 6));
    await tester.pumpAndSettle();
    expect(find.text('The machine didn\'t answer Ctrl+Alt+Del.'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  Share share(String name, {int? until, List<String>? permissions}) => Share(
    id: 'share of $name',
    person: 'key of $name',
    address: '$name@example.com',
    permissions: permissions ?? named('Can watch'),
    until: until,
    once: false,
    used: false,
  );

  /// Records compare maps by identity.
  void expectSent(FakeClient client, (String, Object?) wanted) {
    expect(client.sent.last.$1, wanted.$1);
    expect(client.sent.last.$2, wanted.$2);
  }

  Json user({bool verified = true, bool setup = false, bool admin = false}) => {
    'id': 1,
    'email': 'you@example.com',
    'relay': [if (admin) '*'],
    'mfa': !setup,
    'emailVerified': verified,
    'mfaSetupRequired': setup,
    'passkeyRpId': 'relay.example.com',
  };
  const seconds = 1766600000;
  Json factor(int id, String label, {String kind = 'totp'}) => {
    'id': id,
    'kind': kind,
    'label': label,
    'createdAt': seconds,
    'lastUsedAt': id == 1 ? seconds + 5000 : null,
  };
  const windows = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0';
  Json session(int id, String? agent, {bool current = false}) => {
    'id': id,
    'userAgent': agent,
    'ip': '203.0.113.$id',
    'createdAt': seconds,
    'expiresAt': seconds + 2592000,
    'current': current,
  };
  const mfa = '/api/account/mfa', alerts = '/api/account/sign-in-alerts', networks = '/api/account/networks';

  void settle(FakeClient client) => client.answers.addAll({
    'GET /api/session': user(),
    'GET $mfa': {
      'factors': [factor(1, 'My phone'), factor(2, 'Security key', kind: 'passkey')],
      'recoveryCodesLeft': 3,
      'required': false,
    },
    'GET /api/sessions': [session(1, 'Hawk/0.1.0 (Linux)', current: true), session(2, windows), session(3, null)],
    'GET /api/account/devices': [
      {...session(4, windows), 'lastUsedAt': seconds},
    ],
    'GET $alerts': {'enabled': true, 'alerts': <Json>[]},
    'GET $networks': {
      'allow': ['203.0.113.0/24'],
      'deny': <String>[],
      'address': '198.51.100.7',
    },
    'GET /api/audit': {
      'events': [
        {'id': 1, 'at': seconds, 'kind': 'password_changed', 'userEmail': 'you@example.com', 'ip': '203.0.113.1'},
      ],
      'next': null,
    },
  });

  for (final (size, name, platform) in [
    (desktop, 'desktop', TargetPlatform.linux),
    (phone, 'phone', TargetPlatform.android),
  ]) {
    testWidgets('the settings: sessions, second factors, networks and the password', (tester) async {
      final client = await open(tester, size, few);
      settle(client);
      await press(tester, 'SETTINGS');
      expect(find.text('CAFE BABE of mine'), findsOneWidget);
      expect(find.text('ADMIN'), findsNothing);
      expect(find.text('Hawk app on Linux'), findsOneWidget);
      expect(find.text('Firefox on Windows'), findsNWidgets(2));
      expect(find.text('Password changed'), findsOneWidget);
      expect(find.textContaining('Make new ones before'), findsOneWidget);
      await picture(tester, 'account-$name');

      await press(tester, 'REMOVE');
      expect(client.sent, isEmpty);
      await press(tester, 'REMOVE IT');
      expectSent(client, ('DELETE $mfa/1', null));
      client.answers['POST $mfa/recovery-codes'] = {
        'recoveryCodes': ['AAAA-1111', 'BBBB-2222'],
      };
      await press(tester, 'NEW RECOVERY CODES');
      await press(tester, 'REPLACE EVERY CODE');
      expect(find.text('AAAA-1111\nBBBB-2222'), findsOneWidget);
      final files = localFiles = FakeLocalFiles();
      addTearDown(() => localFiles = SystemFiles());
      await press(tester, 'SAVE TO A FILE');
      expect(files.saved, ['hawk-recovery-codes-relay.example.com.txt']);
      expect(client.written.values.single, contains('AAAA-1111\nBBBB-2222\n'));
      await press(tester, 'I\'VE SAVED THEM');
      expect(find.textContaining('AAAA-1111'), findsNothing);

      await press(tester, 'REVOKE');
      expectSent(client, ('DELETE /api/sessions/2', null));
      await press(tester, 'SIGN OUT EVERYWHERE ELSE');
      await press(tester, 'SIGN OUT 2 SESSIONS');
      expectSent(client, ('POST /api/sessions/revoke-others', null));
      await press(tester, 'FORGET');
      expectSent(client, ('DELETE /api/account/devices/4', null));
      await press(tester, 'Tell me about sign-ins from somewhere new');
      expectSent(client, ('PUT $alerts', {'enabled': false}));
      await picture(tester, 'account-sessions-$name');

      await press(tester, 'ADD TO ALLOWED');
      client.answers['PUT $networks'] = {
        'allow': ['203.0.113.0/24', '198.51.100.7'],
        'deny': <String>[],
        'address': '198.51.100.7',
      };
      await press(tester, 'SAVE NETWORKS');
      expectSent(client, (
        'PUT $networks',
        {
          'allow': ['203.0.113.0/24', '198.51.100.7'],
          'deny': <String>[],
        },
      ));
      expect(find.text('Saved.'), findsOneWidget);

      Future<void> change(String current, String next, String again) async {
        final fields = find.descendant(of: find.byType(AutofillGroup).last, matching: find.byType(TextField));
        for (final (index, text) in [current, next, again].indexed) {
          await tester.ensureVisible(fields.at(index));
          await tester.enterText(fields.at(index), text);
        }
        await press(tester, 'CHANGE PASSWORD');
      }

      await change('the password', 'too short', 'too short');
      expect(find.textContaining('at least 10 characters.'), findsOneWidget);
      await change('the password', 'long enough now', 'long enough not');
      expect(find.textContaining('don\'t match'), findsOneWidget);
      await change('a wrong one', 'long enough now', 'long enough now');
      expect(find.text('the current password is wrong'), findsOneWidget);
      expect(client.calls, isEmpty);
      await change('the password', 'long enough now', 'long enough now');
      expect(client.calls, ['password of you@example.com is now long enough now']);
      expect(find.textContaining('Password changed. Your'), findsOneWidget);
      await picture(tester, 'account-password-$name');
      await tester.pump(const Duration(seconds: 5));
    }, variant: TargetPlatformVariant.only(platform));
  }

  for (final (size, name, platform) in [
    (desktop, 'desktop', TargetPlatform.linux),
    (phone, 'phone', TargetPlatform.android),
  ]) {
    testWidgets('the admin: invites, the policy and the users', (tester) async {
      const users = '/api/admin/users', invites = '/api/admin/invites', settings = '/api/admin/settings';
      Json setting(String id, String part, String label, String value, Json kind, {String? start}) => {
        'id': id,
        'part': part,
        'label': label,
        'hint': '',
        'kind': kind,
        'value': value,
        'shown': value,
        'start': start ?? value,
        'changed': start != null,
        'may': true,
      };
      Json person(int id, String name, [Json more = const {}]) => {
        'id': id,
        'email': '$name@example.com',
        'operator': false,
        'above': false,
        'disabled': false,
        'createdAt': seconds,
        'mfa': false,
        'emailVerified': true,
        'networks': false,
        ...more,
      };
      sized(tester, size);
      final client = FakeClient();
      settle(client);
      client.answers.addAll({
        'GET /api/session': user(admin: true),
        'GET $users': [
          person(1, 'you', {'operator': true, 'mfa': true}),
          person(2, 'friend', {'mfa': true, 'networks': true, 'limits': true}),
          person(3, 'new', {'emailVerified': false}),
          person(4, 'former', {'disabled': true}),
        ],
        'GET $invites': [
          {'id': 5, 'createdAt': seconds, 'expiresAt': seconds + 604800},
        ],
        'GET /api/admin/asking': {
          'open': true,
          'asking': [
            {'id': 7, 'email': 'kim@example.com', 'note': 'Kim, from work', 'askedAt': seconds, 'confirmed': true},
            {'id': 8, 'email': 'lee@example.com', 'note': null, 'askedAt': seconds, 'confirmed': false},
          ],
        },
        'GET $settings': {
          'parts': [
            {'name': 'Security', 'about': 'Who may use this relay, and how they prove it\'s them.'},
            {'name': 'What operators see', 'about': 'What this relay shows those who run it.'},
            {'name': 'Keeping', 'about': 'What\'s kept, and how long.'},
          ],
          'settings': [
            setting('security.two-factor', 'Security', 'Two-factor for every account', 'off', {'type': 'switch'}),
            setting('security.trusted-browsers', 'Security', 'Trust a browser for', '30', {
              'type': 'choice',
              'options': [
                ['0', 'Never'],
                ['30', '30 days'],
              ],
            }),
            setting('security.dashboard-networks', 'Security', 'Only these may open the dashboard', '', {
              'type': 'networks',
            }),
            setting('operators.machines', 'What operators see', 'Names of machines, and which are online', 'off', {
              'type': 'switch',
            }),
            setting('keeping.activity', 'Keeping', 'Activity', '365', {
              'type': 'number',
              'least': 0,
              'most': 36500,
              'unit': 'days',
              'zero': 'For ever',
            }, start: '90 days'),
          ],
          'address': '203.0.113.9',
        },
        'GET /api/admin/audit': {
          'events': [
            {'id': 1, 'at': seconds, 'kind': 'sign_in_failed', 'userEmail': null, 'ip': '203.0.113.9'},
          ],
          'next': null,
          'sees': {'actions': false, 'machines': false},
        },
        'POST $invites': {'id': 6, 'createdAt': seconds, 'expiresAt': seconds + 604800, 'token': 'a-token'},
      });
      await tester.pumpWidget(
        HawkApp(
          home: MachinesPage(client: client, account: 'you@example.com'),
        ),
      );
      client.show(few);
      await tester.pumpAndSettle();
      if (size == phone) {
        // Nothing overflows on the smallest ones.
        tester.view.physicalSize = const Size(320, 640) * 2;
        await tester.pumpAndSettle();
        tester.view.physicalSize = size * 2;
        await tester.pumpAndSettle();
      }
      await press(tester, 'ADMIN');
      expect(find.text('2/4'), findsOneWidget);
      expect(find.text('Sign-in failed'), findsOneWidget);
      await press(tester, 'NEW INVITE LINK');
      expect(find.text('https://relay.example.com/invite/a-token'), findsOneWidget);
      await picture(tester, 'admin-$name');
      await press(tester, 'DONE');
      expect(find.textContaining('a-token'), findsNothing);
      await press(tester, 'REVOKE');
      await press(tester, 'CONFIRM');
      expectSent(client, ('DELETE $invites/5', null));
      expect(find.textContaining('Kim, from work'), findsOneWidget);
      await press(tester, 'APPROVE');
      expectSent(client, ('POST /api/admin/asking/7', null));
      await press(tester, 'REFUSE');
      await press(tester, 'REFUSE THEM');
      expectSent(client, ('DELETE /api/admin/asking/7', null));

      Json limit(String id, String label, String value, String start, {bool own = false}) => {
        ...setting(id, 'Limits', label, value, {
          'type': 'number',
          'least': 0,
          'most': 100,
          'unit': 'machines',
          'zero': 'No limit',
        }),
        'start': start,
        'changed': own,
      };
      client.answers['GET $users/2/limits'] = [
        limit('limits.machines', 'Machines', '10', '10 machines'),
        limit('limits.views', 'Machines open at once', '5', '3 machines', own: true),
      ];
      expect(find.text('LIMITS'), findsNWidgets(3));
      await press(tester, 'OWN LIMITS');
      expect(find.text('What friend@example.com can take up'), findsOneWidget);
      expect(find.textContaining('Everyone\'s: 3 machines'), findsOneWidget);
      await picture(tester, 'admin-limits-$name');
      final field = find.descendant(of: find.byType(HawkDialog), matching: find.byType(TextField)).first;
      await tester.enterText(field, '20');
      await tester.pumpAndSettle();
      await press(tester, 'SAVE');
      expectSent(client, ('PUT $users/2/limits', {'limits.machines': '20'}));
      await press(tester, 'SAME AS EVERYONE');
      await press(tester, 'SET IT BACK');
      expectSent(client, ('PUT $users/2/limits', {'limits.views': null}));
      await tester.tap(find.descendant(of: find.byType(HawkDialog), matching: find.text('DONE')));
      await tester.pumpAndSettle();

      await press(tester, 'Two-factor for every account');
      expectSent(client, ('PUT $settings', {'security.two-factor': 'on'}));

      // What's shown of machines follows the settings.
      expect(find.textContaining('What\'s done on machines isn\'t here'), findsOneWidget);
      expect(find.text('front-desk'), findsNothing);
      client.answers['GET /api/admin/machines'] = [
        {'name': 'front-desk', 'owner': 'friend@example.com', 'online': true, 'version': '1.0.0', 'viewers': 1},
        {'name': 'spare', 'owner': 'new@example.com', 'online': false, 'lastSeenAt': null, 'viewers': 0},
      ];
      client.answers['GET /api/admin/audit'] = {
        'events': [
          {'id': 2, 'at': seconds, 'kind': 'view_started', 'userEmail': 'friend@example.com', 'machineName': 'spare'},
        ],
        'next': null,
        'sees': {'actions': true, 'machines': true},
      };
      await press(tester, 'Names of machines, and which are online');
      expectSent(client, ('PUT $settings', {'operators.machines': 'on'}));
      expect(find.textContaining('What\'s done on machines isn\'t here'), findsNothing);
      expect(find.text('View started'), findsOneWidget);
      expect(find.textContaining('friend@example.com  1.0.0  1 watching'), findsOneWidget);
      expect(find.textContaining('never connected'), findsOneWidget);
      await tester.ensureVisible(find.text('front-desk'));
      await tester.pumpAndSettle();
      await picture(tester, 'admin-machines-$name');
      final select = find.byWidgetPredicate(
        (widget) => widget is Select<String> && widget.label == 'Trust a browser for',
      );
      await tester.ensureVisible(select);
      await tester.pumpAndSettle();
      await tester.tap(select);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Never').last);
      await tester.pumpAndSettle();
      expectSent(client, ('PUT $settings', {'security.trusted-browsers': '0'}));
      await press(tester, 'ADD YOURS, 203.0.113.9');
      await picture(tester, 'admin-settings-$name');
      await press(tester, 'SAVE');
      expectSent(client, ('PUT $settings', {'security.dashboard-networks': '203.0.113.9'}));
      // Less deletes some, so it's asked twice.
      final activity = find.byWidgetPredicate((widget) => widget is Entry && widget.label == 'Activity');
      await tester.enterText(activity, '30');
      await tester.pumpAndSettle();
      await press(tester, 'SAVE');
      expect(client.sent.where((sent) => sent.$2.toString().contains('keeping')), isEmpty);
      await press(tester, 'DELETE WHAT\'S OVER IT');
      expectSent(client, ('PUT $settings', {'keeping.activity': '30'}));
      await press(tester, 'UNDO');
      await press(tester, 'SET IT BACK');
      expectSent(client, ('PUT $settings', {'keeping.activity': null}));

      // Nothing to do to oneself.
      expect(find.text('DISABLE'), findsNWidgets(2));
      await press(tester, 'RESET TWO-FACTOR');
      await picture(tester, 'admin-users-$name');
      await press(tester, 'RESET IT');
      expectSent(client, ('POST $users/2/reset-mfa', null));
      await press(tester, 'CLEAR NETWORKS');
      await press(tester, 'ALLOW EVERYWHERE');
      expectSent(client, ('DELETE $users/2/networks', null));
      await press(tester, 'ENABLE');
      expectSent(client, ('POST $users/4/disabled', {'disabled': false}));
      client.answers['POST $users/2/disabled'] = const RelayError(message: 'not now', stepUp: false);
      await press(tester, 'DISABLE');
      await press(tester, 'CONFIRM');
      expectSent(client, ('POST $users/2/disabled', {'disabled': true}));
      expect(find.text('not now'), findsOneWidget);
      await tester.pump(const Duration(seconds: 5));
    }, variant: TargetPlatformVariant.only(platform));
  }

  for (final (size, name, platform) in [
    (desktop, 'desktop', TargetPlatform.linux),
    (phone, 'phone', TargetPlatform.android),
  ]) {
    testWidgets('who runs the relay, on a $name', (tester) async {
      const groups = '/api/admin/groups';
      Json permission(String id, String part, String label, [String? needs]) => {
        'id': id,
        'part': part,
        'label': label,
        'needs': needs,
      };
      sized(tester, size);
      final client = FakeClient();
      settle(client);
      client.answers.addAll({
        // Looks after people, and no more.
        'GET /api/session': {
          ...user(),
          'relay': ['accounts.see', 'accounts.two-factor', 'groups.see', 'groups.people', 'groups.change'],
        },
        'GET /api/admin/users': <Json>[],
        'GET $groups': {
          'permissions': [
            permission('accounts.see', 'Accounts', 'See them'),
            permission('accounts.two-factor', 'Accounts', 'Reset their two-factor', 'accounts.see'),
            permission('settings.see', 'Settings', 'See them'),
          ],
          'groups': [
            {
              'id': 1,
              'name': 'Administrators',
              'permissions': ['*'],
              'people': [
                {'id': 7, 'email': 'kim@example.com'},
              ],
            },
            {
              'id': 2,
              'name': 'Help desk',
              'permissions': ['accounts.see', 'accounts.two-factor'],
              'people': [
                {'id': 1, 'email': 'you@example.com'},
              ],
            },
          ],
        },
      });
      await tester.pumpWidget(
        HawkApp(
          home: MachinesPage(client: client, account: 'you@example.com'),
        ),
      );
      client.show(few);
      await tester.pumpAndSettle();
      await press(tester, 'ADMIN');
      // Only what they may see, and nothing to do to those who may do more.
      expect(find.text('Invites'), findsNothing);
      expect(find.byType(RelaySettingsSections), findsNothing);
      expect(find.text('Everything, with whatever a later Hawk adds'), findsOneWidget);
      expect(find.text('Accounts: see them, reset their two-factor'), findsOneWidget);
      expect(find.text('CHANGE'), findsOneWidget);
      expect(find.text('TAKE OUT'), findsOneWidget);
      await picture(tester, 'relay-groups-$name');

      await tester.enterText(find.byType(TextField), 'sam@example.com');
      await tester.pumpAndSettle();
      await press(tester, 'PUT IN THE GROUP');
      expectSent(client, ('POST $groups/2/people', {'email': 'sam@example.com'}));

      await press(tester, 'NEW GROUP');
      await tester.enterText(find.byType(TextField).first, 'Night shift');
      await tester.pumpAndSettle();
      await press(tester, 'Reset their two-factor');
      // Not theirs to give.
      expect(find.text('You can only give what you have yourself.'), findsOneWidget);
      await press(tester, 'MAKE THE GROUP');
      expectSent(client, (
        'POST $groups',
        {
          'name': 'Night shift',
          'permissions': ['accounts.two-factor', 'accounts.see'],
        },
      ));
    }, variant: TargetPlatformVariant.only(platform));
  }

  final tagged = [
    machine('Build server', tags: ['Linux', 'Servers'], hasScreen: false),
    machine('Desktop', tags: ['Home']),
    machine('Laptop', tags: ['linux', 'Travel']),
    machine('Media box', tags: ['Home', 'Servers']),
    machine('Office machine', permissions: named('Can control')),
    machine('Old laptop', online: false),
  ];

  testWidgets('machines are found by tags and words', (tester) async {
    await open(tester, desktop, tagged);
    expect(find.textContaining('of 6', findRichText: true), findsWidgets);
    await tester.tap(find.textContaining('Servers  2', findRichText: true));
    await tester.pumpAndSettle();
    // The totals are theirs.
    expect(find.text('Media box'), findsOneWidget);
    expect(find.text('Desktop'), findsNothing);
    expect(find.text('All of them'), findsOneWidget);
    await picture(tester, 'tags-desktop');
    await tester.enterText(find.byType(TextField), 'build');
    await tester.pumpAndSettle();
    expect(find.text('Media box'), findsNothing);
    await tester.enterText(find.byType(TextField), 'studio');
    await tester.pumpAndSettle();
    expect(find.text('No machine matches.'), findsOneWidget);
    await tester.tap(find.textContaining('Show all', findRichText: true));
    await tester.pumpAndSettle();
    expect(find.text('Desktop'), findsOneWidget);
    expect(find.text('studio'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  for (final (name, size, platform) in [
    ('phone', phone, TargetPlatform.android),
    ('desktop', desktop, TargetPlatform.linux),
  ]) {
    testWidgets('the list: by fleet or tag, and only what needs someone, on a $name', (tester) async {
      tester.binding.defaultBinaryMessenger.setMockMessageHandler('hawk/video', (_) async => null);
      final client = await open(tester, size, const []);
      client.lists = [company()];
      client.show([
        machine('Living room PC', tags: ['Windows']),
        machine('linux-box', tags: ['Linux']),
        machine('Old laptop', online: false, tags: ['Windows']),
        machine('New PC', added: false),
      ]);
      await tester.pumpAndSettle();
      await press(tester, 'List');
      expect(kept.machinesAs, 'list');
      double top(String text) => tester.getTopLeft(find.text(text)).dy;
      expect(top('EXAMPLE LTD / LYON'), lessThan(top('Old laptop')));
      expect(top('Old laptop'), lessThan(top('EXAMPLE LTD / PARIS')));
      expect(top('EXAMPLE LTD / PARIS'), lessThan(top('linux-box')));
      expect(top('New PC'), greaterThan(top('NOT ADDED YET')));
      await picture(tester, 'machine-list-$name');

      await press(tester, 'Tag');
      expect(kept.machinesBy, 'tag');
      expect(top('LINUX'), lessThan(top('WINDOWS')));
      expect(find.text('WITHOUT A TAG'), findsOneWidget);

      await tester.tap(find.textContaining('Needs attention  1', findRichText: true));
      await tester.pumpAndSettle();
      expect(find.text('New PC'), findsOneWidget);
      expect(find.text('linux-box'), findsNothing);
      await tester.tap(find.textContaining('Offline  1', findRichText: true));
      await tester.pumpAndSettle();
      expect(find.text('Old laptop'), findsOneWidget);
      expect(find.text('New PC'), findsNothing);
      await tester.tap(find.textContaining('Show all', findRichText: true));
      await tester.pumpAndSettle();

      // A terminal of its own, without the screen.
      await press(tester, 'TERMINAL');
      expect(client.calls, ['watch linux-box without its screen']);
      await tester.tap(find.byTooltip('Disconnect'));
      await tester.pumpAndSettle();
      expect(find.text('WINDOWS'), findsOneWidget);
    }, variant: TargetPlatformVariant.only(platform));
  }

  testWidgets('tags are put on and taken off a machine', (tester) async {
    const path = 'PUT /api/machines/Media%20box/tags';
    final client = await open(tester, phone, tagged);
    await picture(tester, 'tags-phone');
    await tester.scrollUntilVisible(find.text('Media box'), 200, scrollable: find.byType(Scrollable).first);
    await press(tester, 'Media box');
    await tester.tap(find.bySemanticsLabel('Take the tag Home off'));
    await tester.pumpAndSettle();
    expectSent(client, (
      path,
      {
        'tags': ['Servers'],
      },
    ));
    client.show([
      machine('Media box', tags: ['Servers']),
      ...tagged.take(3),
    ]);
    await tester.pumpAndSettle();
    expect(find.bySemanticsLabel('Take the tag Home off'), findsNothing);
    await tester.tap(find.bySemanticsLabel('Add a tag'));
    await tester.pumpAndSettle();
    await picture(tester, 'tag-editor-phone');
    // One in use, or a new one.
    await tester.tap(find.bySemanticsLabel('Add the tag Linux'));
    await tester.pumpAndSettle();
    expectSent(client, (
      path,
      {
        'tags': ['Servers', 'Linux'],
      },
    ));
    client.answers[path] = const RelayError(message: 'a machine can have up to 12 tags', stepUp: false);
    await tester.enterText(find.byType(TextField), ' Films ');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expectSent(client, (
      path,
      {
        'tags': ['Servers', 'Films'],
      },
    ));
    expect(find.text('a machine can have up to 12 tags'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a relay without tags has no way to add one', (tester) async {
    await open(tester, desktop, [machine('Studio', tags: null)]);
    await press(tester, 'Studio');
    expect(find.bySemanticsLabel('Add a tag'), findsNothing);
  });

  testWidgets('the accent is kept, and what\'s on it stays readable', (tester) async {
    await open(tester, desktop, few);
    await press(tester, 'SETTINGS');
    await press(tester, 'Violet');
    expect(Hawk.accent, const Color(0xFFA78BFA));
    expect(Hawk.onAccent, Hawk.base);
    await picture(tester, 'accent');
    await tester.enterText(find.byType(TextField).first, '#20205');
    expect(kept.accent, const Color(0xFFA78BFA));
    await tester.enterText(find.byType(TextField).first, '#202050');
    await tester.pumpAndSettle();
    expect(kept.accent, const Color(0xFF202050));
    expect(Hawk.onAccent, const Color(0xFFFFFFFF));
    await press(tester, 'RESET TO CYAN');
    expect(Hawk.accent, Hawk.accents.first.$1);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('a first authenticator app: a key, a code, the password, then recovery codes', (tester) async {
    final client = await open(tester, phone, few);
    settle(client);
    client.answers['GET $mfa'] = {'factors': <Json>[], 'recoveryCodesLeft': 0, 'required': false};
    const uri = 'otpauth://totp/Hawk:you%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=Hawk';
    client.answers['POST $mfa/totp/setup'] = {'secret': 'JBSWY3DPEHPK3PXP', 'uri': uri};
    await press(tester, 'SETTINGS');
    expect(find.textContaining('Anyone with your password'), findsOneWidget);
    await press(tester, 'SET UP AN AUTHENTICATOR APP');
    expect(find.text('JBSW Y3DP EHPK 3PXP'), findsOneWidget);
    final fields = find.descendant(of: find.byType(TwoFactor), matching: find.byType(TextField));
    await tester.ensureVisible(fields.at(1));
    // The key is selectable text, not a field.
    await tester.enterText(find.widgetWithText(TextField, 'Authenticator app'), 'My phone');
    await tester.enterText(fields.at(fields.evaluate().length - 2), ' 123456 ');
    await tester.enterText(fields.last, 'the password');
    await tester.pumpAndSettle();
    await picture(tester, 'authenticator-phone');
    client.answers['POST $mfa/totp'] = {
      'recoveryCodes': ['AAAA-1111', 'BBBB-2222'],
    };
    await press(tester, 'TURN ON');
    expectSent(client, (
      'POST $mfa/totp',
      {'secret': 'JBSWY3DPEHPK3PXP', 'code': '123456', 'label': 'My phone', 'password': 'key from the password'},
    ));
    // In sight, wherever the page was.
    expect(find.textContaining('AAAA-1111').hitTestable(), findsOneWidget);
    expect(find.text('I\'VE SAVED THEM').hitTestable(), findsOneWidget);
    await picture(tester, 'recovery-phone');
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a relay that requires a second factor lets nothing else through', (tester) async {
    sized(tester, phone);
    final client = FakeClient();
    client.answers['GET /api/session'] = user(setup: true);
    client.answers['POST $mfa/totp/setup'] = {'secret': 'JBSWY3DPEHPK3PXP', 'uri': 'otpauth://totp/Hawk'};
    client.answers['POST $mfa/totp'] = {
      'recoveryCodes': ['AAAA-1111'],
    };
    await tester.pumpWidget(
      HawkApp(
        home: MachinesPage(client: client, account: 'you@example.com'),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Set up two-factor authentication'), findsOneWidget);
    expect(find.text('SETTINGS'), findsNothing);
    expect(find.text('LOG OUT'), findsOneWidget);
    await press(tester, 'TURN ON');
    client.answers['GET /api/session'] = user();
    await press(tester, 'I\'VE SAVED THEM');
    expect(find.text('Set up two-factor authentication'), findsNothing);
    expect(find.text('SETTINGS'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a sign-in from somewhere new is asked about', (tester) async {
    sized(tester, phone);
    final client = FakeClient();
    settle(client);
    client.answers['GET /api/session'] = user(verified: false);
    client.answers['GET $alerts'] = {
      'enabled': true,
      'alerts': [
        {'id': 7, 'at': seconds, 'ip': '203.0.113.9', 'userAgent': windows, 'newAddress': true, 'newBrowser': true},
      ],
    };
    await tester.pumpWidget(
      HawkApp(
        home: MachinesPage(client: client, account: 'you@example.com'),
      ),
    );
    client.show(few);
    await tester.pumpAndSettle();
    expect(find.textContaining('a new address and browser: Firefox on Windows at 203.0.113.9'), findsOneWidget);
    await picture(tester, 'banners-phone');
    await press(tester, 'SEND THE LINK AGAIN');
    expectSent(client, ('POST /api/account/verify-email/resend', null));

    client.answers['GET $alerts'] = {'enabled': true, 'alerts': <Json>[]};
    await press(tester, 'NOT ME: SIGN OUT EVERYWHERE ELSE');
    expectSent(client, ('POST $alerts/7', {'mine': false}));
    expect(find.textContaining('knows your password'), findsOneWidget);
    await press(tester, 'OPEN SETTINGS');
    expect(find.text('Identity key'), findsOneWidget);
    expect(find.textContaining('knows your password'), findsNothing);
    // Back goes to the machines.
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    expect(find.text('Living room PC'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  const enrolled = {'expiresAt': 1766605000, 'relayPin': 'AbCdEfGhIjKlMnOpQrStUvWxYz0123456789+/AbCdE='};
  const enroll = 'POST /api/machines/enroll';
  Machine added({bool there = false}) => machine('NEW-PC', added: there, enrollCode: there ? null : 'the hash');

  testWidgets('adding a machine: a code, a setup file, and its key checked', (tester) async {
    final vault = FakeVault();
    kept = Kept(vault);
    final files = localFiles = FakeLocalFiles();
    addTearDown(() => localFiles = SystemFiles());
    final copied = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') copied.add((call.arguments as Map)['text'] as String);
      return null;
    });
    final client = await open(tester, desktop, few);
    client.answers[enroll] = enrolled;
    await press(tester, 'ADD MACHINE');
    // The relay doesn't hear the code.
    expectSent(client, (
      enroll,
      {'codeHash': 'the hash', 'fleet': 'home', 'into': 'home', 'fleetBinding': 'the binding'},
    ));
    expect(kept.code('the hash')?.code, '01234-56789-ABCDE-FGHJK-MNPQR');
    expect(find.text('Waiting for it'), findsOneWidget);
    expect(find.textContaining('They aren\'t shown this machine\'s name or what\'s done on it'), findsOneWidget);
    // The commands, as hawk-setup and the Linux agent take them.
    expect(find.textContaining('hawk-setup install agent --relay relay.example.com --pin '), findsNWidgets(2));
    expect(find.textContaining('sudo ./hawk-setup install agent --relay relay.example.com --pin '), findsOneWidget);
    expect(find.textContaining('--profile'), findsNothing);
    await press(tester, 'Family PC');
    expect(find.textContaining('--code 01234-56789-ABCDE-FGHJK-MNPQR --profile family'), findsNWidgets(2));
    await picture(tester, 'add-desktop');

    expect(find.bySemanticsLabel(RegExp('Copy the key pin')), findsOneWidget);
    await tester.ensureVisible(find.text('COPY').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('COPY').first);
    await tester.pump();
    expect(copied, ['01234-56789-ABCDE-FGHJK-MNPQR']);
    await press(tester, 'SAVE THE SETUP FILE');
    expect(files.saved, ['hawk-setup-relay.example.com.json']);
    expect(jsonDecode(client.written.values.single), {
      'hawkSetup': 1,
      'relay': 'relay.example.com',
      'pin': enrolled['relayPin'],
      'code': '01234-56789-ABCDE-FGHJK-MNPQR',
      'expiresAt': enrolled['expiresAt'],
      'settings': {'update.policy': 'auto', 'remote.access': 'wait'},
    });

    client.events.add(AppEvent.machines(machines: [...few, added()]));
    await tester.pumpAndSettle();
    expect(client.changes, ['add NEW-PC with key of NEW-PC to home']);
    expect(kept.code('the hash'), isNull);
    client.events.add(AppEvent.machines(machines: [...few, added(there: true)]));
    await tester.pumpAndSettle();
    expect(client.changes, hasLength(1));
    await press(tester, 'OPEN NEW-PC');
    expect(find.text('Add a machine'), findsNothing);
    expect(find.text('CONNECT'), findsOneWidget);
    await tester.pump(const Duration(seconds: 5));
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('adding a machine on a phone, with a fresh code first', (tester) async {
    final client = await open(tester, phone, []);
    client.answers[enroll] = const RelayError(message: 'confirm it', stepUp: true);
    await press(tester, 'ADD MACHINE');
    await press(tester, 'CANCEL');
    expect(find.text('No machines yet'), findsOneWidget);
    client.answers[enroll] = const RelayError(message: 'confirm your email address first', stepUp: false);
    await press(tester, 'ADD MACHINE');
    expect(find.text('confirm your email address first'), findsOneWidget);
    await picture(tester, 'add-refused-phone');

    client.answers[enroll] = enrolled;
    await press(tester, 'ADD MACHINE');
    expect(find.text('confirm your email address first'), findsNothing);
    await picture(tester, 'add-phone');

    // It connected minutes later: the code from the authenticator is due again.
    client.changeError = const RelayError(message: 'confirm it', stepUp: true);
    client.events.add(AppEvent.machines(machines: [added()]));
    await tester.pumpAndSettle();
    expect(find.textContaining('NEW-PC connected with your code'), findsOneWidget);
    await picture(tester, 'add-confirm-phone');
    // Not now. It isn't asked again by itself, and can be done later.
    await press(tester, 'CANCEL');
    client.events.add(AppEvent.machines(machines: [added()]));
    await tester.pumpAndSettle();
    expect(find.textContaining('NEW-PC connected'), findsNothing);
    expect(find.text('NOT ADDED YET'), findsOneWidget);
    await picture(tester, 'add-arrived-phone');
    await press(tester, 'OPEN NEW-PC');
    // There's nothing else to do with it before.
    expect(find.text('SHARING'), findsNothing);
    client.changeError = null;
    await press(tester, 'ADD IT');
    expect(client.changes, ['add NEW-PC with key of NEW-PC to home']);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a machine whose key isn\'t bound to the code isn\'t added', (tester) async {
    final client = await open(tester, phone, []);
    client.answers[enroll] = enrolled;
    client.honest = false;
    await press(tester, 'ADD MACHINE');
    client.events.add(AppEvent.machines(machines: [added()]));
    await tester.pumpAndSettle();
    expect(client.changes, isEmpty);
    expect(find.textContaining('may not be your machine'), findsOneWidget);
    expect(find.text('OPEN NEW-PC'), findsNothing);
    // Back to the list, as the system's own button does.
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    expect(find.text('NOT ADDED'), findsOneWidget);
    await press(tester, 'NEW-PC');
    expect(find.textContaining('may not be your machine'), findsOneWidget);
    expect(find.textContaining('THE FINGERPRINTS MATCH'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a machine added elsewhere is left to its owner', (tester) async {
    final client = await open(tester, desktop, [added()]);
    expect(client.changes, isEmpty);
    await press(tester, 'NEW-PC');
    // Not for this account to add, as far as is known.
    await press(tester, 'THE FINGERPRINTS MATCH: ADD IT');
    expect(client.changes, isEmpty);
    expect(find.textContaining('You may not add machines'), findsOneWidget);
    client.lists = [company()];
    await press(tester, 'FLEETS');
    await press(tester, 'MACHINES');
    await press(tester, 'THE FINGERPRINTS MATCH: ADD IT');
    expect(client.changes, ['add NEW-PC with key of NEW-PC to home']);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  /// The one to type in with that example in it.
  Finder field(String hint) => find.byWidgetPredicate((one) => one is TextField && one.decoration?.hintText == hint);

  for (final (name, size, platform) in [
    ('desktop', desktop, TargetPlatform.linux),
    ('phone', phone, TargetPlatform.android),
  ]) {
    testWidgets('a setup file for many machines, on a $name', (tester) async {
      kept = Kept(FakeVault()..locked = true);
      final files = localFiles = FakeLocalFiles();
      addTearDown(() => localFiles = SystemFiles());
      final client = await open(tester, size, few);
      final until = DateTime.now().millisecondsSinceEpoch ~/ 1000 + 20 * 24 * 3600;
      FleetKey key(String id, String name, {int used = 12, bool works = true, String by = 'my key'}) => FleetKey(
        id: id,
        name: name,
        into: 'paris',
        by: by,
        byAddress: 'kim@example.com',
        machines: 500,
        used: used,
        until: until,
        works: works,
      );
      client.lists = [
        company(
          keys: [
            key('k1', 'Laptops, January'),
            key('k2', 'Classroom', used: 500, works: false, by: 'key of kim'),
          ],
        ),
      ];
      await press(tester, 'FLEETS');
      await press(tester, 'Paris');
      await tab(tester, 'MACHINES');
      Future<void> reveal(Finder what) async {
        await tester.ensureVisible(what);
        await tester.pumpAndSettle();
      }

      expect(find.textContaining('12 of 500 machines, until'), findsOneWidget);
      expect(find.textContaining('by kim@example.com'), findsOneWidget);
      expect(find.text('USED UP'), findsOneWidget);
      await reveal(find.text('STOP'));
      await press(tester, 'STOP');
      await press(tester, 'STOP LAPTOPS, JANUARY?');
      expect(client.changes.removeLast(), 'remove-key id=k1');

      await reveal(find.text('NEW FILE'));
      await press(tester, 'NEW FILE');
      await tester.enterText(field('Laptops, January'), ' Desks ');
      await tester.enterText(field('500'), '80');
      await tester.pumpAndSettle();
      // Not without saying whether they can be loosened later.
      await reveal(find.text('MAKE THE FILE'));
      await press(tester, 'MAKE THE FILE');
      expect(client.changes, isEmpty);
      await reveal(find.text('Personal'));
      await press(tester, 'Personal');
      await reveal(find.text('A day later'));
      await press(tester, 'A day later');
      expect(find.textContaining('it counts a day later'), findsOneWidget);
      await picture(tester, 'setup-file-$name');
      await reveal(find.text('MAKE THE FILE'));
      await press(tester, 'MAKE THE FILE');
      expect(
        client.changes.removeLast(),
        'a setup file "Desks" for 80 in paris on relay.example.com, '
        '{shell.enabled: true, files.enabled: true, remote.loosen: wait}',
      );
      expect(find.textContaining('--setup-file hawk-setup-'), findsNWidgets(2));
      await reveal(find.text('SAVE THE SETUP FILE'));
      await press(tester, 'SAVE THE SETUP FILE');
      expect(find.text('SAVED'), findsOneWidget);
      expect(files.saved, ['hawk-setup-relay.example.com.json']);
      await picture(tester, 'setup-file-made-$name');
      await reveal(find.text('DONE'));
      await press(tester, 'DONE');
      expect(find.textContaining('--setup-file'), findsNothing);
    });

    testWidgets('fleets, groups and what someone can do, on a $name', (tester) async {
      final onPhone = size == phone;
      // By the test's own clock, as for sharing.
      kept = Kept(FakeVault()..locked = true);
      final client = await open(tester, size, few);
      client.lists = [company()];
      Future<void> back() async {
        if (!onPhone) return;
        await tester.binding.handlePopRoute();
        await tester.pumpAndSettle();
      }

      await press(tester, 'FLEETS');
      await picture(tester, 'fleets-$name');
      await press(tester, 'Paris');
      expect(find.text('Example Ltd · 2 machines'), findsOneWidget);
      expect(find.text('Living room PC'), findsOneWidget);
      expect(find.text('Old laptop'), findsNothing);
      // The one above reaches it too, and says so.
      expect(find.text('FROM EXAMPLE LTD'), findsOneWidget);
      await picture(tester, 'fleet-$name');

      // Kim's, on all of it.
      expect(find.text('kim@example.com'), findsOneWidget);
      await press(tester, 'kim@example.com');
      expect(find.text('What can kim@example.com do here?'), findsOneWidget);
      expect(find.textContaining('Watch the screen, Sound'), findsOneWidget);
      await picture(tester, 'fleet-can-$name');
      await press(tester, 'CLOSE');

      await press(tester, 'NEW FLEET INSIDE');
      await tester.enterText(field('Paris'), ' Lab ');
      await tester.pumpAndSettle();
      await press(tester, 'CREATE');
      expect(client.changes.removeLast(), 'add-fleet id=new 1 name=Lab parent=paris');
      await tab(tester, 'MACHINES');
      await picture(tester, 'fleet-machines-$name');
      await press(tester, 'Move to…');
      await tester.tap(find.text('Example Ltd / Lyon').last);
      await tester.pumpAndSettle();
      expect(client.changes.removeLast(), 'move-machine id=Living room PC into=lyon');

      // What it says of its machines' settings.
      await tab(tester, 'SETTINGS');
      final terminals = find.descendant(
        of: find.byType(FleetSettingsBlock),
        matching: find.text('Each machine\'s own'),
      );
      await tester.ensureVisible(terminals.first);
      await tester.pumpAndSettle();
      await tester.tap(terminals.first);
      await tester.pumpAndSettle();
      await tester.tap(find.text('On').last);
      await tester.pumpAndSettle();
      expect(find.textContaining('Terminals on, for 2 machines. This can let people do more.'), findsOneWidget);
      await tester.ensureVisible(find.text('SAVE THE SETTINGS'));
      await tester.pumpAndSettle();
      await picture(tester, 'fleet-settings-$name');
      await press(tester, 'SAVE THE SETTINGS');
      expect(client.changes.removeLast(), 'settings id=paris settings=+shell.enabled=true');
      await press(tester, 'Personal');
      expect(find.textContaining('Files on, for 2 machines.'), findsOneWidget);
      await press(tester, 'SAVE THE SETTINGS');
      expect(
        client.changes.removeLast(),
        'settings id=paris settings=clipboard.mode=pull,+displays.shareable=all,+files.enabled=true,'
        '+shell.enabled=true,shell.system=false',
      );

      // A new group, for more than Paris.
      await tab(tester, 'PEOPLE');
      await press(tester, 'NEW GROUP');
      await tester.enterText(field('Technicians'), 'Night shift');
      await press(tester, 'Lyon  (1 machine)');
      await press(tester, 'Health only');
      expect(find.text('This lets whoever is put in it see how it\'s doing on 3 machines.'), findsOneWidget);
      await picture(tester, 'group-new-$name');
      await press(tester, 'CREATE THE GROUP');
      expect(
        client.changes.removeLast(),
        'group id=new 2 name=Night shift permissions=${named('Health only').join(',')} covers=fleet:paris,fleet:lyon',
      );

      // Somebody is put in one, for a week.
      await back();
      await press(tester, 'Paris IT');
      client.answers['POST /api/users/lookup'] = {'email': 'lee@example.com', 'publicKey': 'key of lee'};
      await tester.enterText(field('name@example.com'), 'Lee@example.com');
      await press(tester, 'Until revoked');
      await tester.tap(find.text('For 1 week').last);
      await tester.pumpAndSettle();
      expect(find.textContaining('This lets Lee@example.com watch the screen'), findsOneWidget);
      await picture(tester, 'group-$name');
      await press(tester, 'PUT IN THE GROUP');
      final week = DateTime.now().millisecondsSinceEpoch ~/ 1000 + 7 * 86400;
      final put = RegExp(r'^put group=it person=key of lee address=lee@example\.com from=- until=(\d+)$');
      expect(int.parse(put.firstMatch(client.changes.removeLast())![1]!), closeTo(week, 60));
      await press(tester, 'TAKE OUT');
      await press(tester, 'CONFIRM');
      expect(client.changes.removeLast(), 'take group=it person=key of kim');
      await tester.pump(const Duration(seconds: 5));

      // A machine for Lyon: how is said where the machines are.
      await back();
      await press(tester, 'Lyon');
      client.answers[enroll] = enrolled;
      await press(tester, 'ADD A MACHINE');
      expect(find.text('Add a machine to Lyon'), findsOneWidget);
      expect(client.sent.last.$2, containsPair('into', 'lyon'));
      client.events.add(AppEvent.machines(machines: [...few, added()]));
      await tester.pumpAndSettle();
      expect(client.changes, ['add NEW-PC with key of NEW-PC to lyon']);
      await tester.pump(const Duration(seconds: 5));
    }, variant: TargetPlatformVariant.only(platform));
  }

  for (final (name, size, platform) in [
    ('desktop', desktop, TargetPlatform.linux),
    ('phone', phone, TargetPlatform.android),
  ]) {
    testWidgets('only permissions of its own, on a $name', (tester) async {
      kept = Kept(FakeVault()..locked = true);
      final client = await open(tester, size, few);
      client.lists = [company()];
      Future<void> tick(String group) async {
        final check = find.widgetWithText(Check, group);
        await tester.ensureVisible(check);
        await tester.pumpAndSettle();
        await tester.tap(check);
        await tester.pumpAndSettle();
      }

      await press(tester, 'FLEETS');
      expect(find.text('Own permissions only'), findsNothing, reason: 'nothing is above it');
      await press(tester, 'Paris');
      expect(find.text('THESE STILL REACH IT'), findsNothing);
      await press(tester, 'Own permissions only');
      // Paris IT is its own; the one from above is kept out, unless it's ticked.
      expect(find.text('National IT won\'t reach Paris any more.'), findsOneWidget);
      await tester.ensureVisible(find.text('PERMISSIONS FROM ABOVE'));
      await tester.pumpAndSettle();
      await picture(tester, 'own-permissions-$name');
      await press(tester, 'SAVE');
      expect(client.changes.removeLast(), 'own place=fleet:paris on=1 kept=');
      await press(tester, 'Own permissions only');
      await tick('National IT');
      expect(find.textContaining('won\'t reach Paris'), findsNothing);
      await press(tester, 'SAVE');
      expect(client.changes.removeLast(), 'own place=fleet:paris on=1 kept=national');

      // On one of its machines, both come from above.
      if (size == phone) {
        await tester.binding.handlePopRoute();
        await tester.pumpAndSettle();
      }
      await press(tester, 'MACHINES');
      await press(tester, 'Living room PC');
      await tab(tester, 'ACCESS');
      await press(tester, 'Own permissions only');
      await tick('Paris IT');
      expect(find.text('National IT won\'t reach Living room PC any more.'), findsOneWidget);
      await press(tester, 'SAVE');
      expect(client.changes.removeLast(), 'own place=machine:Living room PC on=1 kept=it');
      await tester.pump(const Duration(seconds: 5));
    }, variant: TargetPlatformVariant.only(platform));
  }

  testWidgets('who may not say so sees that groups are kept out', (tester) async {
    final client = await open(tester, desktop, few);
    client.lists = [company(me: 'key of ana')];
    await press(tester, 'FLEETS');
    await press(tester, 'Paris');
    expect(find.text('Own permissions only'), findsNothing);
    client.lists = [
      company(me: 'key of ana').withOwn('fleet:lyon', ['national']),
    ];
    await press(tester, 'MACHINES');
    await press(tester, 'FLEETS');
    await press(tester, 'Lyon');
    expect(find.text('Own permissions only'), findsOneWidget);
    await press(tester, 'Own permissions only');
    expect(find.text('SAVE'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('what\'s new and waits is said, on the fleet and the machine', (tester) async {
    kept = Kept(FakeVault()..locked = true);
    WaitingChange change(int? until, {String settings = ''}) => WaitingChange(
      number: until == null ? 12 : 13,
      until: until,
      by: 'kim@example.com',
      people: until == null ? const ['ana@example.com'] : const [],
      settings: settings,
    );
    final waits = [change(null), change(4000000000, settings: '+shell.enabled=true')];
    final client = await open(tester, desktop, [machine('Living room PC', waiting: waits), machine('Studio')]);
    client.lists = [company()];
    await press(tester, 'FLEETS');
    expect(find.text('WAITING'), findsOneWidget);
    expect(find.text('ana@example.com may do more'), findsOneWidget);
    expect(find.text('From kim@example.com · on Living room PC · counts once accepted at the machine'), findsOneWidget);
    expect(find.textContaining('counts from 2096-'), findsOneWidget);
    await picture(tester, 'fleet-waiting-desktop');
    await press(tester, 'MACHINES');
    await press(tester, 'Living room PC');
    await tab(tester, 'ACCESS');
    expect(find.text('From kim@example.com · counts once accepted at the machine'), findsOneWidget);
    await press(tester, 'MACHINES');
    await press(tester, 'Studio');
    await tab(tester, 'ACCESS');
    expect(find.text('WAITING'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  for (final (name, size, platform) in [
    ('desktop', desktop, TargetPlatform.linux),
    ('phone', phone, TargetPlatform.android),
  ]) {
    testWidgets('a fleet is handed over, on a $name', (tester) async {
      kept = Kept(FakeVault()..locked = true);
      final client = await open(tester, size, few);
      client
        ..lists = [company(rule: const SecondPerson(machines: 10, hours: 24))]
        ..answers['POST /api/users/lookup'] = {'email': 'lee@example.com', 'publicKey': 'key of lee'};
      await press(tester, 'FLEETS');
      await press(tester, 'Example Ltd');
      await tab(tester, 'SETTINGS');
      await press(tester, 'HAND IT OVER…');
      await tester.enterText(field('name@example.com'), 'lee@example.com');
      await tester.pumpAndSettle();
      expect(find.textContaining('with 3 machines, and you can\'t reach it any more.'), findsOneWidget);
      expect(find.textContaining('This takes a second person'), findsOneWidget);
      await press(tester, 'Stay as an administrator');
      expect(
        find.textContaining('and you stay as an administrator, until the new owner says otherwise.'),
        findsOneWidget,
      );
      await tester.ensureVisible(find.text('CANCEL'));
      await tester.pumpAndSettle();
      await picture(tester, 'hand-over-$name');
      await press(tester, 'OFFER IT');
      expect(client.changes.removeLast(), 'offer person=key of lee address=lee@example.com stays=new 1');

      Offer offer(String to) => Offer(to: to, address: 'lee@example.com', stays: false, until: 4000000000);
      client.lists = [company(offer: offer('key of lee'))];
      await tester.pump(const Duration(seconds: 30));
      await tester.pumpAndSettle();
      expect(find.textContaining('Offered to lee@example.com, who can take it over until 2096-'), findsOneWidget);
      expect(find.text('OFFERED TO YOU'), findsNothing);
      await press(tester, 'TAKE THE OFFER BACK');
      expect(client.changes.removeLast(), 'end-offer ');
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('the company a relay is for gets its fleet, on a $name', (tester) async {
      sized(tester, size);
      final client = FakeClient()
        ..answers['GET /api/session'] = user()
        ..relayFor = const Company(name: 'Example, Inc.', sites: ['Paris', 'Lyon', 'Lille', 'Nice', 'Metz']);
      await tester.pumpWidget(
        HawkApp(
          home: MachinesPage(client: client, account: 'you@example.com'),
        ),
      );
      client.show(const []);
      await tester.pumpAndSettle();
      final banner = find.textContaining('This relay is for Example, Inc.: ');
      expect(
        find.textContaining('make its fleet, with Paris, Lyon, Lille and 2 more inside, for its machines.'),
        findsOneWidget,
      );
      await picture(tester, 'company-$name');
      client.changeError = const RelayError(message: 'no way through', stepUp: false);
      await press(tester, 'MAKE IT');
      expect(find.textContaining('(no way through)'), findsOneWidget);
      client
        ..changeError = null
        ..lists = [company()];
      await press(tester, 'MAKE IT');
      expect(
        client.changes.single,
        'make the fleet of Example, Inc. for you@example.com, with Paris, Lyon, Lille, Nice, Metz',
      );
      // Its page is open, and has it.
      expect(banner, findsNothing);
      expect(find.text('Example Ltd'), findsWidgets);
    });

    testWidgets('whoever it is offered to takes it or not, on a $name', (tester) async {
      kept = Kept(FakeVault()..locked = true);
      final client = await open(tester, size, few);
      const offer = Offer(to: 'key of lee', address: 'lee@example.com', stays: true, until: 4000000000);
      // In none of its groups yet.
      client.lists = [company(me: 'key of lee', offer: offer)];
      await press(tester, 'FLEETS');
      expect(find.text('OFFERED TO YOU'), findsOneWidget);
      expect(
        find.textContaining('the fleet Example Ltd, with 3 machines, 2 fleets inside and 2 people who have access.'),
        findsOneWidget,
      );
      expect(find.textContaining('Then owner@example.com stays as an administrator, until you say'), findsOneWidget);
      await picture(tester, 'offered-$name');
      await press(tester, 'NO THANKS');
      expect(client.changes.removeLast(), 'end-offer ');
      await press(tester, 'TAKE IT OVER');
      expect(client.changes, isEmpty, reason: 'it asks first');
      // Whoever offers it isn't who they were.
      await tryKeeping(kept.ownerSeen(client.relay(), 'owner@example.com', 'another key'));
      await press(tester, 'CONFIRM: IT\'S YOURS THEN');
      expect(client.changes, isEmpty);
      await press(tester, 'THEY CONFIRMED THE NEW ONE');
      await press(tester, 'TAKE IT OVER');
      await press(tester, 'CONFIRM: IT\'S YOURS THEN');
      expect(client.changes.removeLast(), 'take-over ');
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('large changes are proposed, agreed to and dropped, on a $name', (tester) async {
      kept = Kept(FakeVault()..locked = true);
      final client = await open(tester, size, few);
      client.lists = [company()];
      await press(tester, 'FLEETS');
      await press(tester, 'Example Ltd');
      await tab(tester, 'SETTINGS');
      await press(tester, 'No');
      await tester.tap(find.text('From 10 machines').last);
      await tester.pumpAndSettle();
      expect(find.textContaining('access to 10 machines or more, and'), findsOneWidget);
      await picture(tester, 'second-person-$name');
      await press(tester, 'SAVE THE RULE');
      expect(client.changes.removeLast(), 'second-person machines=10 hours=24');

      // Now that it's there: one of Ana's, and one of this account's.
      Proposal proposal(int number, String by, {int? aloneFrom, required bool mayAgree}) => Proposal(
        number: number,
        by: by,
        time: 1700000000,
        kind: 'settings',
        fields: const {'id': 'paris', 'settings': '+shell.enabled=true'},
        mayAgree: mayAgree,
        mayDrop: true,
        aloneFrom: aloneFrom,
      );
      client
        ..large = ((kind) => kind == 'put' || kind == 'share')
        ..lists = [
          company(
            rule: const SecondPerson(machines: 10, hours: 24),
            proposals: [
              proposal(7, 'key of ana', mayAgree: true),
              proposal(8, 'my key', aloneFrom: 4000000000, mayAgree: false),
            ],
          ),
        ];
      await tester.pump(const Duration(seconds: 30));
      await tester.pumpAndSettle();
      expect(find.text('Paris: Terminals on, for 2 machines.'), findsNWidgets(2));
      expect(find.textContaining('From ana@example.com, '), findsOneWidget);
      expect(find.textContaining('or you alone from 2096-'), findsOneWidget);
      await tester.ensureVisible(find.text('PROPOSED'));
      await tester.pumpAndSettle();
      await picture(tester, 'proposed-$name');
      await press(tester, 'AGREE');
      await press(tester, 'CONFIRM');
      expect(client.changes.removeLast(), 'agree proposal=7');
      await press(tester, 'TAKE BACK');
      expect(client.changes.removeLast(), 'drop proposal=8');

      // Said before it's signed, and after.
      if (size == phone) {
        await tester.binding.handlePopRoute();
        await tester.pumpAndSettle();
      }
      await press(tester, 'Paris IT');
      client.answers['POST /api/users/lookup'] = {'email': 'lee@example.com', 'publicKey': 'key of lee'};
      expect(find.textContaining('This takes a second person'), findsNothing);
      await tester.enterText(field('name@example.com'), 'lee@example.com');
      await tester.pumpAndSettle();
      expect(find.textContaining('or once you go ahead alone, in 1 day.'), findsOneWidget);
      await press(tester, 'PUT IN THE GROUP');
      expect(client.changes.removeLast(), startsWith('put group=it person=key of lee'));
      expect(find.textContaining('Proposed. It counts once somebody else'), findsOneWidget);
    }, variant: TargetPlatformVariant.only(platform));
  }

  for (final (name, size, platform) in [
    ('desktop', desktop, TargetPlatform.linux),
    ('phone', phone, TargetPlatform.android),
  ]) {
    testWidgets('people by machines, on a $name', (tester) async {
      kept = Kept(FakeVault()..locked = true);
      final client = await open(tester, size, few);
      client.lists = [company()];
      client.shared['Living room PC'] = [share('friend', until: 4000000000)];
      void known(String name) =>
          client.answers['POST /api/users/lookup'] = {'email': '$name@example.com', 'publicKey': 'key of $name'};
      await press(tester, 'FLEETS');
      await press(tester, 'Paris');
      Finder cell(String who, String machine) =>
          find.bySemanticsLabel(RegExp('^${RegExp.escape('$who@example.com on $machine')}'));
      String said(String who, String machine) => tester.getSemantics(cell(who, machine)).label.split(': ').last;
      expect(said('kim', 'Living room PC'), 'Can watch, Paris IT');
      expect(said('friend', 'linux-box'), 'nothing');
      expect(said('friend', 'Living room PC'), startsWith('Can watch, until 2096-'));
      expect(find.text('Owner'), findsNWidgets(2));
      await picture(tester, 'people-$name');

      // Press what someone doesn't have, to give it.
      known('friend');
      await tester.ensureVisible(cell('friend', 'linux-box'));
      await tester.pumpAndSettle();
      await tester.tap(cell('friend', 'linux-box'));
      await tester.pumpAndSettle();
      expect(find.text('friend@example.com on linux-box'), findsOneWidget);
      await press(tester, 'Full control');
      await picture(tester, 'people-cell-$name');
      client.changeError = const RelayError(message: 'confirm first', stepUp: true);
      await press(tester, 'SHARE');
      expect(find.text('Confirm it\'s you'), findsOneWidget);
      client.changeError = null;
      await tester.enterText(find.byType(TextField).last, '123456');
      await press(tester, 'CONFIRM');
      expect(find.text('friend@example.com on linux-box'), findsNothing);
      expect(said('friend', 'linux-box'), startsWith('Full control'));

      // What a group gives stays, and is said.
      await tester.ensureVisible(cell('kim', 'Living room PC'));
      await tester.pumpAndSettle();
      await tester.tap(cell('kim', 'Living room PC'));
      await tester.pumpAndSettle();
      expect(find.text('GIVE THEM MORE'), findsOneWidget);
      expect(find.textContaining('Their groups give them all of this already.'), findsOneWidget);
      await press(tester, 'Can control');
      expect(find.textContaining('Their groups give them all of this already.'), findsNothing);
      await press(tester, 'PARIS IT');
      expect(find.text('Put someone in it'.toUpperCase()), findsOneWidget);
      if (size == phone) {
        await tester.binding.handlePopRoute();
        await tester.pumpAndSettle();
      }
      await press(tester, 'Paris');

      // Several at once, and it stops halfway.
      known('new');
      await press(tester, 'SHARE WITH SOMEONE');
      await tester.enterText(field('name@example.com'), 'New@example.com');
      await tester.pumpAndSettle();
      Future<void> tick(String machine) async {
        await tester.ensureVisible(find.widgetWithText(Check, machine));
        await tester.pumpAndSettle();
        await tester.tap(find.widgetWithText(Check, machine));
        await tester.pumpAndSettle();
      }

      await tick('Living room PC');
      await tick('linux-box');
      await picture(tester, 'people-share-$name');
      client.failAfter = 1;
      await press(tester, 'SHARE');
      expect(find.textContaining('Done for 1 of 2 machines'), findsOneWidget);
      client.failAfter = null;
      await press(tester, 'SHARE');
      expect(find.text('Share with someone'), findsNothing);
      expect(
        [for (final machine in few) client.shared[machine.id]?.where((one) => one.address == 'new@example.com').length],
        [
          for (final machine in few) ['Living room PC', 'linux-box'].contains(machine.id) ? 1 : null,
        ],
      );

      // Taken back.
      await tester.ensureVisible(cell('friend', 'Living room PC'));
      await tester.pumpAndSettle();
      await tester.tap(cell('friend', 'Living room PC'));
      await tester.pumpAndSettle();
      await picture(tester, 'people-revoke-$name');
      await press(tester, 'REVOKE');
      await press(tester, 'TAKE IT AWAY?');
      expect(client.changes.last, 'unshare share of friend');
      expect(said('friend', 'Living room PC'), 'nothing');
      await tester.pump(const Duration(seconds: 5));
    }, variant: TargetPlatformVariant.only(platform));
  }

  testWidgets('somebody else\'s fleet shows what they may do there', (tester) async {
    final client = await open(tester, desktop, few);
    client.lists = [company(me: 'key of kim')];
    await press(tester, 'FLEETS');
    // Kim may only use the machines.
    expect(find.text('No fleet yet'), findsOneWidget);
    await press(tester, 'START A FLEET');
    expect(client.changes, ['start a fleet for you@example.com']);

    // Ana gives others access, and no more than theirs.
    client.lists = [company(me: 'key of ana')];
    await press(tester, 'MACHINES');
    await press(tester, 'FLEETS');
    expect(find.text('OWNER@EXAMPLE.COM'), findsOneWidget);
    expect(find.text('ADD A MACHINE'), findsNothing);
    await press(tester, 'NEW GROUP');
    await tester.enterText(field('Technicians'), 'Helpers');
    // None of the sets is theirs to give.
    expect(find.text('That\'s more than you have yourself'), findsNWidgets(6));
    await press(tester, 'Custom');
    // "Can watch" has sound, which Ana doesn't.
    expect(find.textContaining('You can\'t give more than you have'), findsOneWidget);
    await press(tester, 'Sound');
    await press(tester, 'Read the clipboard');
    expect(find.textContaining('You can\'t give more than you have'), findsNothing);
    await press(tester, 'Shut down');
    await press(tester, 'CREATE THE GROUP');
    expect(client.changes.last, 'group id=new 1 name=Helpers permissions=screen.watch covers=fleet:home');
    // One with more than Ana has isn't theirs to change.
    await press(tester, 'Paris IT');
    expect(find.textContaining('You can\'t change it'), findsOneWidget);
    expect(find.text('TAKE OUT'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('sharing: signed here, for the key first seen', (tester) async {
    // By the test's own clock, for it's waited for. Without a keyring, what's
    // seen holds until the app is closed.
    kept = Kept(FakeVault()..locked = true);
    final client = await open(tester, desktop, few);
    client.lists = [company()];
    client.shared['Living room PC'] = [
      share('friend', until: 4000000000),
      share('someone', permissions: named('Can control')),
    ];
    await tryKeeping(kept.ownerSeen(client.relay(), 'friend@example.com', 'key of friend'));
    await press(tester, 'Living room PC');
    await tab(tester, 'ACCESS');
    expect(find.text('friend@example.com'), findsWidgets);
    expect(find.textContaining('until 2096-'), findsOneWidget);
    await picture(tester, 'sharing-desktop');

    // Someone new: their key is kept, and it takes a fresh code.
    Future<void> shareWith(String name) async {
      client.answers['POST /api/users/lookup'] = {
        'userId': 9,
        'email': '$name@example.com',
        'publicKey': 'key of $name',
      };
      await tester.enterText(find.byType(TextField).first, '$name@example.com');
      await tester.pumpAndSettle();
      await press(tester, 'SHARE');
    }

    client.changeError = const RelayError(message: 'confirm first', stepUp: true);
    await shareWith('new');
    expect(find.text('Confirm it\'s you'), findsOneWidget);
    client.changeError = null;
    await tester.enterText(find.byType(TextField).last, '123456');
    await tester.tap(find.text('CONFIRM'));
    await tester.pumpAndSettle();
    expect(client.calls, containsAllInOrder(['trust new@example.com key of new', 'code 123456']));
    expect(kept.owners(client.relay())['new@example.com'], 'key of new');
    final given = client.shared['Living room PC']!.last;
    expect(given.id, startsWith('new '));
    expect((given.person, given.address), ('key of new', 'new@example.com'));
    expect(given.permissions, named('Can watch'));
    expect((given.from, given.until, given.once), (null, null, false));

    // Another key than the one first seen signs nothing, until it's checked.
    client.changes.clear();
    client.calls.clear();
    await tryKeeping(kept.ownerSeen(client.relay(), 'changed@example.com', 'the key before'));
    await shareWith('changed');
    expect(client.changes, isEmpty);
    expect(client.calls, isEmpty);
    expect(find.textContaining('F00D BEEF of the key before'), findsOneWidget);
    await press(tester, 'THEY CONFIRMED THE NEW ONE');
    expect(client.calls, ['trust changed@example.com key of changed']);
    await shareWith('changed');
    expect(client.shared['Living room PC']!.last.address, 'changed@example.com');

    // Starting later: not without saying when.
    await press(tester, 'Start later');
    await shareWith('new');
    expect(find.text('Choose the date and time.'), findsOneWidget);
    await press(tester, 'CHOOSE THE START');
    await picture(tester, 'date-desktop');
    await press(tester, 'OK');
    await picture(tester, 'time-desktop');
    await press(tester, 'OK');
    await press(tester, 'SHARE');
    // For the same person, it takes the place of the one before.
    expect(client.shared['Living room PC'], hasLength(4));
    final starts = client.shared['Living room PC']![2].from!;
    expect(DateTime.now().millisecondsSinceEpoch ~/ 1000 - starts, inInclusiveRange(0, 120));

    // A share is changed in the form, and keeps what isn't touched.
    await press(tester, 'CHANGE');
    expect(find.textContaining('CHANGE WHAT FRIEND@EXAMPLE.COM MAY DO'), findsOneWidget);
    client.answers['POST /api/users/lookup'] = {'email': 'friend@example.com', 'publicKey': 'key of friend'};
    await press(tester, 'Custom');
    await press(tester, 'Mouse and keyboard');
    await picture(tester, 'sharing-change-desktop');
    await press(tester, 'SAVE');
    final changed = client.shared['Living room PC']!.first;
    expect((changed.id, changed.until), ('share of friend', 4000000000));
    expect(changed.permissions, unorderedEquals([...named('Can watch'), 'screen.control']));
    await press(tester, '+1 H');
    expect(client.shared['Living room PC']!.first.until, 4000003600);

    // As an account of the computer's, by its name.
    await press(tester, 'CHANGE');
    final name = find.byWidgetPredicate(
      (one) => one is TextField && one.decoration?.hintText == r'Another: kim, or CORP\kim',
    );
    for (final (typed, problem) in [('root', findsOneWidget), ('web', findsNothing)]) {
      await tester.ensureVisible(name);
      await tester.enterText(name, typed);
      await press(tester, 'ADD');
      expect(find.textContaining('That\'s System'), problem);
    }
    Finder underWeb(String label) => find.descendant(
      of: find.ancestor(of: find.text('REMOVE WEB'), matching: find.byType(Column)).first,
      matching: find.text(label),
    );
    await tester.ensureVisible(underWeb('Terminal'));
    await tester.tap(underWeb('Terminal'));
    await tester.pumpAndSettle();
    await picture(tester, 'sharing-accounts-desktop');
    await press(tester, 'SAVE');
    expect(client.shared['Living room PC']!.first.permissions, contains('terminal.open@account:web'));
    expect(find.textContaining('(as web)'), findsOneWidget);

    await press(tester, 'REVOKE');
    expect(client.changes.last, 'share Living room PC by share of friend');
    await press(tester, 'CONFIRM');
    expect(client.changes.last, 'unshare share of friend');
    expect(find.text('friend@example.com'), findsNothing);
    await tester.pump(const Duration(seconds: 5));
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('sharing: the key first seen may come from a keyring unlocked late', (tester) async {
    final client = await open(tester, desktop, few);
    client.lists = [company()];
    final owners = {
      client.relay(): {'friend@example.com': 'the key before'},
    };
    kept = Kept(FakeVault(jsonEncode({'owners': owners})));
    client.answers['POST /api/users/lookup'] = {'userId': 9, 'email': 'friend@example.com', 'publicKey': 'a new key'};
    await press(tester, 'Living room PC');
    await tab(tester, 'ACCESS');
    await tester.enterText(find.byType(TextField).first, 'friend@example.com');
    await tester.pumpAndSettle();
    await press(tester, 'SHARE');
    expect(find.textContaining('F00D BEEF of the key before'), findsOneWidget);
    expect(client.calls, isNot(contains(startsWith('trust'))));
    expect(client.changes, isEmpty);
    await press(tester, 'NOT NOW');
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  const watching = AppEvent.watching(
    permissions: owners,
    shell: true,
    clipboard: false,
    pictures: false,
    files: false,
    metrics: true,
  );

  Map<String, Object?> sample(int at, double load) => {
    't': at * 1000,
    'cpu': load,
    'cores': [for (var core = 0; core < 16; core++) (load + core * 23) % 100],
    'mem_total': 32 * 1073741824,
    'mem_used': (11 + load / 20) * 1073741824,
    'commit_used': 18 * 1073741824,
    'commit_limit': 40 * 1073741824,
    'gpus': [
      {
        'name': 'Example GPU',
        'util': load / 2,
        'dedicated_used': 3 * 1073741824,
        'dedicated_total': 12 * 1073741824,
        'temp': 54,
      },
    ],
    'net_rx': load * 40000,
    'net_tx': load * 9000,
    'adapters': [
      {'name': 'Ethernet', 'rx': 1, 'tx': 1},
    ],
    'disk_read': load * 120000,
    'disk_write': load * 70000,
    'volumes': [
      {'name': 'C:', 'label': 'System', 'total': 512 * 1073741824, 'free': 60 * 1073741824},
      {'name': 'D:', 'label': '', 'total': 2048 * 1073741824, 'free': 1400 * 1073741824},
    ],
    'uptime': 273840,
    'processes': 214,
  };
  double load(int at) => 31 + 9 * sin(at / 37) + 5 * sin(at / 11) + 6 * sin(at * at * 1.0);

  Map<String, Object?> history(String range, int step, int count) {
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    final times = [for (var point = count; point > 0; point--) now - point * step];
    List<double> of(double by) => [for (final time in times) load(time ~/ step) * by];
    return {
      'range': range,
      'step': step,
      't': times,
      'cpu': of(1),
      'mem': [for (final time in times) (11 + load(time ~/ step) / 20) * 1073741824],
      'gpu': of(.5),
      'rx': of(40000),
      'tx': of(9000),
      'read': of(120000),
      'write': of(70000),
    };
  }

  void sendMetrics(FakeClient client, int op, Object data) =>
      client.events.add(AppEvent.metrics(op: op, data: jsonEncode(data)));

  void sendHealth(FakeClient client) {
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    sendMetrics(client, 17, {
      'hostname': 'living-room-pc',
      'os': 'Windows 11 Pro',
      'cpu': {'name': 'Example 8-Core Processor', 'cores': 8, 'threads': 16},
      'ranges': ['5m', '1h', '24h', '7d'],
    });
    sendMetrics(client, 19, history('5m', 1, 300));
    sendMetrics(client, 18, sample(now, load(now)));
  }

  for (final (name, size, platform) in [
    ('phone', phone, TargetPlatform.android),
    ('desktop', desktop, TargetPlatform.linux),
  ]) {
    testWidgets('every machine\'s numbers on a $name', (tester) async {
      final machines = [
        machine('Living room PC', watching: ['friend@example.com']),
        machine('Workstation'),
        machine('Studio', permissions: named('Can control')),
        machine('Workshop', permissions: named('Full control')),
        machine('Home server'),
        machine('Old laptop', online: false),
      ];
      final client = await open(tester, size, machines);
      expect(client.numbersWanted, isTrue);
      expect(find.text('Waiting for its numbers…'), findsNWidgets(4));
      expect(find.text('Its owner hasn\'t shared its numbers with you'), findsOneWidget);
      final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
      final busy = {'Living room PC': 1.0, 'Workstation': 1.9, 'Home server': .3};
      for (final (index, MapEntry(key: id, value: by)) in busy.entries.indexed) {
        void say(int op, Object data) =>
            client.events.add(AppEvent.numbers(machine: id, op: op, data: jsonEncode(data)));
        client.events.add(AppEvent.numbersReady(machine: id));
        final past = history('1h', 10, id == 'Workstation' ? 210 : 360);
        for (final column in ['cpu', 'rx', 'tx']) {
          past[column] = [
            for (final (at, value) in (past[column]! as List<double>).indexed)
              value * by * (1 + .5 * sin(at / (23 + 9 * index))),
          ];
        }
        say(19, past);
        say(18, {
          ...sample(now, load(now) * by),
          if (id == 'Home server')
            'volumes': [
              {'name': '/', 'label': '', 'total': 4096 * 1073741824, 'free': 180 * 1073741824},
            ],
        });
      }
      client.events.add(const AppEvent.noNumbers(machine: 'Workshop', reason: 'its settings keep analytics off'));
      await tester.pumpAndSettle(const Duration(milliseconds: 400));
      expect(client.numbersAsked, containsAllInOrder(['Living room PC 1', 'Living room PC 3 1h', 'Workstation 1']));
      if (size == desktop) expect(find.textContaining('Busiest: Workstation'), findsOneWidget);
      expect(find.text('No numbers: its settings keep analytics off'), findsOneWidget);
      await picture(tester, 'fleet-$name');

      await press(tester, '24 h');
      expect(client.numbersAsked.last, 'Home server 3 24h');
      await press(tester, '1 h');

      // One machine has its own page, and nobody looks at the others' then.
      await press(tester, 'Workstation');
      expect(client.numbersWanted, isFalse);
      if (size == phone) {
        await tester.binding.handlePopRoute();
      } else {
        await tester.tap(find.byTooltip('Machines'));
      }
      await tester.pumpAndSettle();
      expect(client.numbersWanted, isTrue);

      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      await tester.pump();
      expect(client.numbersWanted, isFalse);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pumpAndSettle();
      expect(client.numbersWanted, isTrue);

      client.events.add(const AppEvent.noNumbers(machine: 'Home server'));
      await tester.pumpAndSettle(const Duration(milliseconds: 400));
      expect(find.text('Update the relay to see its numbers here'), findsWidgets);
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('a machine\'s page: how it is, and its power, on a $name', (tester) async {
      final client = await open(tester, size, few);
      await press(tester, 'Living room PC');
      expect(find.text('POWER'), findsNothing);
      expect(find.text('Connecting…'), findsOneWidget);
      client.events.add(watching);
      client.events.add(const AppEvent.elevated(elevated: false));
      await tester.pumpAndSettle();
      expect(client.calls, containsAllInOrder(['look at Living room PC', 'metrics 1', 'metrics 4', 'metrics 3 1h']));
      sendMetrics(client, 17, {
        'hostname': 'living-room-pc',
        'os': 'Windows 11 Pro',
        'cpu': {'name': 'Example 8-Core Processor', 'cores': 8, 'threads': 16},
        'inventory': true,
      });
      final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
      sendMetrics(client, 19, history('1h', 10, 360));
      sendMetrics(client, 18, sample(now, load(now)));
      sendMetrics(client, 20, {
        'processes': [
          for (final (index, name) in ['editor', 'browser', 'player', 'game', 'mail', 'chat', 'notes'].indexed)
            {'pid': 100 + index, 'name': name, 'cpu': 20.0 - index, 'memory': (900 - 90 * index) * 1048576},
        ],
      });
      await tester.pumpAndSettle();
      expect(client.calls, contains('metrics 7'));
      expect(find.text('8 cores, 16 threads'), findsOneWidget);
      expect(find.text('chat'), findsOneWidget);
      expect(find.text('notes'), findsNothing);
      expect(find.text('ALL 7'), findsOneWidget);
      expect(find.text('Windows 11 Pro'), findsOneWidget);
      await picture(tester, 'machine-$name');

      // Asked for again while it's shown.
      client.calls.clear();
      await tester.pump(const Duration(seconds: 61));
      expect(client.calls.where((call) => call == 'metrics 4').length, greaterThan(10));
      expect(client.calls, contains('metrics 3 1h'));

      // What closes apps is asked twice, and all of it takes a fresh code.
      await press(tester, 'POWER');
      await tester.enterText(find.byType(TextField).last, '123456');
      await press(tester, 'CONFIRM');
      await press(tester, 'RESTART');
      expect(find.text('SEND CTRL+ALT+DEL'), findsNothing);
      await press(tester, 'RESTART');
      expect(client.calls, contains('power restart'));
      expect(find.textContaining('Restarting Living room PC.'), findsOneWidget);

      // Back from more of it is to the overview, then to the others.
      await press(tester, 'ALL 7');
      expect(find.textContaining('7 processes'), findsOneWidget);
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.text('Name on its network'), findsOneWidget);
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.text('Old laptop'), findsOneWidget);
      expect(client.calls.last, 'stop');
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('a machine\'s health on a $name', (tester) async {
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
      final client = await open(tester, size, few);
      await press(tester, 'Living room PC');
      await detail(tester, 'Analytics');
      expect(client.calls.last, 'look at Living room PC');
      client.events.add(watching);
      await tester.pumpAndSettle();
      expect(client.calls, containsAllInOrder(['metrics 1', 'metrics 3 5m']));
      expect(find.textContaining('first numbers'), findsOneWidget);
      sendHealth(client);
      await tester.pumpAndSettle();
      expect(find.text('3d 4h'), findsOneWidget);
      expect(find.textContaining('of 12.0 GB VRAM'), findsOneWidget);
      expect(find.text('54 °C'), findsWidgets);
      await picture(tester, 'analytics-$name');

      // The chart tells what was where it's touched.
      final chart = find.byType(TimeChart).first;
      await tester.ensureVisible(chart);
      await tester.pumpAndSettle();
      await tester.tapAt(tester.getCenter(chart));
      await tester.pumpAndSettle();
      expect(find.descendant(of: chart, matching: find.textContaining('%')), findsOneWidget);
      await picture(tester, 'chart-$name');

      // Further back, asked for again while it's shown.
      client.calls.clear();
      await press(tester, '24 h');
      expect(client.calls, ['metrics 3 24h']);
      sendMetrics(client, 19, history('24h', 60, 1440));
      await tester.pumpAndSettle();
      await tester.pump(const Duration(minutes: 1));
      expect(client.calls, ['metrics 3 24h', 'metrics 3 24h']);

      // Its own view ends before the screen's begins, and comes back after.
      client.calls.clear();
      await tester.dragFrom(tester.getCenter(find.byType(HawkApp)), const Offset(0, 5000));
      await tester.pumpAndSettle();
      await press(tester, 'CONNECT');
      expect(client.calls.where((call) => call == 'stop' || call.startsWith('watch')), [
        'stop',
        'watch Living room PC',
      ]);
      client.calls.clear();
      await tester.tap(find.byIcon(Icons.arrow_back).last);
      await tester.pumpAndSettle();
      expect(client.calls.where((call) => call == 'stop' || call.startsWith('look')), [
        'stop',
        'look at Living room PC',
      ]);
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('what\'s in a machine on a $name', (tester) async {
      final dialogs = localFiles = FakeLocalFiles();
      final client = await open(tester, size, few);
      await press(tester, 'Living room PC');
      await detail(tester, 'Hardware and programs');
      client.events.add(watching);
      await tester.pumpAndSettle();
      // It's asked once it said it can.
      expect(client.calls, contains('metrics 1'));
      expect(client.calls, isNot(contains('metrics 7')));
      sendMetrics(client, 17, {'hostname': 'living-room-pc', 'inventory': true});
      await tester.pumpAndSettle();
      expect(client.calls.last, 'metrics 7');
      Map<String, Object?> program(String name, String version, String about, int megabytes, {bool needed = false}) => {
        'name': name,
        'version': version,
        'about': about,
        'from': 'pacman',
        'size': megabytes * 1048576,
        'installed': 1798329600 - megabytes * 86400,
        if (needed) 'needed': true,
      };
      sendMetrics(client, 25, {
        'os': 'Arch Linux (Linux 7.3.10)',
        'arch': 'x86_64',
        'maker': 'Example',
        'model': 'Workstation 14',
        'board': '',
        'firmware': 'Example 1.24 08/12/2026',
        'cpu': {'name': 'Example 8-Core Processor', 'cores': 8, 'threads': 16},
        'memory': 32 * 1073741824,
        'graphics': ['Example GPU'],
        'disks': [
          {'model': 'Example NVMe', 'size': 1000204886016, 'kind': 'nvme'},
          {'model': '', 'size': 8001563222016, 'kind': 'hdd'},
        ],
        'programs': [
          program('blender', '5.1.2-1', '3D graphics creation suite', 812),
          program('firefox', '151.0-1', 'Fast, private and safe web browser', 281),
          program('git', '2.55.1-1', 'The fast distributed version control system', 31),
          program('krita', '6.0.1-1', 'Edit and paint images', 242),
          program('zlib', '1.3.2-1', 'Compression library', 1, needed: true),
        ],
        'more': 0,
      });
      await tester.pumpAndSettle();
      expect(find.text('BOARD'), findsNothing);
      expect(find.text('Disk, 7.3 TB Hard disk'), findsOneWidget);
      expect(find.text('4 programs'), findsOneWidget);
      await picture(tester, 'inventory-$name');

      double top(String program) => tester.getTopLeft(find.textContaining(program)).dy;
      expect(top('blender'), lessThan(top('firefox')));
      await press(tester, 'SIZE');
      expect(top('firefox'), lessThan(top('krita')));
      await press(tester, 'With the 1 that others need');
      expect(find.text('5 programs'), findsOneWidget);
      await tester.enterText(find.byType(TextField).last, 'library');
      await tester.pumpAndSettle();
      expect(find.text('1 of 5 programs'), findsOneWidget);
      await press(tester, 'SAVE AS CSV');
      expect(dialogs.saved, ['Living-room-PC-programs.csv']);
      expect(client.written.values.single, contains('zlib,1.3.2-1,Compression library,pacman,1048576,2026-12-26,yes'));

      // One that's older.
      sendMetrics(client, 17, {'hostname': 'living-room-pc'});
      await tester.pumpAndSettle();
      expect(find.textContaining('zlib'), findsOneWidget);
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('a machine\'s processes on a $name', (tester) async {
      final client = await open(tester, size, few);
      await press(tester, 'Living room PC');
      await detail(tester, 'Processes');
      client.events.add(watching);
      client.events.add(const AppEvent.elevated(elevated: false));
      await tester.pump();
      await tester.pump(const Duration(seconds: 2));
      expect(client.calls, contains('metrics 4'));
      expect(client.calls, isNot(contains('metrics 1')));
      const names = ['Editor.exe', 'browser.exe', 'System', 'player.exe', 'svchost.exe', 'explorer.exe', 'game.exe'];
      sendMetrics(client, 20, {
        't': 0,
        'processes': [
          for (final (index, name) in names.indexed)
            {
              'pid': name == 'System' ? 4 : 1200 + index * 8,
              'name': name,
              'user': index.isEven ? 'you' : 'SYSTEM',
              'cpu': (index * 5) % 13 + .4,
              'memory': (index * 377 % 900 + 40) * 1048576,
              'threads': 12 + index,
              'started': 1000 + index,
            },
        ],
      });
      await tester.pump();
      await tester.pump();
      expect(find.textContaining('7 processes'), findsOneWidget);
      double top(String name) => tester.getTopLeft(find.text(name)).dy;
      expect(top('game.exe'), greaterThan(top('browser.exe')), reason: 'by CPU');

      // Not without a code.
      await tester.tap(find.text('END').first);
      await tester.pump();
      expect(find.byType(HawkDialog), findsNothing);
      client.events.add(const AppEvent.elevated(elevated: true));
      await tester.pump();
      await tester.pump();
      expect(find.text('CONFIRM'), findsNothing);
      await tester.tap(find.text('NAME'));
      await tester.pump();
      expect(top('browser.exe'), lessThan(top('Editor.exe')));
      await picture(tester, 'processes-$name');
      await tester.enterText(find.byType(TextField), 'edit');
      await tester.pump();
      expect(find.textContaining('1 of 7 processes'), findsOneWidget);
      await tester.tap(find.text('END'));
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.text('End Editor.exe?'), findsOneWidget);
      await tester.tap(find.text('END PROCESS'));
      await tester.pump(const Duration(milliseconds: 400));
      expect(client.calls, contains('end 1200 1000'));
      client.events.add(const AppEvent.processEnded(pid: 1200, name: 'Editor.exe'));
      await tester.pump();
      await tester.pump();
      expect(find.text('Ended Editor.exe (PID 1200).'), findsOneWidget);
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('a machine\'s config on a $name', (tester) async {
      final client = await open(tester, size, few);
      client.answers['GET /api/recommended'] = {
        'settings': {'clipboard.mode': 'off', 'displays.shareable': 'primary', 'files.enabled': 'true'},
      };
      await press(tester, 'Living room PC');
      await tab(tester, 'SETTINGS');
      client.events.add(watching);
      client.events.add(const AppEvent.elevated(elevated: true));
      await tester.pump();
      await tester.pump();
      expect(client.calls.last, 'config');
      expect(find.text('Asking the machine…'), findsOneWidget);
      void answer({String version = 'v1', int days = 90, bool saved = false, String error = ''}) => client.events.add(
        AppEvent.config(
          config: jsonEncode({
            'version': version,
            'writable': true,
            'saved': saved,
            'error': error,
            'settings': [
              {
                'key': 'clipboard.mode',
                'type': 'choice',
                'description': 'Whether viewers share its clipboard.',
                'choices': ['off', 'pull', 'sync'],
                'apply': 'live',
                'locked': false,
                'value': 'pull',
                'default': 'pull',
              },
              {
                'key': 'metrics.history_days',
                'type': 'integer',
                'description': 'How long it keeps its history.',
                'min': 1,
                'max': 365,
                'unit': 'days',
                'apply': 'restart',
                'locked': false,
                'value': days,
                'default': 90,
              },
              {
                'key': 'shell.enabled',
                'type': 'boolean',
                'description': 'Whether it opens shells.',
                'apply': 'live',
                'locked': true,
                'value': true,
                'default': false,
              },
              {
                'key': 'files.enabled',
                'type': 'boolean',
                'description': 'Files, in and out.',
                'apply': 'live',
                'locked': false,
                'fleet': null,
                'refused': [true],
                'value': true,
                'default': false,
              },
              {
                'key': 'shell.system',
                'type': 'boolean',
                'description': 'Terminals as System too.',
                'apply': 'live',
                'locked': false,
                'fleet': null,
                'refused': [true],
                'value': false,
                'default': false,
              },
              {
                'key': 'displays.shareable',
                'type': 'choice',
                'description': 'Which screens can be watched.',
                'choices': ['all', 'primary'],
                'apply': 'live',
                'locked': false,
                'fleet': 'Paris',
                'refused': [],
                'value': 'all',
                'default': 'all',
              },
              {
                'key': 'audio.enabled',
                'type': 'boolean',
                'description': 'Its sound.',
                'apply': 'live',
                'locked': false,
                'fleet': 'Paris',
                'refused': [],
                'value': false,
                'default': true,
              },
            ],
          }),
        ),
      );
      answer();
      await tester.pumpAndSettle();
      Finder row(String label) => find.widgetWithText(SettingRow, label);
      Finder says(String label, String text) => find.descendant(of: row(label), matching: find.textContaining(text));
      // Who decides each, and where it allows more than Hawk and this relay
      // recommend.
      expect(says('Screens', 'Set by Paris'), findsOneWidget);
      expect(says('Sound', 'Set by Paris'), findsOneWidget);
      expect(says('Screens', 'recommends'), findsNothing, reason: 'its fleet decided that');
      expect(says('Terminals and scripts', 'Only someone at the machine can change it'), findsOneWidget);
      expect(says('Terminals as System', 'Only someone at the machine can turn it on'), findsOneWidget);
      expect(says('Files', 'Hawk recommends “Off”'), findsOneWidget);
      expect(says('Clipboard', 'Your relay recommends “Off”'), findsOneWidget);
      expect(find.byType(SaveBar), findsNothing);
      await picture(tester, 'few-settings-$name');
      await pick(tester, 'Terminals and scripts', 'Off');
      expect(find.byType(SaveBar), findsNothing, reason: 'locked');
      // What it's for fills them in, as far as it goes from here.
      await press(tester, 'Server');
      expect(
        find.text(
          'These can\'t be changed to fit it from here: Terminals as System, Screens. Each says below who can.',
        ),
        findsOneWidget,
      );
      expect(find.text('One change, not saved yet.'), findsOneWidget);
      await picture(tester, 'profile-$name');
      await press(tester, 'DISCARD');
      expect(find.textContaining('These can\'t be changed'), findsNothing);
      await pick(tester, 'Files', 'Off');
      expect(says('Files', 'From here you can\'t set it back to “On”.'), findsOneWidget);
      expect(find.text('One change, not saved yet.'), findsOneWidget);

      // What's drafted stays while the alerts show.
      await press(tester, 'CHANGE');
      expect(find.byType(SaveBar), findsNothing);
      await press(tester, '‹ SETTINGS');
      expect(find.text('One change, not saved yet.'), findsOneWidget);

      // The rest, by the config file's names.
      expect(find.text('history_days'), findsNothing);
      await press(tester, 'ADVANCED');
      final days = find.descendant(of: find.byType(MachineSettings), matching: find.byType(TextField)).last;
      Future<void> keep(String text) async {
        await tester.ensureVisible(days);
        await tester.enterText(days, text);
        await tester.pumpAndSettle();
      }

      await keep('400');
      expect(find.text('A whole number from 1 to 365.'), findsOneWidget);
      expect(find.text('One of them can\'t be saved as it is.'), findsOneWidget);
      final before = client.calls.length;
      await press(tester, 'SAVE');
      expect(client.calls.length, before);
      await keep('30');
      expect(find.text('2 changes, not saved yet.'), findsOneWidget);
      await picture(tester, 'config-$name');
      await press(tester, 'DISCARD');
      expect(find.byType(SaveBar), findsNothing);
      await pick(tester, 'Clipboard', 'Off');
      await press(tester, 'SAVE');
      expect(client.calls.last, 'config {"version":"v1","changes":{"clipboard.mode":"off"}}');
      answer(error: 'not now');
      await tester.pumpAndSettle();
      expect(find.text('not now'), findsOneWidget);
      await press(tester, 'DISCARD');

      // Saving asks for a code when the view isn't confirmed any more, and
      // waits until the relay says it is.
      client.events.add(const AppEvent.elevated(elevated: false));
      await tester.pumpAndSettle();
      await keep('30');
      await press(tester, 'SAVE');
      expect(find.byType(CodeDialog), findsOneWidget);
      await tester.enterText(find.descendant(of: find.byType(CodeDialog), matching: find.byType(TextField)), '123456');
      await tester.pumpAndSettle();
      await tester.tap(find.descendant(of: find.byType(CodeDialog), matching: find.text('CONFIRM')));
      await tester.pumpAndSettle();
      expect(client.calls.last, isNot(startsWith('config {')));
      client.events.add(const AppEvent.elevated(elevated: true));
      await tester.pumpAndSettle();
      expect(client.calls.last, 'config {"version":"v1","changes":{"metrics.history_days":30}}');
      // Refused, what was typed stays.
      answer(error: 'the file changed');
      await tester.pumpAndSettle();
      expect(find.text('the file changed'), findsOneWidget);
      expect(find.text('30'), findsOneWidget);
      await press(tester, 'SAVE');
      // It tells its config again right after it saved.
      answer(version: 'v2', days: 30, saved: true);
      answer(version: 'v2', days: 30);
      await tester.pumpAndSettle();
      expect(find.textContaining('Saved on the machine. What'), findsOneWidget);
      expect(find.text('CHANGED'), findsNothing);
      // One the machine never answers.
      await keep('31');
      expect(find.textContaining('Saved on the machine'), findsNothing);
      await press(tester, 'SAVE');
      await tester.pump(const Duration(seconds: 11));
      await tester.pump();
      expect(find.textContaining('No answer from the machine'), findsOneWidget);
    }, variant: TargetPlatformVariant.only(platform));
  }

  for (final (size, name, platform) in [
    (desktop, 'desktop', TargetPlatform.linux),
    (phone, 'phone', TargetPlatform.android),
  ]) {
    testWidgets('what a machine tells with no app open, on a $name', (tester) async {
      final client = await open(tester, size, few);
      client.answers['GET /api/alert-ways'] = {
        'ways': [
          {'id': 'a', 'kind': 'email', 'name': 'Email'},
          {'id': 'b', 'kind': 'ntfy', 'name': 'Phone', 'host': 'ntfy.sh'},
        ],
        'email': true,
      };
      final id = Uri.encodeComponent(few.first.id);
      client.answers['GET /api/machines/$id/offline-alert'] = {
        'enabled': false,
        'seconds': 300,
        'tell': ['gone'],
        'over': true,
      };
      await press(tester, few.first.name);
      await alertsOf(tester);
      expect(find.text('OFFLINE'), findsOneWidget);

      // The relay's half needs no machine.
      await press(tester, 'Offline for');
      await tester.tap(find.bySemanticsLabel('Offline: tell\nPhone'));
      await tester.pumpAndSettle();
      await press(tester, 'SAVE');
      expect(client.sent.last.$1, 'PUT /api/machines/$id/offline-alert');
      expect(client.sent.last.$2, {
        'enabled': true,
        'seconds': 300,
        'tell': ['b'],
        'over': true,
      });

      client.events.add(
        const AppEvent.watching(
          permissions: owners,
          shell: true,
          clipboard: true,
          pictures: true,
          files: true,
          metrics: true,
        ),
      );
      await tester.pump();
      await tester.pump();
      expect(client.calls.last, 'metrics 3 5m');
      void tell(int op, Object data) => client.events.add(AppEvent.metrics(op: op, data: jsonEncode(data)));
      tell(17, {'alerts': true});
      await tester.pump();
      await tester.pump();
      expect(client.calls.last, 'metrics 5');
      Map<String, Object?> rule(bool on, double limit, int seconds, List<String> tell) => {
        'enabled': on,
        'limit': limit,
        'seconds': seconds,
        'tell': tell,
      };
      final rules = {
        'cpu': rule(true, 90, 60, ['b']),
        'memory': rule(false, 90, 10, []),
        'disk': rule(true, 10, 0, ['a', 'gone']),
        'temperature': rule(false, 90, 10, []),
        'discreet': <String>[],
        'over': true,
      };
      final at = DateTime(2026, 7, 1, 9, 12).millisecondsSinceEpoch;
      tell(24, {
        'rules': rules,
        'log': [
          {'t': at, 'kind': 'disk', 'fired': true, 'message': '/ has 6% free (under 10%)'},
          {'t': at - 60000, 'kind': 'cpu', 'fired': false, 'message': 'CPU back under 90%'},
        ],
        'active': ['disk'],
      });
      await tester.pumpAndSettle();
      expect(find.text('/ has 6% free (under 10%)'), findsOneWidget);
      final last = tester.getTopLeft(find.text('/ has 6% free (under 10%)')).dy;
      expect(tester.getTopLeft(find.text('CPU back under 90%')).dy, greaterThan(last));
      await picture(tester, 'machine-alerts-$name');

      await tester.ensureVisible(find.bySemanticsLabel('CPU over: tell\nEmail'));
      await tester.tap(find.bySemanticsLabel('CPU over: tell\nEmail'));
      await tester.pumpAndSettle();
      await press(tester, 'SAVE ON THE MACHINE');
      final wanted = {
        ...rules,
        'cpu': rule(true, 90, 60, ['a', 'b']),
        'disk': rule(true, 10, 0, ['a']),
      };
      expect(client.calls.last, startsWith('alerts '));
      expect(jsonDecode(client.calls.last.substring(7)), wanted);
      tell(24, {'rules': wanted, 'log': <Object>[], 'active': <Object>[]});
      await tester.pumpAndSettle();
      expect(find.text('The machine has it.'), findsOneWidget);

      // It refuses, or it's older.
      await press(tester, 'SAVE ON THE MACHINE');
      tell(23, {'message': 'these alerts make no sense'});
      await tester.pumpAndSettle();
      expect(find.text('these alerts make no sense'), findsOneWidget);
      expect(find.text('SAVE ON THE MACHINE'), findsOneWidget);
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('ways to be told on a $name', (tester) async {
      sized(tester, size);
      final client = FakeClient();
      client.answers['GET /api/alert-ways'] = {
        'ways': [
          {'id': 'b', 'kind': 'ntfy', 'name': 'Phone', 'host': 'ntfy.sh', 'lastError': 'it answered 404 Not Found'},
        ],
        'email': false,
      };
      await tester.pumpWidget(
        HawkApp(
          home: Scaffold(
            body: SingleChildScrollView(child: AlertWaysSection(client: client)),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.textContaining('it answered 404 Not Found'), findsOneWidget);
      await picture(tester, 'alert-ways-$name');
      await press(tester, 'TEST');
      expect(client.sent.last, ('POST /api/alert-ways/b/test', null));
      expect(find.textContaining('Sent to Phone'), findsOneWidget);
      await tester.enterText(find.byType(TextField).last, 'https://ntfy.sh/my-topic');
      await press(tester, 'ADD');
      expect(client.sent.last.$1, 'POST /api/alert-ways');
      expect(client.sent.last.$2, {'kind': 'ntfy', 'name': 'ntfy', 'address': 'https://ntfy.sh/my-topic'});
      await press(tester, 'REMOVE');
      expect(client.sent.last, ('DELETE /api/alert-ways/b', null));
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('a number to text on a $name', (tester) async {
      sized(tester, size);
      final client = FakeClient();
      Map<String, Object?> number({required bool confirmed}) => {
        'ways': [
          {'id': 'n', 'kind': 'sms', 'name': 'Mobile', 'host': '…678', 'confirmed': confirmed},
        ],
        'email': false,
        'sms': true,
      };
      client.answers['GET /api/alert-ways'] = {'ways': <Object>[], 'email': false, 'sms': true};
      await tester.pumpWidget(
        HawkApp(
          home: Scaffold(
            body: SingleChildScrollView(child: AlertWaysSection(client: client)),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('ntfy').first);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Text message').last);
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField).last, '+33 6 12 34 56 78');
      client.answers['GET /api/alert-ways'] = number(confirmed: false);
      await press(tester, 'ADD');
      expect(client.sent.last.$2, {'kind': 'sms', 'name': 'Text message', 'address': '+33 6 12 34 56 78'});
      expect(find.textContaining('not confirmed yet'), findsOneWidget);
      expect(find.text('TEST'), findsNothing);
      await picture(tester, 'alert-number-$name');
      await tester.enterText(find.byType(TextField).first, '123456');
      client.answers['GET /api/alert-ways'] = number(confirmed: true);
      await press(tester, 'CONFIRM');
      expect(client.sent.last.$1, 'POST /api/alert-ways/n/confirm');
      expect(client.sent.last.$2, {'code': '123456'});
      expect(find.text('CONFIRM'), findsNothing);
      expect(find.text('TEST'), findsOneWidget);
    }, variant: TargetPlatformVariant.only(platform));

    testWidgets('a warning: set, fired, and cleared', (tester) async {
      const watching = AppEvent.watching(
        permissions: owners,
        shell: true,
        clipboard: true,
        pictures: true,
        files: true,
        metrics: true,
      );
      final client = await open(tester, size, few);
      Future<void> seconds(int count, {double? cpu}) async {
        for (var second = 0; second < count; second++) {
          if (cpu != null) client.events.add(AppEvent.metrics(op: 18, data: '{"t":1000,"cpu":$cpu}'));
          await tester.pump(const Duration(seconds: 1));
        }
      }

      await press(tester, 'Living room PC');
      await detail(tester, 'Processes');
      client.events.add(watching);
      await tester.pumpAndSettle();
      expect(client.calls, isNot(contains('metrics 1')));

      // An older relay has only this app's own.
      client.answers['GET /api/alert-ways'] = const RelayError(message: 'not found', stepUp: false);
      await alertsOf(tester);
      expect(find.textContaining('This server can\'t pass alerts on'), findsOneWidget);
      await press(tester, 'SET UP');
      await press(tester, 'CPU over');
      await tester.enterText(find.widgetWithText(TextField, '60'), '5');
      await press(tester, 'Offline for');
      await picture(tester, 'alerts-$name');
      await press(tester, 'SAVE');
      // The numbers come for the rule now, whatever the tab.
      await tab(tester, 'OVERVIEW');
      expect(client.calls, allOf(contains('metrics 1'), isNot(contains('metrics 2'))));
      expect(kept.alerts('Living room PC').toJson()['cpu'], {'on': true, 'limit': 90, 'seconds': 5});

      await seconds(4, cpu: 97);
      expect(find.textContaining('CPU over 90%'), findsNothing);
      await seconds(3, cpu: 97);
      expect(find.text('CPU over 90% for 5 s (now 97%)'), findsOneWidget);
      expect(find.text('ALERT: CPU'), findsOneWidget);
      await picture(tester, 'alert-$name');
      await tester.tap(find.byTooltip('Dismiss'));
      await tester.pump();
      expect(find.text('CPU over 90% for 5 s (now 97%)'), findsNothing);
      await seconds(12, cpu: 20);
      expect(find.text('CPU back under 90%'), findsOneWidget);
      expect(find.text('ALERT: CPU'), findsNothing);
      // It goes by itself.
      await seconds(13);
      expect(find.text('CPU back under 90%'), findsNothing);

      // Over the screen too, which asks for the numbers itself.
      client.calls.clear();
      await tester.tap(find.text('CONNECT'));
      await tester.pumpAndSettle();
      client.events.add(watching);
      await seconds(8, cpu: 97);
      expect(client.calls, contains('metrics 1'));
      expect(find.text('CPU over 90% for 5 s (now 97%)'), findsOneWidget);
      // Nothing is claimed of a machine nobody hears from.
      await seconds(20);
      expect(find.textContaining('CPU'), findsNothing);
    }, variant: TargetPlatformVariant.only(platform));
  }

  testWidgets('a machine that stays offline is worth a warning, unless it\'s the relay that\'s gone', (tester) async {
    kept.setAlerts('Studio', const Rules({AlertKind.offline: (on: true, limit: 30, seconds: 60)}));
    final client = await open(tester, desktop, few);
    client.events.add(const AppEvent.reconnecting(reason: 'gone'));
    await tester.pump(const Duration(minutes: 2));
    expect(find.text('Offline for 30 s'), findsNothing);
    client.show([machine('Studio', permissions: named('Can control'), online: false)]);
    await tester.pump(const Duration(seconds: 20));
    expect(find.text('Offline for 30 s'), findsNothing);
    await tester.pump(const Duration(seconds: 15));
    expect(find.text('Offline for 30 s'), findsOneWidget);
    await tester.tap(find.text('Offline for 30 s'));
    await tester.pumpAndSettle();
    expect(find.text('ALERT: OFFLINE'), findsOneWidget);
    // Gone with the machines, once signed out.
    client.events.add(const AppEvent.signedOut(reason: 'Signed out elsewhere.', over: true));
    await tester.pumpAndSettle();
    expect(find.text('Signed out elsewhere.'), findsOneWidget);
  });

  testWidgets('a phone told with the app closed', (tester) async {
    sized(tester, phone);
    final messenger = tester.binding.defaultBinaryMessenger;
    final asked = <(String, Object?)>[];
    String? way;
    var allowed = false;
    messenger.setMockMethodCallHandler(const MethodChannel('hawk/notifications'), (_) async => allowed);
    messenger.setMockMethodCallHandler(const MethodChannel('hawk/phone-alerts'), (call) async {
      if (call.method == 'state') return {'phone': 'Google Pixel 9', 'way': way, 'unlimited': false};
      asked.add((call.method, call.arguments));
      return null;
    });
    final client = FakeClient();
    client.answers['GET /api/alert-ways'] = {'ways': <Object>[], 'email': false, 'app': true};
    client.answers['POST /api/alert-ways'] = {'id': 'p', 'confirmed': true, 'token': 'secret'};
    await tester.pumpWidget(
      HawkApp(
        home: Scaffold(
          body: SingleChildScrollView(child: AlertWaysSection(client: client)),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await press(tester, 'TELL THIS PHONE');
    expect(find.textContaining('blocked for Hawk'), findsOneWidget);
    expect(client.sent, isEmpty);
    allowed = true;
    way = 'p';
    client.answers['GET /api/alert-ways'] = {
      'ways': [
        {'id': 'p', 'kind': 'app', 'name': 'Google Pixel 9'},
        {'id': 'q', 'kind': 'app', 'name': 'Tablet'},
      ],
      'email': false,
      'app': true,
    };
    await press(tester, 'TELL THIS PHONE');
    expect(client.sent.last.$1, 'POST /api/alert-ways');
    expect(client.sent.last.$2, {'kind': 'app', 'name': 'Google Pixel 9'});
    final (method, config) = asked.single;
    expect(method, 'start');
    expect(jsonDecode(config! as String), {
      'way': 'p',
      'relay': 'https://relay.example.com',
      'pin': null,
      'token': 'secret',
    });
    expect(find.textContaining('this phone'), findsOneWidget);
    expect(find.text('TELL THIS PHONE'), findsNothing);
    await picture(tester, 'alert-phone');
    await press(tester, 'ALLOW IT');
    expect(asked.last.$1, 'unlimit');
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a notification that starts the app opens its machine', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/notifications'),
      (call) async => call.method == 'opened' ? 'Studio' : null,
    );
    await open(tester, phone, few);
    await tester.pumpAndSettle();
    expect(find.text('Old laptop'), findsNothing);
    expect(find.text('Studio'), findsWidgets);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a warning as the system\'s notification', (tester) async {
    const channel = MethodChannel('hawk/notifications');
    final messenger = tester.binding.defaultBinaryMessenger;
    final shown = <Object?>[];
    var allowed = false;
    messenger.setMockMethodCallHandler(channel, (call) async {
      if (call.method == 'allow') return allowed;
      shown.add(call.arguments);
      return null;
    });
    kept.setAlerts('Old laptop', const Rules({AlertKind.offline: (on: true, limit: 30, seconds: 60)}));
    kept.setAlerts('Studio', const Rules({AlertKind.offline: (on: true, limit: 60, seconds: 60)}));
    final client = await open(tester, desktop, few);
    await press(tester, 'Studio');
    await press(tester, 'ALERTS'); // On the overview, for one of someone else's.
    const box = 'Also as this device\'s notifications';
    await press(tester, box);
    expect(find.textContaining('blocked for Hawk'), findsOneWidget);
    expect(kept.notifies, isFalse);
    allowed = true;
    await press(tester, box);
    expect(find.textContaining('blocked for Hawk'), findsNothing);
    expect(kept.notifies, isTrue);
    await press(tester, 'CANCEL');
    await tester.pump(const Duration(seconds: 32));
    await tester.pump();
    expect(shown, [
      {'tag': 'Old laptop offline', 'title': 'Old laptop: Offline', 'body': 'Offline for 30 s', 'open': 'Old laptop'},
    ]);

    Future<void> pressed() async {
      final call = channel.codec.encodeMethodCall(const MethodCall('pressed', 'Old laptop'));
      await messenger.handlePlatformMessage(channel.name, call, null);
      await tester.pumpAndSettle();
    }

    await pressed();
    expect(find.text('Last seen'), findsOneWidget);
    // Back online isn't worth one.
    client.show([machine('Old laptop'), ...few.take(3)]);
    await tester.pump(const Duration(seconds: 12));
    expect(find.text('Back online'), findsOneWidget);
    expect(shown, hasLength(1));
    // Nor is a view left for it.
    await press(tester, 'MACHINES');
    await press(tester, 'Studio');
    await press(tester, 'CONNECT');
    client.calls.clear();
    await pressed();
    expect(client.calls, isNot(contains('stop')));
    kept.signedOut(byThem: true).ignore();
    expect(kept.notifies, isFalse);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('an update waits for its owner', (tester) async {
    final client = await open(tester, phone, [machine('Living room PC', update: '1.1.0'), machine('linux-box')]);
    await press(tester, 'Living room PC');
    await picture(tester, 'update-phone');
    await press(tester, 'UPDATE TO 1.1.0');
    expect(client.calls, contains('update Living room PC'));
    await press(tester, 'INSTALLING…');
    expect(client.calls.where((call) => call.startsWith('update')), hasLength(1));
    client.show([machine('Living room PC')]);
    await tester.pumpAndSettle();
    expect(find.text('INSTALLING…'), findsNothing);
  });

  testWidgets('a share for one visit isn\'t used up by looking at the tab', (tester) async {
    final client = await open(tester, desktop, [
      machine('Studio', permissions: [...named('Can control'), ...named('Health only')], singleView: true),
    ]);
    await press(tester, 'Studio');
    expect(find.textContaining('for one visit'), findsOneWidget);
    await detail(tester, 'Analytics');
    expect(client.calls, isEmpty);
    await press(tester, 'CONNECT');
    client.calls.clear();
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('the tabs of a machine fit a phone', (tester) async {
    final client = await open(tester, phone, [machine('Living room PC')]);
    client.shared['Living room PC'] = [share('friend', until: 4000000000)];
    client.answers['GET /api/audit'] = {
      'events': [
        {
          'id': 2,
          'at': DateTime.now().millisecondsSinceEpoch ~/ 1000 - 7300,
          'kind': 'view_ended',
          'userEmail': 'friend@example.com',
          'ip': '192.0.2.1',
          'details': {'seconds': 192, 'filesDown': 2048},
        },
        {
          'id': 1,
          'at': 1766600000,
          'kind': 'sign_in_failed',
          'details': {'reason': 'wrong password'},
        },
      ],
      'next': null,
    };
    await press(tester, 'Living room PC');
    await tab(tester, 'ACTIVITY');
    expect(find.textContaining('3m 12s · files ↓ 2.0 KB'), findsOneWidget);
    expect(find.text('2h ago'), findsOneWidget);
    expect(find.textContaining('unknown account'), findsOneWidget);
    await picture(tester, 'activity-phone');
    await alertsOf(tester);
    await tab(tester, 'ACCESS');
    await picture(tester, 'sharing-phone');

    await tab(tester, 'SETTINGS');
    await picture(tester, 'settings-phone');
    const path = '/api/machines/Living%20room%20PC';
    expect(find.text('F00D BEEF of key of Living room PC'), findsOneWidget);
    await tester.enterText(find.byType(TextField), 'Study');
    await tester.pumpAndSettle();
    await press(tester, 'RENAME');
    expectSent(client, ('PATCH $path', {'name': 'Study'}));
    client.changeError = const RelayError(message: 'not now', stepUp: false);
    await press(tester, 'REMOVE');
    expect(client.sent.last.$1, 'PATCH $path');
    await press(tester, 'CONFIRM REMOVAL');
    expect(find.text('not now'), findsOneWidget);
    client.changeError = null;
    await press(tester, 'REMOVE');
    await press(tester, 'CONFIRM REMOVAL');
    expect(client.changes, ['remove Living room PC']);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('files, both ways', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    final dialogs = localFiles = FakeLocalFiles();
    final client = await open(tester, phone, few);
    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    client.events.add(
      const AppEvent.watching(
        permissions: owners,
        shell: true,
        clipboard: true,
        pictures: true,
        files: true,
        metrics: true,
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.bySemanticsLabel('More').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Files'));
    await tester.pumpAndSettle();
    expect(find.textContaining('needs a fresh code'), findsOneWidget);
    client.events.add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    client.calls.clear();

    Future<void> press(String button) async {
      await tester.tap(find.text(button.toUpperCase()).first);
      await tester.pumpAndSettle();
    }

    Transfer transfer(
      String name,
      TransferState state, {
      bool up = false,
      int moved = 0,
      String? message,
      bool retryable = true,
      String? savedAs,
    }) => Transfer(
      id: 'id of $name',
      up: up,
      name: name,
      account: up ? 'user' : 'account:web',
      size: 3 * 1024 * 1024,
      moved: moved,
      state: state,
      message: message,
      retryable: retryable,
      savedAs: savedAs,
    );
    const remote = [
      RemoteFile(name: 'holiday.zip', size: 734003200, modified: 1766600000),
      RemoteFile(name: r'..\evil/notes.txt', size: 900, modified: 1766500000),
    ];
    Future<void> show(List<Transfer> transfers, {List<RemoteFile> there = remote}) async {
      client.events.add(
        AppEvent.files(
          files: FilesNow(
            account: 'user',
            accounts: const [
              OfferedAccount(id: 'user', name: r'PC\you'),
              OfferedAccount(id: 'account:web', name: 'web'),
            ],
            dir: r'C:\Users\you\Downloads\Hawk',
            remote: there,
            transfers: transfers,
            places: false,
          ),
        ),
      );
      await tester.pumpAndSettle();
    }

    await show(const []);
    expect(find.textContaining('700.0 MB'), findsOneWidget);
    await press('Refresh');
    await tester.tap(find.text(r'Signed-in user (PC\you)').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('web').last);
    await tester.pumpAndSettle();
    expect(client.calls.removeLast(), 'files of account:web');
    dialogs.chosen = ['photo.jpg', 'broken', 'report.pdf'];
    await press('Send files');
    expect(client.calls, ['list files', 'upload photo.jpg', 'upload report.pdf']);
    expect(find.textContaining('broken: it can\'t be read'), findsOneWidget);
    client.calls.clear();

    // The name suggested for it never leads to another folder.
    await press('Download');
    await tester.tap(find.text('DOWNLOAD').last);
    await tester.pumpAndSettle();
    dialogs.calledOff = true;
    await press('Download');
    expect(client.calls, ['download holiday.zip', r'download ..\evil/notes.txt']);
    expect(dialogs.saved, ['holiday.zip', 'notes.txt']);
    client.calls.clear();

    await show(
      [
        transfer('holiday.zip', TransferState.moving, moved: 1024 * 1024),
        transfer('photo.jpg', TransferState.done, up: true, savedAs: 'photo (1).jpg'),
        transfer('report.pdf', TransferState.failed, up: true, message: 'the disk is full'),
      ],
      there: const [
        RemoteFile(name: 'holiday.zip', size: 3 * 1024 * 1024, modified: 1766600000),
        RemoteFile(name: 'photo (1).jpg', size: 3 * 1024 * 1024, modified: 1766610000),
      ],
    );
    await tester.pumpAndSettle(const Duration(seconds: 5));
    expect(find.textContaining('33%'), findsOneWidget);
    expect(find.textContaining('Saved as photo (1).jpg'), findsOneWidget);
    expect(find.textContaining('the disk is full'), findsOneWidget);
    await picture(tester, 'files');
    await press('Cancel');
    await press('Retry');
    await press('Dismiss');
    expect(client.calls, ['cancel id of holiday.zip', 'retry id of report.pdf', 'dismiss id of photo.jpg']);

    // What was made for it goes once it's cancelled, not once it's done.
    await show([
      transfer('holiday.zip', TransferState.cancelled),
      transfer(r'..\evil/notes.txt', TransferState.moving),
    ]);
    expect(dialogs.discarded, ['holiday.zip']);

    // Coming back to it shows what's new in the folder.
    client.calls.clear();
    await tester.tap(find.bySemanticsLabel('Terminal').first);
    await tester.pumpAndSettle();
    await tester.tap(find.bySemanticsLabel('Files').first);
    await tester.pumpAndSettle();
    expect(client.calls, contains('list files'));

    // The view drops: nothing more can be asked for, and what's there stays.
    client.events.add(const AppEvent.reconnecting(reason: 'gone'));
    await tester.pumpAndSettle();
    client.calls.clear();
    await press('Send files');
    expect(client.calls, isEmpty);
    expect(find.textContaining('holiday.zip'), findsWidgets);

    // Leaving gives up on what isn't finished.
    await tester.tap(find.bySemanticsLabel('Disconnect').first);
    await tester.pumpAndSettle();
    expect(dialogs.discarded, ['holiday.zip', 'notes.txt']);
  }, variant: both);

  testWidgets('files dropped on the view', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('hawk/video'),
      (call) async => call.method == 'texture' ? 1 : null,
    );
    // As the plugin says it (desktop_drop's channel.dart).
    Future<void> tell(String method, [Object? arguments]) async {
      await tester.binding.defaultBinaryMessenger.handlePlatformMessage(
        'desktop_drop',
        const StandardMethodCodec().encodeMethodCall(MethodCall(method, arguments)),
        (_) {},
      );
      await tester.pumpAndSettle();
    }

    Future<void> drop(List<String> names) async {
      await tell('updated', [300.0, 300.0]);
      expect(find.text('Drop to send to Living room PC'), findsOneWidget);
      if (names.length == 1) await picture(tester, 'drop');
      await tell('exited');
      await tell('performOperation_linux', [
        [for (final name in names) 'file:///home/you/$name'].join('\r\n'),
        [300.0, 300.0],
      ]);
      expect(find.text('Drop to send to Living room PC'), findsNothing);
    }

    final client = await open(tester, desktop, few);
    await tester.tap(find.text('Living room PC').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    client.calls.clear();
    await drop(['early.txt']);
    expect(find.text('The machine isn\'t connected right now.'), findsOneWidget);
    client.events.add(
      const AppEvent.watching(
        permissions: owners,
        shell: true,
        clipboard: true,
        pictures: true,
        files: true,
        metrics: true,
      ),
    );
    await tester.pumpAndSettle(const Duration(seconds: 5));

    // It takes a code first.
    await drop(['photo.jpg']);
    expect(find.textContaining('needs a fresh code'), findsOneWidget);
    expect(client.calls.where((call) => call.startsWith('upload')), isEmpty);
    client.events.add(const AppEvent.elevated(elevated: true));
    // They came up beside the screen.
    await tester.tap(find.byTooltip('Files'));
    await tester.pumpAndSettle(const Duration(seconds: 5));

    // The screen stays, and what couldn't be sent is said.
    await drop(['a%20photo.jpg']);
    expect(find.text('Sending a photo.jpg to the drop folder: see Files.'), findsOneWidget);
    await tester.pumpAndSettle(const Duration(seconds: 5));
    await drop(['one', 'broken', 'two']);
    expect(find.textContaining('broken: it can\'t be read'), findsOneWidget);
    expect(client.calls.where((call) => call.startsWith('upload')), [
      'upload a photo.jpg to user',
      'upload one to user',
      'upload two to user',
    ]);
    await tester.pumpAndSettle(const Duration(seconds: 5));

    // A machine that can takes them where they're let go: its pointer goes along,
    // and the picture stays clear.
    Future<void> now(Placed? placed) async {
      final transfer = Transfer(
        id: 'id of two',
        up: true,
        name: 'two',
        account: 'user',
        size: 1,
        moved: 1,
        state: TransferState.done,
        retryable: true,
        placed: placed,
      );
      client.events.add(
        AppEvent.files(
          files: FilesNow(account: 'user', accounts: const [], remote: const [], transfers: [transfer], places: true),
        ),
      );
      await tester.pumpAndSettle();
    }

    await now(const Placed.waiting());
    client.calls.clear();
    // The middle of the picture, under the bar.
    await tell('updated', [640.0, 417.0]);
    expect(find.textContaining('Drop to send'), findsNothing);
    await tell('exited');
    await tell('performOperation_linux', [
      'file:///home/you/one\r\nfile:///home/you/two',
      [640.0, 417.0],
    ]);
    expect(client.pointer, (0.5, 0.5));
    expect(client.calls, ['upload one to user', 'upload two to user', 'place id of one, id of two at 0.50 0.50']);
    expect(find.text('Sending 2 items there.'), findsOneWidget);
    await tester.pumpAndSettle(const Duration(seconds: 5));

    // It's said once that they couldn't, and not that they could.
    await now(const Placed.there());
    expect(find.byType(SnackBar), findsNothing);
    for (var i = 0; i < 2; i++) {
      await now(const Placed.not('something else is there now'));
      expect(find.textContaining('drop folder instead: something else'), i == 0 ? findsOneWidget : findsNothing);
      await tester.pumpAndSettle(const Duration(seconds: 5));
    }

    // The bar isn't the machine's screen.
    client.calls.clear();
    await tell('performOperation_linux', [
      'file:///home/you/one',
      [640.0, 10.0],
    ]);
    expect(client.calls, ['upload one to user']);
  }, variant: const TargetPlatformVariant({TargetPlatform.linux}));

  void say(FakeClient client, int op, Map<String, Object?> header, [String data = '']) =>
      client.events.add(AppEvent.shell(op: op, header: jsonEncode(header), data: utf8.encode(data)));

  /// Its terminal, open and confirmed, with two shells to choose from.
  Future<(FakeClient, String)> openTerminal(WidgetTester tester, Size size, String name) async {
    final client = await open(tester, size, few);
    await tester.tap(find.text(name).first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('TERMINAL'));
    await tester.pumpAndSettle();
    client.events
      ..add(const AppEvent.elevated(elevated: false))
      ..add(
        const AppEvent.watching(
          permissions: owners,
          shell: true,
          clipboard: true,
          pictures: true,
          files: true,
          metrics: true,
        ),
      );
    await tester.pumpAndSettle();
    expect(client.shell, isEmpty);
    await tester.tap(find.text('CONFIRM'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, '123456');
    await tester.tap(find.text('CONFIRM').last);
    await tester.pumpAndSettle();
    expect(client.calls.last, 'code 123456');
    client.events.add(const AppEvent.elevated(elevated: true));
    // Not pumpAndSettle: a cursor blinks from here on.
    await tester.pump();
    const offer = {
      'accounts': [
        {'id': 'user', 'name': 'you'},
        {'id': 'account:web', 'name': 'web'},
        {'id': 'system', 'name': 'root'},
      ],
      'shells': [
        {
          'id': 'bash',
          'name': 'bash',
          'accounts': ['user'],
          'bits': <int>[],
        },
        {
          'id': 'fish',
          'name': 'fish',
          'accounts': ['user', 'account:web', 'system'],
          'bits': <int>[],
        },
      ],
      'keep_minutes': 480,
    };
    say(client, ShellOp.choices, {'id': 'list'}, jsonEncode(offer));
    await tester.pump();
    await tester.pump();
    final shell = client.shell.firstWhere((message) => message.$1 == ShellOp.open).$2['id']! as String;
    say(client, ShellOp.opened, {'id': shell});
    say(client, ShellOp.output, {'id': shell, 'offset': 0}, '\x1b[1;32myou@example\x1b[0m:\x1b[1;34m~\x1b[0m\$ ');
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    return (client, shell);
  }

  testWidgets('a terminal alone has nothing captured until its screen is asked for', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
    final client = await open(tester, desktop, [machine('Living room PC')]);
    await press(tester, 'Living room PC');
    await press(tester, 'TERMINAL');
    expect(client.calls.where((call) => call.contains('screen')), ['watch Living room PC without its screen']);
    client.calls.clear();
    for (final pane in ['Screen', 'Terminal', 'Screen']) {
      await tester.tap(find.byTooltip(pane));
      await tester.pumpAndSettle();
    }
    expect(client.calls, ['show the screen of Living room PC']);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('a screen that never comes is explained', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
    final client = await open(tester, desktop, [machine('Living room PC')]);
    await press(tester, 'Living room PC');
    await press(tester, 'CONNECT');
    client.events.add(
      const AppEvent.watching(
        permissions: owners,
        shell: true,
        clipboard: true,
        pictures: true,
        files: true,
        metrics: true,
      ),
    );
    await tester.pumpAndSettle();
    final late = find.textContaining('still hasn\'t sent a picture');
    await tester.pump(const Duration(seconds: 9));
    expect(late, findsNothing);
    await tester.pump(const Duration(seconds: 2));
    expect(late, findsOneWidget);
    const stats = Stats(received: 60, shown: 60, kbps: 8200, decodeMs: 1.2, roundTripMs: 24);
    client.events.add(const AppEvent.stats(stats: stats));
    await tester.pump();
    await tester.pump();
    expect(late, findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('beside the screen: a terminal, then its health', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
    final client = await open(tester, desktop, few);
    await press(tester, 'Living room PC');
    await press(tester, 'CONNECT');
    client.events
      ..add(watching)
      ..add(const AppEvent.elevated(elevated: true))
      ..add(const AppEvent.stats(stats: Stats(received: 60, shown: 60, kbps: 8200, decodeMs: 1.2, roundTripMs: 24)));
    await tester.pumpAndSettle();
    client.calls.clear();

    Future<void> toggle(String pane) async {
      await tester.tap(find.byTooltip(pane));
      await tester.pump();
      await tester.pump(const Duration(seconds: 1));
    }

    await toggle('Terminal');
    expect(find.byType(Texture), findsOneWidget);
    expect(find.byType(TerminalPane), findsOneWidget);
    await picture(tester, 'beside-terminal-desktop');

    // The line between them is dragged.
    final before = tester.getSize(find.byType(TerminalPane)).width;
    await tester.drag(find.byKey(const ValueKey('divider')), const Offset(-200, 0), touchSlopX: 0);
    await tester.pump();
    expect(tester.getSize(find.byType(TerminalPane)).width, closeTo(before + 200, 2));
    kept.beside = 0.42;

    // Over the view that's there.
    await toggle('Analytics');
    sendHealth(client);
    await tester.pump(const Duration(seconds: 1));
    expect(find.byType(Texture), findsOneWidget);
    expect(find.byType(TerminalPane), findsNothing);
    expect(find.text('3d 4h'), findsOneWidget);
    await picture(tester, 'beside-analytics-desktop');
    await toggle('Analytics');
    expect(client.calls.where((call) => !call.startsWith('metrics')), isEmpty);
    expect(client.calls.where((call) => call.startsWith('metrics')).first, 'metrics 1');
    expect(client.calls.last, 'metrics 2');

    // The last thing on show stays.
    await toggle('Screen');
    expect(find.byType(Texture), findsOneWidget);
    await toggle('Files');
    client.calls.clear();
    await toggle('Screen');
    expect(find.byType(Texture), findsNothing);
    expect(client.calls, ['hide the screen of Living room PC']);
    await toggle('Screen');
    expect(find.byType(Texture), findsOneWidget);
    expect(client.calls.last, 'show the screen of Living room PC');
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('one at a time on a phone, with nothing captured unseen', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(const MethodChannel('hawk/video'), (_) async => 1);
    final client = await open(tester, phone, few);
    await press(tester, 'Living room PC');
    await press(tester, 'CONNECT');
    client.events
      ..add(watching)
      ..add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    client.calls.clear();

    await tester.tap(find.bySemanticsLabel('More').first);
    await tester.pumpAndSettle();
    await picture(tester, 'session-more-phone');
    await tester.tap(find.text('Analytics'));
    await tester.pumpAndSettle();
    sendHealth(client);
    await tester.pumpAndSettle();
    expect(find.byType(Texture), findsNothing);
    expect(find.text('3d 4h'), findsOneWidget);
    expect(client.calls.first, 'hide the screen of Living room PC');
    await picture(tester, 'session-analytics-phone');

    client.calls.clear();
    await tester.tap(find.byTooltip('Screen'));
    await tester.pumpAndSettle();
    expect(find.byType(Texture), findsOneWidget);
    expect(client.calls, containsAll(['show the screen of Living room PC', 'metrics 2']));
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a terminal on a phone, with the keys it lacks', (tester) async {
    final (client, _) = await openTerminal(tester, phone, 'linux-box');
    expect(client.calls.first, 'watch linux-box without its screen');
    expect(find.text('bash 1'), findsOneWidget);
    // It said how big it really is.
    final size = client.shell.lastWhere((message) => message.$1 == ShellOp.resize).$2;
    expect(size['cols'], inInclusiveRange(40, 60));
    await picture(tester, 'terminal-phone');

    client.shell.clear();
    await tester.tap(find.text('Ctrl'));
    await tester.pump();
    await tester.tap(find.bySemanticsLabel('Up'));
    await tester.pump(const Duration(milliseconds: 100));
    expect(client.shell.single.$3, '\x1b[1;5A');

    client.events.add(const AppEvent.reconnecting(reason: 'gone'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text('bash 1 (reconnecting)'), findsOneWidget);
    await picture(tester, 'terminal-dropped-phone');
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('a terminal on a desktop: typing, and another shell', (tester) async {
    final (client, shell) = await openTerminal(tester, desktop, 'linux-box');
    client.shell.clear();
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
    expect(client.shell.single.$3, '\x1b[A');
    say(client, ShellOp.exited, {'id': shell, 'code': 3});
    await tester.pump();
    await tester.pump();
    expect(find.text('The shell exited with code 3.'), findsOneWidget);

    await tester.tap(find.bySemanticsLabel('New shell').first);
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    await tester.tap(find.text('fish'));
    await tester.pump();
    await tester.tap(find.text('root'));
    await tester.pump();
    expect(find.textContaining('root has full control of this machine'), findsOneWidget);
    await picture(tester, 'new-shell-desktop');
    client.shell.clear();
    await tester.tap(find.text('OPEN'));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    final (op, header, _) = client.shell.first;
    expect((op, header['shell'], header['account']), (ShellOp.open, 'fish', 'system'));
    await picture(tester, 'terminal-desktop');
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  for (final (name, size) in const [('phone', phone), ('desktop', desktop)]) {
    testWidgets('an account is signed in to with its password, on a $name', (tester) async {
      const permissions = ['terminal.open@password', 'files.see@password', 'files.get@password', 'files.send@password'];
      final client = await open(tester, size, [machine('web-01', permissions: permissions)]);
      if (find.text('TERMINAL').evaluate().isEmpty) {
        await tester.tap(find.text('web-01').first);
        await tester.pumpAndSettle();
      }
      await tester.tap(find.text('TERMINAL').first);
      await tester.pumpAndSettle();
      client.events
        ..add(const AppEvent.elevated(elevated: true))
        ..add(
          const AppEvent.watching(
            permissions: permissions,
            shell: true,
            clipboard: false,
            pictures: false,
            files: true,
            metrics: false,
          ),
        );
      await tester.pump();
      await tester.pump();
      Map<String, Object?> choices(List<String> accounts) => {
        'accounts': [
          for (final name in accounts) {'id': 'account:$name', 'name': name},
        ],
        'shells': [
          if (accounts.isNotEmpty)
            {
              'id': 'default',
              'name': 'bash',
              'accounts': [for (final name in accounts) 'account:$name'],
              'bits': <int>[],
            },
        ],
        'running': <Object?>[],
        'keep_minutes': 480,
      };
      void offer(List<String> accounts) => client.events.add(
        AppEvent.shell(
          op: ShellOp.choices,
          header: jsonEncode({'id': 'list'}),
          data: utf8.encode(jsonEncode(choices(accounts))),
        ),
      );
      offer(const []);
      await tester.pumpAndSettle();
      expect(find.textContaining('Sign in to one of the computer\'s accounts'), findsOneWidget);

      Future<void> give(String password) async {
        await tester.enterText(find.byType(TextField).at(1), password);
        await tester.pump();
        await tester.tap(find.text('SIGN IN'));
        await tester.pump();
        expect(find.text('CHECKING…'), findsOneWidget);
      }

      await tester.enterText(find.byType(TextField).first, 'Kim');
      await give('wrong');
      const problem = 'that name or password is wrong, or the computer doesn\'t let it be used this way';
      final asked = client.signIns.removeLast();
      expect((asked.files, asked.account, asked.password), (false, 'account:Kim', 'wrong'));
      client.events.add(AppEvent.signedIn(id: asked.id, account: asked.account, problem: problem));
      await tester.pumpAndSettle();
      expect(find.textContaining('That name or password is wrong'), findsOneWidget);
      await picture(tester, 'account-password-$name');

      await give('right');
      client.shell.clear();
      client.events.add(AppEvent.signedIn(id: client.signIns.removeLast().id, account: 'account:kim'));
      await tester.pump();
      await tester.pump();
      expect(
        [for (final (op, header, _) in client.shell.take(2)) (op, header['account'])],
        [(ShellOp.list, null), (ShellOp.open, 'account:kim')],
      );
      // Nothing's kept for the next visit, when it takes the password again.
      expect(Shells.picked('web-01'), isNull);

      await tester.tap(find.bySemanticsLabel('Files').first);
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField).first, 'kim');
      await give('right');
      final files = client.signIns.removeLast();
      expect(files.files, isTrue);
      client.events.add(AppEvent.signedIn(id: files.id, account: 'account:kim'));
      await tester.pumpAndSettle();
      expect(client.calls.last, 'files of account:kim');
      client.events.add(const AppEvent.offline());
      await tester.pumpAndSettle();
    }, variant: TargetPlatformVariant.only(name == 'phone' ? TargetPlatform.android : TargetPlatform.linux));
  }

  testWidgets('nothing to confirm: the shell opens at once, again after a drop too', (tester) async {
    final client = await open(tester, phone, few);
    await tester.tap(find.text('linux-box').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('TERMINAL'));
    await tester.pumpAndSettle();
    // The relay says so before the machine answers.
    void accept() => client.events
      ..add(const AppEvent.elevated(elevated: true))
      ..add(
        const AppEvent.watching(
          permissions: owners,
          shell: true,
          clipboard: true,
          pictures: true,
          files: true,
          metrics: true,
        ),
      );
    accept();
    await tester.pump();
    await tester.pump();
    expect(find.text('CONFIRM'), findsNothing);
    expect(client.shell.single.$1, ShellOp.list);
    client.events.add(const AppEvent.reconnecting(reason: 'gone'));
    await tester.pump();
    accept();
    await tester.pump();
    await tester.pump();
    expect(client.shell.map((message) => message.$1), [ShellOp.list, ShellOp.list]);
    client.events.add(const AppEvent.offline());
    await tester.pumpAndSettle();
  }, variant: both);

  testWidgets('shells turned off on the machine', (tester) async {
    final client = await open(tester, phone, few);
    await tester.tap(find.text('linux-box').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('TERMINAL'));
    await tester.pumpAndSettle();
    client.events
      ..add(const AppEvent.elevated(elevated: true))
      ..add(
        const AppEvent.watching(
          permissions: owners,
          shell: false,
          clipboard: true,
          pictures: true,
          files: true,
          metrics: true,
        ),
      );
    await tester.pumpAndSettle();
    expect(find.textContaining('doesn\'t allow shells'), findsOneWidget);
    expect(client.shell, isEmpty);
  }, variant: both);

  testWidgets('a script waits for a machine that\'s off', (tester) async {
    final size = debugDefaultTargetPlatformOverride == TargetPlatform.android ? phone : desktop;
    Machine linux(String name, {bool online = true}) =>
        machine(name, hasScreen: false, online: online, scripts: online ? const ['shell'] : const []);
    final machines = [linux('db-1'), linux('db-2', online: false), linux('web-1'), machine('Studio', online: false)];
    final client = await open(tester, size, machines);
    client
      ..waiting = {}
      ..takes = const {
        'db-2': ['shell'],
      };
    await press(tester, 'SCRIPTS');
    expect(find.text('off, can wait'), findsOneWidget);
    expect(find.text('offline'), findsOneWidget);
    await tester.enterText(find.byType(TextField).first, 'apt-get upgrade -y\n');
    await press(tester, 'ALL 3 OF THESE');
    expect(find.textContaining('which can\'t read it'), findsOneWidget);
    await press(tester, 'RUN ON 3 MACHINES…');
    expect(find.textContaining('1 of them is off: it waits up to a day'), findsOneWidget);
    await picture(tester, 'scripts-waiting-review-${size.width.round()}');
    await press(tester, 'RUN ON ALL 3 NOW');
    await tester.pumpAndSettle(const Duration(milliseconds: 200));
    expect(client.waiting!.keys.single.$1, 'db-2');
    expect(find.text('1 waiting'), findsOneWidget);
    await picture(tester, 'scripts-waiting-${size.width.round()}');
    await press(tester, 'STOP');
    await press(tester, 'STOP ON 3 MACHINES?');
    await tester.pumpAndSettle(const Duration(milliseconds: 200));
    expect(client.sent.last.$1, startsWith('DELETE /api/machines/db-2/waiting/'));

    // It's all there is to do for those that are off.
    await press(tester, 'NONE OF THESE');
    await press(tester, 'db-2');
    await press(tester, 'LEAVE IT FOR DB-2');
    await tester.pumpAndSettle(const Duration(milliseconds: 200));
    expect(client.waiting, hasLength(2));
    expect(find.text('TAKE IT BACK'), findsOneWidget);
    expect(find.text('It printed nothing.'), findsNothing);
    client.scripts!.add(const ScriptEvent.refused(machine: 'db-1', reason: 'gone'));
    client.scripts!.add(const ScriptEvent.refused(machine: 'web-1', reason: 'gone'));
    await tester.pump(const Duration(seconds: 6));
  }, variant: both);

  testWidgets('a script goes to machines by name, and says how it went on each', (tester) async {
    final size = debugDefaultTargetPlatformOverride == TargetPlatform.android ? phone : desktop;
    Machine linux(String name) => machine(name, hasScreen: false, scripts: const ['shell']);
    final machines = [linux('db-1'), linux('mail'), linux('web-1'), linux('web-2'), machine('Studio', online: false)];
    final client = await open(tester, size, machines);
    await press(tester, 'SCRIPTS');
    expect(find.text('offline'), findsOneWidget);
    await tester.enterText(find.byType(TextField).first, 'nightly-backup --verify\n');
    await press(tester, 'ALL 4 OF THESE');
    await press(tester, 'RUN ON 4 MACHINES…');
    // Named, before anything is sent.
    expect(find.text('Run on 4 machines?'), findsOneWidget);
    expect(client.scripts, isNull);
    await picture(tester, 'scripts-review-${size.width.round()}');
    await press(tester, 'RUN ON ALL 4 NOW');

    client.scripts!.add(ScriptEvent.machines(machines: machines));
    await tester.pumpAndSettle(const Duration(milliseconds: 200));
    expect(client.reached, ['db-1', 'mail', 'web-1', 'web-2']);
    for (final name in client.reached) {
      client.scripts!
        ..add(ScriptEvent.elevated(machine: name, elevated: true))
        ..add(ScriptEvent.ready(machine: name));
    }
    await tester.pumpAndSettle(const Duration(milliseconds: 200));
    final id = client.scriptsSaid.first.$3['id'];
    void say(String name, int code, String output) {
      final data = utf8.encode(output);
      final state = {'id': id, 'state': 'done', 'code': code, 'length': data.length, 'from': 0};
      client.scripts!
        ..add(ScriptEvent.message(machine: name, op: 48, header: jsonEncode(state), data: Uint8List(0)))
        ..add(ScriptEvent.message(machine: name, op: 49, header: jsonEncode({'id': id, 'offset': 0}), data: data));
    }

    say('db-1', 11, 'rsync: write failed on "/backup/db-1.tar": No space left on device (28)\n');
    say('web-1', 0, 'copied 789 files, 37.3 GB in 23 s\nall good\n');
    say('web-2', 0, 'copied 1204 files, 12.9 GB in 9 s\nall good\n');
    say('mail', 0, '');
    await tester.pumpAndSettle(const Duration(milliseconds: 200));
    await picture(tester, 'scripts-${size.width.round()}');
    expect(find.text('1 failed'), findsOneWidget);
    expect(find.text('3 done'), findsOneWidget);
    expect(find.text('2 machines'), findsOneWidget);
    expect(find.textContaining('No space left'), findsOneWidget);
    expect(find.text('It printed nothing.'), findsOneWidget);
    expect(find.text('SEND AGAIN TO THE ONE THAT FAILED'), findsOneWidget);

    // What's written is still there after a look at another page.
    await tester.pump(const Duration(seconds: 6));
    expect(client.scripts, isNull);
    await press(tester, 'SETTINGS');
    await press(tester, 'SCRIPTS');
    expect(find.text('nightly-backup --verify\n'), findsOneWidget);
  }, variant: both);

  testWidgets('a script is scheduled, and its schedule changed', (tester) async {
    final size = debugDefaultTargetPlatformOverride == TargetPlatform.android ? phone : desktop;
    Machine linux(String name, {List<String>? permissions}) =>
        machine(name, permissions: permissions, hasScreen: false, scripts: const ['shell']);
    final machines = [linux('db-1'), linux('web-1'), linux('theirs', permissions: named('Terminal only'))];
    final client = await open(tester, size, machines);
    Future<void> tell(ScriptEvent event) async {
      client.scripts!.add(event);
      await tester.pumpAndSettle(const Duration(milliseconds: 200));
    }

    Future<void> letIn() async {
      await tell(ScriptEvent.machines(machines: machines));
      for (final name in client.reached) {
        await tell(ScriptEvent.elevated(machine: name, elevated: true));
        await tell(ScriptEvent.ready(machine: name));
      }
    }

    Future<void> say(String name, int op, Map<String, Object?> header, String data) =>
        tell(ScriptEvent.message(machine: name, op: op, header: jsonEncode(header), data: utf8.encode(data)));

    await press(tester, 'SCRIPTS');
    await tester.enterText(find.byType(TextField).first, 'nightly-backup --verify');
    await press(tester, 'On a schedule');
    expect(find.text('you may not schedule on it'), findsOneWidget);
    await press(tester, 'Sun');
    await press(tester, 'ALL 2 OF THESE');
    await picture(tester, 'schedule-form-${size.width.round()}');
    await press(tester, 'SCHEDULE ON 2 MACHINES…');
    expect(find.textContaining('Mon, Tue, Wed, Thu, Fri, Sat at 03:00'), findsOneWidget);
    await press(tester, 'SCHEDULE IT');
    await letIn();
    final header = client.scriptsSaid.first.$3;
    client.scriptsSaid.clear();
    final day = DateTime(2027, 1, 4, 3);
    Map<String, Object?> kept(int code) => {
      ...header,
      'next': day.add(const Duration(days: 1)).millisecondsSinceEpoch,
      'latest': {
        'id': '${header['id']}-202701040300',
        'state': 'done',
        'code': code,
        'started': day.millisecondsSinceEpoch,
        'schedule': header['id'],
      },
    };
    final changed = {'id': header['id'], 'last': true};
    await say('db-1', 52, changed, jsonEncode([kept(11)]));
    await say('web-1', 52, changed, jsonEncode([kept(0)]));
    expect(find.textContaining('Exit code 11, 2027-01-04 03:00'), findsOneWidget);
    expect(find.text('next 2027-01-05 03:00'), findsNWidgets(2));
    await picture(tester, 'schedules-${size.width.round()}');

    await press(tester, 'CHANGE');
    await tester.pumpAndSettle(const Duration(milliseconds: 200));
    await letIn();
    await say('db-1', 53, {'id': header['id'], 'offset': 0, 'length': 7}, 'echo hi');
    expect(find.text('echo hi'), findsWidgets);
    expect(find.textContaining('Changing the schedule nightly-backup --verify'), findsOneWidget);
    await press(tester, 'LEAVE IT AS IT IS');
    expect(find.text('echo hi'), findsNothing);
    await tester.pump(const Duration(minutes: 2));
  }, variant: both);

  testWidgets('results are read from the relay with their machines off', (tester) async {
    final size = debugDefaultTargetPlatformOverride == TargetPlatform.android ? phone : desktop;
    final client = await open(tester, size, [
      machine('online', hasScreen: false, scripts: const ['shell']),
      for (final name in ['db-1', 'web-1', 'web-2']) machine(name, hasScreen: false, online: false),
    ]);
    ResultCopy copy(String machine, String run, String name, int code) => ResultCopy(
      machine: machine,
      run: run,
      key: '',
      about: jsonEncode({
        'id': run,
        'name': name,
        'language': 'shell',
        'state': 'done',
        'code': code,
        'sent': DateTime(2027, 1, 4, 3).millisecondsSinceEpoch,
        'length': 9,
        'from': 0,
      }),
    );
    client.copies = [
      copy('db-1', 'a', 'Nightly backup', 11),
      copy('web-1', 'b', 'Check for updates', 0),
      copy('web-2', 'b', 'Check for updates', 0),
    ];
    client.copiedOutput.addAll({'a': 'No space left on device', 'b': '3 packages to update'});
    await press(tester, 'SCRIPTS');
    // The one that's shown is read without asking.
    expect(find.textContaining('No space left on device'), findsOneWidget);
    expect(client.scripts, isNull);
    await tester.ensureVisible(find.text('Check for updates'));
    await press(tester, 'Check for updates');
    expect(find.textContaining('3 packages to update'), findsOneWidget);
    await picture(tester, 'copies-${size.width.round()}');

    await press(tester, 'REMOVE THE COPY');
    await press(tester, 'REMOVE THE RELAY\'S COPY?');
    expect(find.text('Check for updates'), findsNothing);
    expect(find.text('Nightly backup'), findsOneWidget);
    await tester.pump(const Duration(minutes: 2));
  }, variant: both);

  testWidgets('a script is saved, used again and changed', (tester) async {
    final size = debugDefaultTargetPlatformOverride == TargetPlatform.android ? phone : desktop;
    final client = await open(tester, size, [
      machine('db-1', hasScreen: false, scripts: const ['shell']),
    ]);
    String header(String name, {String language = 'shell'}) => jsonEncode({
      'name': name,
      'language': language,
      'minutes': 30,
      'at': DateTime(2027, 1, 4).millisecondsSinceEpoch,
    });
    client.savedOnes = [
      SavedScript(
        id: 'a',
        version: 3,
        header: header('Restart the print queue', language: 'powershell'),
        script: 'Restart-Service Spooler',
      ),
      SavedScript(id: 'b', version: 1, header: header('Free space'), script: 'df -h /'),
      const SavedScript(id: 'c', version: 1),
    ];
    await press(tester, 'SCRIPTS');
    await tester.enterText(find.byType(TextField).first, 'nightly-backup --verify');
    await tester.pumpAndSettle();
    await press(tester, 'SAVE FOR LATER');
    expect(find.text('SAVED'), findsOneWidget);
    expect(client.savedOnes!.last.script, 'nightly-backup --verify');
    await tester.enterText(find.byType(TextField).first, 'half written');
    await tester.pumpAndSettle();
    await press(tester, 'Saved');
    expect(find.textContaining('can\'t be opened'), findsOneWidget);
    await picture(tester, 'saved-${size.width.round()}');

    // By name: Free space, nightly-backup, and the one for Windows, which stays
    // that with no Windows PC there.
    final last = find.text('USE').last;
    await tester.ensureVisible(last);
    await tester.tap(last);
    await tester.pumpAndSettle();
    expect(find.text('PowerShell'), findsOneWidget);
    expect(find.text('no PowerShell'), findsOneWidget);
    await press(tester, 'PUT IT BACK');
    expect(find.text('half written'), findsWidgets);

    // Another device was first.
    final mine = client.savedOnes!.removeLast();
    client.savedOnes!.add(SavedScript(id: mine.id, version: 2, header: mine.header, script: 'theirs'));
    await press(tester, 'SAVE THE CHANGES');
    expect(find.textContaining('changed on another device'), findsOneWidget);
    await press(tester, 'SAVE AS A NEW ONE');
    expect(find.textContaining('changed on another device'), findsNothing);
    expect(client.savedOnes!.map((saved) => saved.script), containsAll(['theirs', 'half written']));

    client.savedOnes = null;
    await press(tester, 'Sent');
    await press(tester, 'Saved');
    expect(find.textContaining('Nothing sent from here yet'), findsOneWidget);
    expect(find.text('Saved'), findsNothing);
    expect(find.text('SAVE FOR LATER'), findsNothing);
  }, variant: both);
}
