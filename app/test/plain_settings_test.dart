// As dashboard/src/plainSettings.test.ts.
import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/machine_alerts.dart';
import 'package:hawk/machine_config.dart';
import 'package:hawk/plain_settings.dart';
import 'package:hawk/recommended.dart';

Setting _setting(
  String key,
  Object value, {
  List<String> choices = const [],
  List<Object> refused = const [],
  String? fleet,
  bool locked = false,
}) => Setting(
  key: key,
  type: value is bool ? SettingType.boolean : SettingType.choice,
  value: value,
  standard: value,
  choices: choices,
  refused: refused,
  fleet: fleet,
  locked: locked,
);

Setting _shell({bool on = false, List<Object> refused = const [], String? fleet, bool locked = false}) =>
    _setting('shell.enabled', on, refused: refused, fleet: fleet, locked: locked);

void main() {
  final system = _setting('shell.system', false);
  final clipboard = _setting('clipboard.mode', 'pull', choices: ['off', 'pull', 'sync']);
  final policy = _setting('update.policy', 'notify', choices: ['auto', 'notify', 'off'], refused: ['auto']);
  final waits = _setting('remote.loosen', 'wait', choices: ['auto', 'wait', 'machine'], refused: ['auto']);
  final quality = _setting('stream.quality', 'auto', choices: ['auto', 'low']);

  test('only those the machine has, and as System only where there are terminals', () {
    final all = [clipboard, quality, _shell(), system];
    List<String> keys(Draft draft) => [for (final (plain, _) in shownOf(allows, all, draft)) plain.key];
    expect(keys({}), ['shell.enabled', 'clipboard.mode']);
    expect(keys({'shell.enabled': true}), ['shell.enabled', 'shell.system', 'clipboard.mode']);
    expect(shownOf(updates, all, {}), isEmpty);
    expect(advancedOf(all), [quality]);
  });

  test('each value by its name, with those it doesn\'t know and those that can\'t be picked', () {
    expect(
      [for (final one in optionsOf(updates.single, policy)) (one.name, one.refused)],
      [('By themselves', true), ('When you say so', false), ('Never', false)],
    );
    final screens = allows.firstWhere((one) => one.key == 'displays.shareable');
    final odd = _setting('displays.shareable', '', choices: ['all', 'primary', 'none']);
    expect(
      [for (final one in optionsOf(screens, odd)) one.name],
      ['All of them', 'Only the main one', 'none', 'Not set'],
    );
    expect(
      [
        for (final one in optionsOf(allows.first, _shell(on: true, refused: [false]))) one.refused,
      ],
      [false, true],
    );
    expect((fromText(system, 'true'), fromText(clipboard, 'off')), (true, 'off'));
  });

  test('who decides it', () {
    String? by(Setting one, {List<Setting> others = const [], bool writable = true}) =>
        decidedBy([one, ...others], one, writable: writable);
    expect(by(_shell(fleet: 'Paris')), 'Set by Paris');
    expect(by(_shell(locked: true)), contains('can change it'));
    expect(by(_shell(refused: [true])), 'Only someone at the machine can turn it on');
    expect(by(_shell(refused: [true]), others: [waits]), contains('Its fleet'));
    expect(by(_shell(refused: [true]), writable: false), isNull);
    expect(by(clipboard), isNull);
  });

  test('where it lets people do more than is recommended, as it\'s drafted', () {
    String? warn(Setting one, {Draft draft = const {}, Map<String, String> relay = const {}}) =>
        warningOf([one], one, draft, relay);
    expect(warn(_shell()), isNull);
    expect(warn(_shell(), draft: {'shell.enabled': true}), contains('Hawk recommends “Off”.'));
    expect(warn(_shell(on: true), draft: {'shell.enabled': false}), isNull);
    expect(warn(_shell(on: true, fleet: 'Paris')), isNull);
    expect(warn(clipboard), isNull);
    expect(warn(clipboard, relay: {'clipboard.mode': 'off'}), contains('Your relay recommends “Off”.'));
    expect(
      warn(_shell(on: true, refused: [true]), draft: {'shell.enabled': false}),
      'From here you can\'t set it back to “On”.',
    );
    expect(warn(waits, draft: {'remote.loosen': 'machine'}), isNull);
  });

  test('what the alerts tell of, in a line', () {
    Map<String, Object?> rule(int limit, {bool on = true, List<String> tell = const ['a']}) => {
      'enabled': on,
      'limit': limit,
      'seconds': 60,
      'tell': tell,
    };
    final alerts = MachineAlerts({
      'rules': {
        'cpu': rule(95, tell: const []),
        'memory': rule(90, on: false),
        'disk': rule(10),
        'temperature': rule(85),
      },
    });
    final offline = {
      'enabled': true,
      'seconds': 300,
      'tell': ['a'],
    };
    expect(
      rulesText(offline, alerts, owner: true),
      'Offline for 5 min · A drive\'s free space under 10% · Temperature over 85 °C',
    );
    expect(rulesText(null, alerts, owner: false), startsWith('CPU over 95% · '));
    expect(rulesText({...offline, 'enabled': false}, null, owner: true), '');
  });

  group('what it\'s for', () {
    Profile named(String name) => profiles.firstWhere((one) => one.name == name);
    final files = _setting('files.enabled', false);

    test('fills in what the machine has, to save later', () {
      final all = [_shell(), system, files, clipboard, quality];
      final (:draft, :left) = filled(named('server'), all, const {});
      expect(draft, {'shell.enabled': true, 'shell.system': true, 'files.enabled': true, 'clipboard.mode': 'pull'});
      expect(left, isEmpty);
      expect(profileIn(all, const {}, const {})?.name, 'recommended');
      expect(profileIn(all, draft, const {})?.name, 'server');
      final off = {...draft, 'clipboard.mode': 'off'};
      expect(profileIn(all, off, const {}), isNull);
      expect(profileIn(all, off, const {'clipboard.mode': 'off'})?.name, 'server');
    });

    test('says what it can\'t change from here', () {
      final held = [
        _shell(refused: [true]),
        _setting('shell.system', false, refused: [true]),
        _setting('files.enabled', false, fleet: 'Paris'),
        policy,
      ];
      final (:draft, :left) = filled(named('server'), held, const {});
      expect(draft, {'shell.enabled': false, 'shell.system': false, 'files.enabled': false, 'update.policy': 'notify'});
      expect(left, ['Terminals and scripts', 'Files']);
      expect(filled(named('family'), [policy], const {}).left, ['New versions of Hawk']);
    });

    test('turns off what it doesn\'t have', () {
      final all = [_shell(on: true), _setting('shell.system', true), files];
      expect(filled(named('personal'), all, const {}).draft, {
        'shell.enabled': true,
        'shell.system': false,
        'files.enabled': true,
      });
    });
  });
}
