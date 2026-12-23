import 'package:material_ui/material_ui.dart';

import 'sign_in_page.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  runApp(const HawkApp());
}

class HawkApp extends StatelessWidget {
  const HawkApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Hawk',
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: const Color(0xFFE8A33D), brightness: Brightness.dark),
      ),
      home: const SignInPage(),
    );
  }
}

/// What a failure from the Rust side says, without the wrapping.
String describe(Object error) {
  final text = error.toString();
  return RegExp(r'^AnyhowException\((.*?)(\n.*)?\)$', dotAll: true).firstMatch(text)?.group(1) ?? text;
}
