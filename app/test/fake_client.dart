import 'dart:async';

import 'package:hawk/src/rust/api.dart';

/// A relay with whatever machines a test wants, and no Rust.
class FakeClient implements Client {
  FakeClient({this.encrypted = true, this.needsCode = false});

  final bool encrypted;
  final bool needsCode;
  final events = StreamController<AppEvent>();

  /// What was asked of it, in order.
  final calls = <String>[];

  void show(List<Machine> machines) => events
    ..add(const AppEvent.connected())
    ..add(AppEvent.machines(machines: machines));

  @override
  bool isEncrypted() => encrypted;

  @override
  Stream<AppEvent> run() => events.stream;

  @override
  void watch({required String machine}) => calls.add('watch $machine');

  @override
  void stop() => calls.add('stop');

  @override
  Future<void> logOut() async => calls.add('log out');

  @override
  Future<void> stepUp({required String code}) async => calls.add('code $code');

  @override
  void pressKey({required String code, required bool down}) => calls.add('$code ${down ? 'down' : 'up'}');

  @override
  dynamic noSuchMethod(Invocation invocation) => null;
}

Machine machine(
  String name, {
  String role = 'owner',
  bool online = true,
  bool hasScreen = true,
  List<String>? watching = const [],
}) => Machine(
  id: name,
  name: name,
  hostname: name.toLowerCase().replaceAll(' ', '-'),
  owner: role == 'owner' ? 'you@example.com' : 'friend@example.com',
  role: role,
  online: online,
  restarting: false,
  canView: hasScreen && role != 'dev',
  hasScreen: hasScreen,
  version: '1.0.0',
  lastSeen: online ? null : 1766600000,
  singleView: false,
  watching: role == 'owner' ? watching : null,
);
