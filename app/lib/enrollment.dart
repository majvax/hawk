import 'dart:convert';

import 'recommended.dart';
import 'src/rust/api.dart';

/// A one-time code that adds a machine, once the relay knows of it.
typedef NewCode = ({String code, String hash, int expiresAt, String? pin});

/// What's known here of a new machine's key.
enum KeyCheck {
  /// It's bound to a code made here, so it's the owner's machine.
  matches,

  /// It used a code made here, and its key isn't bound to it.
  mismatch,
}

/// A relay's address without its scheme, as hawk-setup takes it.
String relayHost(Client client) => client.relay().replaceFirst(RegExp('^https?://'), '');

/// What hawk-setup needs to add a machine, as a file it finds beside itself
/// (setup/src/setup_file.rs reads it). As in dashboard/src/setupFile.ts:
/// change them together.
({String name, String text}) setupFile(NewCode code, String relay, Map<String, String> settings) => (
  name: setupFileName(relay),
  text:
      '${const JsonEncoder.withIndent('  ').convert({'hawkSetup': 1, 'relay': relay, 'pin': code.pin, 'code': code.code, 'expiresAt': code.expiresAt, if (settings.isNotEmpty) 'settings': settings})}\n',
);

/// What hawk-setup looks for. A port's colon can't be in one.
String setupFileName(String relay) => 'hawk-setup-${relay.replaceAll(RegExp('[^A-Za-z0-9.-]+'), '-')}.json';

String installCommand(NewCode code, String relay, Profile profile, {String program = 'hawk-setup install agent'}) {
  final pin = code.pin == null ? '' : ' --pin ${code.pin}';
  final what = profile == profiles.first ? '' : ' --profile ${profile.name}';
  return '$program --relay $relay$pin --code ${code.code}$what';
}
