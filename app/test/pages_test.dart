import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/machines_page.dart';
import 'package:hawk/main.dart';
import 'package:hawk/src/rust/api.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_client.dart';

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

  final few = [
    machine('Living room PC', watching: ['friend@example.com']),
    machine('linux-box', hasScreen: false),
    machine('Studio', role: 'control'),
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

  testWidgets('a phone shows the list, then one machine, and Back returns', (tester) async {
    await open(tester, phone, few);
    expect(find.text('CONNECT'), findsNothing);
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

  testWidgets('a wide window shows the list and the machine side by side', (tester) async {
    // As a system without the app's video part answers.
    tester.binding.defaultBinaryMessenger.setMockMessageHandler('hawk/video', (_) async => null);
    final client = await open(tester, desktop, few);
    expect(find.text('Overview'), findsWidgets);
    await picture(tester, 'overview-desktop');
    await tester.tap(find.text('Living room PC'));
    await tester.pumpAndSettle();
    expect(find.text('Old laptop'), findsOneWidget);
    await picture(tester, 'machine-desktop');
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    expect(find.textContaining('on this system yet'), findsOneWidget);
    expect(client.calls, isEmpty);
    await picture(tester, 'view-unsupported');
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('the keyboard goes from the chosen machine to its Connect', (tester) async {
    tester.binding.defaultBinaryMessenger.setMockMessageHandler('hawk/video', (_) async => null);
    await open(tester, desktop, [machine('Living room PC')]);
    // Log out, the overview, the machine.
    for (var i = 0; i < 3; i++) {
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    }
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.pumpAndSettle();
    expect(find.textContaining('on this system yet'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  testWidgets('a machine without a screen offers none', (tester) async {
    await open(tester, phone, few);
    await tester.tap(find.text('linux-box').first);
    await tester.pumpAndSettle();
    expect(find.text('CONNECT'), findsNothing);
    expect(find.textContaining('a terminal and no screen'), findsOneWidget);
  }, variant: both);

  testWidgets('an offline machine can\'t be connected to', (tester) async {
    final client = await open(tester, phone, few);
    await tester.tap(find.text('Old laptop'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('CONNECT'));
    await tester.pumpAndSettle();
    expect(client.calls, isEmpty);
    expect(find.text('LAST SEEN'), findsOneWidget);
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
    expect(client.calls, ['watch Living room PC']);

    const stats = Stats(received: 60, shown: 60, kbps: 8200, decodeMs: 1.2, roundTripMs: 24);
    client.events
      ..add(const AppEvent.watching(canControl: true))
      ..add(const AppEvent.stats(stats: stats));
    await tester.pumpAndSettle();
    expect(find.text('LIVE'), findsOneWidget);
    await picture(tester, 'live-phone');

    await tester.tap(find.text('TAKE CONTROL'));
    await tester.pumpAndSettle();
    await picture(tester, 'code-phone');
    await tester.enterText(find.byType(TextField).last, '123456');
    await tester.tap(find.text('TAKE CONTROL').last);
    await tester.pumpAndSettle();
    expect(client.calls.last, 'code 123456');

    client.events.add(const AppEvent.elevated(elevated: true));
    await tester.pumpAndSettle();
    expect(find.text('CONTROL'), findsOneWidget);
    await tester.tap(find.text('ESC'));
    expect(client.calls.sublist(client.calls.length - 2), ['Escape down', 'Escape up']);
    await picture(tester, 'control-phone');

    await tester.tap(find.bySemanticsLabel('Disconnect').first);
    await tester.pumpAndSettle();
    expect(client.calls.last, 'stop');
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));
}
