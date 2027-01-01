import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/fleet_settings.dart';
import 'package:hawk/recommended.dart';
import 'package:hawk/src/rust/api.dart';

FleetSaid read(String text) => {
  for (final one in text.split(',').where((one) => one.isNotEmpty))
    if (one.replaceFirst('+', '').split('=') case [final key, final value])
      key: (value: value, looser: one.startsWith('+')),
};

/// Company, with Paris inside: two machines and one.
Fleet company({String of = '', String paris = ''}) {
  List<FleetSetting> settings(String text) => [
    for (final MapEntry(:key, :value) in read(text).entries)
      FleetSetting(key: key, value: value.value, looser: value.looser),
  ];
  return Fleet(
    id: 'home',
    owner: 'kim',
    ownerAddress: 'kim@example.com',
    me: 'kim',
    fleets: [
      InnerFleet(id: 'home', name: 'Company', settings: settings(of)),
      InnerFleet(id: 'paris', name: 'Paris', parent: 'home', settings: settings(paris)),
    ],
    machines: const [
      ListedMachine(id: 'm1', fleet: 'home'),
      ListedMachine(id: 'm2', fleet: 'home'),
      ListedMachine(id: 'm3', fleet: 'paris'),
    ],
    groups: const [],
  );
}

void main() {
  test('what there is to pick is the dashboard\'s', () {
    final dashboard = File('../dashboard/src/fleetSettings.ts').readAsStringSync();
    final table = dashboard.substring(
      dashboard.indexOf('export const FLEET_SETTINGS'),
      dashboard.indexOf('const ALL ='),
    );
    final theirs =
        RegExp(
          r'\{\s*key: "([^"]+)",\s*label: "([^"]+)"(?:,\s*hint: "([^"]+)")?,\s*values: (ON_OFF|\[(?:\s*\[[^\]]*\],?)+\s*\])'
          r'(?:,\s*looser: "([^"]+)")?(,\s*forGood: true)?',
        ).allMatches(table).map((match) {
          final values = match[4] == 'ON_OFF'
              ? 'true On false Off'
              : RegExp(r'"([^"]+)"').allMatches(match[4]!).map((one) => one[1]).join(' ');
          return [match[1], match[2], match[3], values, match[5], match[6] != null];
        }).toList();
    expect(theirs.length, 'key: "'.allMatches(table).length);
    expect([
      for (final (name: _, :settings) in fleetOptions)
        for (final FleetOption(:key, :label, :hint, :values, :looser, :forGood) in settings)
          [key, label, hint, values.map((one) => '${one.$1} ${one.$2}').join(' '), looser, forGood],
    ], theirs);
    for (final (:name, settings: _) in fleetOptions) {
      expect(table, contains('name: "$name"'));
    }
  });

  test('they say which let people do more', () {
    final some = withSetting(withSetting(read('made_later.x=1'), 'shell.enabled', 'true'), 'files.enabled', 'false');
    expect(writeSettings(some), 'files.enabled=false,made_later.x=1,+shell.enabled=true');
    expect(others(some), ['made_later.x']);
    expect(writeSettings(withSetting(some, 'shell.enabled', null)), 'files.enabled=false,made_later.x=1');
    expect(loosens(some, read('')), isTrue);
    expect(loosens(some, some), isFalse);
    expect(loosens(read(''), some), isTrue, reason: 'files may have been held back');
    expect(loosens(read('files.enabled=false'), read('+files.enabled=true')), isFalse);
  });

  test('they reach the machines whose own fleet says nothing, and are said before they\'re signed', () {
    final fleet = company(of: 'shell.enabled=false', paris: '+shell.enabled=true');
    expect(fleet.reachedBy('home', 'shell.enabled'), 2);
    expect(fleet.reachedBy('home', 'files.enabled'), 3);
    expect(fleet.inherited('paris', 'shell.enabled'), (value: 'false', from: 'Company'));
    expect(fleet.inherited('home', 'shell.enabled'), isNull);

    final (alone, now) = (company(of: 'shell.enabled=false'), read('shell.enabled=false'));
    expect(alone.saying('home', now, now), isEmpty);
    expect(alone.saying('home', now, read('+shell.enabled=true,stream.quality=low')), [
      (text: 'Terminals on, for 3 machines.', weight: Weight.looser),
      (text: 'Quality “Low”, for 3 machines.', weight: Weight.none),
    ]);
    expect(alone.saying('home', now, read('')), [
      (text: 'Terminals: each machine\'s own, for 3 machines.', weight: Weight.looser),
    ]);
    expect(alone.saying('paris', now, read('remote.loosen=machine')), [
      (text: 'Terminals: what Company says (Off), for 1 machine.', weight: Weight.looser),
      (text: 'Letting people do more “Only at the machine”, for 1 machine.', weight: Weight.forGood),
    ]);
    expect(settingsText('+shell.enabled=true,stream.quality=low'), 'Terminals on, Quality “Low”');
    expect(settingsText(''), 'nothing said any more');
  });

  group('its machines are for something', () {
    Profile named(String name) => profiles.firstWhere((one) => one.name == name);
    String said(String name, [String before = '', Map<String, String> relay = const {}]) =>
        writeSettings(withProfile(read(before), named(name), relay));

    test('it says what a fleet can, and only what\'s strict on purpose for good', () {
      expect(
        said('recommended'),
        'clipboard.mode=pull,+displays.shareable=all,files.enabled=false,shell.enabled=false,shell.system=false',
      );
      expect(
        said('server'),
        'clipboard.mode=pull,+displays.shareable=all,+files.enabled=true,+shell.enabled=true,+shell.system=true',
      );
      expect(said('family'), said('recommended').replaceFirst('shell.enabled', 'remote.access=wait,shell.enabled'));
      // What a relay recommends, but not for good.
      expect(
        said('personal', '', {'clipboard.mode': 'off', 'remote.access': 'accept'}),
        'clipboard.mode=off,+displays.shareable=all,+files.enabled=true,+shell.enabled=true,shell.system=false',
      );
    });

    test('the rest stays as it was, and it\'s known again', () {
      expect(
        said('personal', '+shell.system=true,stream.quality=low,future.thing=1'),
        'clipboard.mode=pull,+displays.shareable=all,+files.enabled=true,future.thing=1,+shell.enabled=true,'
        'shell.system=false,stream.quality=low',
      );
      for (final one in profiles) {
        expect(profileSaid(withProfile(const {}, one, const {}), const {}), one);
      }
      expect(profileSaid(const {}, const {}), isNull);
      expect(profileSaid(read('+shell.enabled=true'), const {}), isNull);
    });
  });
}
