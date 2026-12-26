import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

typedef Json = Map<String, Object?>;

/// The relay's own routes, as in dashboard/src/api.ts.
extension Relay on Client {
  Future<Object?> get(String path) => send('GET', path);

  Future<Object?> send(String method, String path, [Json? body]) async {
    final answer = await this.ask(method: method, path: path, body: body == null ? null : jsonEncode(body));
    return answer.isEmpty ? null : jsonDecode(answer);
  }
}

/// Does what may need a fresh code first. Null when it's not given. [why] is
/// for what nobody just asked for.
Future<T?> confirmed<T>(BuildContext context, Client client, Future<T> Function() act, {String? why}) async {
  try {
    return await act();
  } on RelayError catch (error) {
    if (!error.stepUp || !context.mounted) rethrow;
  }
  final code = await showDialog<String>(
    context: context,
    builder: (_) => CodeDialog(why: why),
  );
  if (code == null) return null;
  await client.stepUp(code: code);
  return act();
}

/// Gives back a code from the authenticator.
class CodeDialog extends StatefulWidget {
  const CodeDialog({super.key, this.why});

  final String? why;

  @override
  State<CodeDialog> createState() => _CodeDialogState();
}

class _CodeDialogState extends State<CodeDialog> {
  final _code = TextEditingController();

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  void _submit() => Navigator.pop(context, _code.text.trim());

  @override
  Widget build(BuildContext context) => HawkDialog(
    title: 'Confirm it\'s you',
    body: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 12,
      children: [
        if (widget.why case final why?) Text(why, style: const TextStyle(color: Hawk.fg2, height: 1.5)),
        Field(
          label: 'Code from your authenticator app',
          controller: _code,
          keyboard: TextInputType.number,
          autofill: AutofillHints.oneTimeCode,
          autofocus: true,
          last: true,
          onSubmitted: _submit,
        ),
      ],
    ),
    actions: [
      HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context)),
      HawkButton('Confirm', look: Look.primary, onPressed: _submit),
    ],
  );
}
