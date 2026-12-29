import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/relay_settings.dart';

void main() {
  RelaySetting number(String value, {String part = 'Keeping', String unit = 'days', String? zero = 'For ever'}) =>
      RelaySetting({
        'part': part,
        'value': value,
        'kind': {'type': 'number', 'least': 0, 'most': 36500, 'unit': unit, 'zero': zero},
      });

  test('keeping less is asked twice, and 0 is for ever', () {
    expect(number('90').deletes('30'), isTrue);
    expect(number('0').deletes('3650'), isTrue);
    expect(number('90').deletes('0'), isFalse);
    expect(number('90').deletes('365'), isFalse);
    expect(number('24', unit: 'hours', zero: null).deletes('6'), isFalse);
    expect(number('64', part: 'Limits').deletes('1'), isFalse);
  });

  test('a number has to be one it can be', () {
    expect(
      [
        for (final text in ['0', ' 36500 ', '36501', '-1', 'lots', '']) number('90').takes(text),
      ],
      [true, true, false, false, false, false],
    );
  });

  test('an address goes on a list once', () {
    expect(withAddress('', '192.0.2.7'), '192.0.2.7');
    expect(withAddress('10.0.0.0/8,192.0.2.7', '192.0.2.7'), '10.0.0.0/8, 192.0.2.7');
  });
}
