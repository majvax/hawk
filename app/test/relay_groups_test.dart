import 'package:flutter_test/flutter_test.dart';
import 'package:hawk/relay_groups.dart';

void main() {
  RelayPermission one(String id, [String? needs]) =>
      RelayPermission({'id': id, 'part': 'Accounts', 'label': id, 'needs': needs});
  final all = [one('accounts.see'), one('accounts.invite'), one('accounts.disable', 'accounts.see')];

  test('ticking one brings what it needs, and takes it along', () {
    expect(tickRelay(all, {}, 'accounts.disable', on: true), {'accounts.disable', 'accounts.see'});
    final ticked = {'accounts.invite', 'accounts.disable', 'accounts.see'};
    expect(tickRelay(all, ticked, 'accounts.see', on: false), {'accounts.invite'});
    expect(tickRelay(all, ticked, 'accounts.disable', on: false), {'accounts.invite', 'accounts.see'});
  });
}
