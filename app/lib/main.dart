import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'app_updates.dart';
import 'kept.dart';
import 'machines_page.dart';
import 'sign_in_page.dart';
import 'src/rust/api.dart';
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
  const HawkApp({super.key, this.home = const StartPage()});

  final Widget home;

  @override
  Widget build(BuildContext context) => AnnotatedRegion(
    value: systemBars,
    child: ValueListenableBuilder(
      valueListenable: Hawk.look,
      builder: (_, _, home) =>
          MaterialApp(title: 'Hawk', debugShowCheckedModeBanner: false, theme: hawkTheme(), home: home),
      child: home,
    ),
  );
}

/// While the system hands over what was kept, perhaps asking to unlock it.
/// Then the machines, or signing in.
class StartPage extends StatefulWidget {
  const StartPage({super.key, this.resume = _resume});

  static Client _resume(String session) => Client.resume(session: session);

  final Client Function(String session) resume;

  @override
  State<StartPage> createState() => _StartPageState();
}

class _StartPageState extends State<StartPage> {
  @override
  void initState() {
    super.initState();
    unawaited(_start());
  }

  Future<void> _start() async {
    Widget page = const SignInPage();
    try {
      await kept.load();
      if (kept.accent case final accent?) Hawk.look.value = accent;
      if (kept.session case final session?) {
        page = MachinesPage(client: widget.resume(session), account: kept.email);
      }
    } catch (error) {
      debugPrint('Not signed in from before: ${describe(error)}');
    }
    updates.start();
    if (mounted) unawaited(Navigator.pushReplacement(context, MaterialPageRoute<void>(builder: (_) => page)));
  }

  @override
  Widget build(BuildContext context) => const Scaffold(body: Center(child: Logo(size: 120)));
}

/// Goes on when it can't be kept: signing in said so already, and it holds
/// until the app is closed.
Future<void> tryKeeping(Future<void> keeping) =>
    keeping.catchError((Object error) => debugPrint('Not kept: ${describe(error)}'));

/// What a failure from the Rust side says, without the wrapping.
String describe(Object error) {
  if (error is RelayError) return error.message;
  final text = error.toString();
  return RegExp(r'^AnyhowException\((.*?)(\n.*)?\)$', dotAll: true).firstMatch(text)?.group(1) ?? text;
}
