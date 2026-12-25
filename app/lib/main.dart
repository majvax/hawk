import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'sign_in_page.dart';
import 'src/rust/frb_generated.dart';
import 'theme.dart';
import 'widgets.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  LicenseRegistry.addLicense(() async* {
    yield LicenseEntryWithLineBreaks(const ['IBM Plex'], await rootBundle.loadString('fonts/LICENSE.txt'));
  });
  await RustLib.init();
  runApp(const HawkApp());
}

class HawkApp extends StatelessWidget {
  const HawkApp({super.key, this.home = const SignInPage()});

  final Widget home;

  @override
  Widget build(BuildContext context) => AnnotatedRegion(
    value: systemBars,
    child: MaterialApp(title: 'Hawk', debugShowCheckedModeBanner: false, theme: hawkTheme(), home: home),
  );
}

/// What a failure from the Rust side says, without the wrapping.
String describe(Object error) {
  final text = error.toString();
  return RegExp(r'^AnyhowException\((.*?)(\n.*)?\)$', dotAll: true).firstMatch(text)?.group(1) ?? text;
}
