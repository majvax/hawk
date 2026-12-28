import 'package:material_ui/material_ui.dart';

import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// What the machine can play on, to pick whose sound is heard, as in the dashboard.
/// Gives back its id; empty for the machine's default.
class OutputsDialog extends StatelessWidget {
  const OutputsDialog({super.key, required this.answer, required this.hint});

  /// Null until the machine has answered.
  final ValueNotifier<AppEvent_Outputs?> answer;

  /// Why none can be picked, if so.
  final String? hint;

  @override
  Widget build(BuildContext context) => HawkDialog(
    title: 'Sound output',
    body: ValueListenableBuilder(
      valueListenable: answer,
      builder: (context, answer, _) =>
          Column(crossAxisAlignment: CrossAxisAlignment.stretch, spacing: 8, children: _body(context, answer)),
    ),
    actions: [HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context))],
  );

  List<Widget> _body(BuildContext context, AppEvent_Outputs? answer) {
    Widget say(String text) => Text(text, style: const TextStyle(color: Hawk.fg2, height: 1.5));
    if (answer == null) return [say('Asking the machine…')];
    if (!answer.sound) return [say('This machine doesn\'t send its sound.')];
    final usual = answer.outputs.where((output) => output.isDefault).firstOrNull?.name ?? 'none';
    Widget choice(String id, String name) => Semantics(
      selected: id == answer.selected,
      child: HawkButton(
        name,
        look: id == answer.selected ? Look.accent : Look.plain,
        onPressed: hint == null ? () => Navigator.pop(context, id) : null,
      ),
    );
    return [
      say(hint ?? 'What plays on the one you pick is what everyone watching hears. The picture stops for a moment.'),
      if (answer.error.isNotEmpty) ErrorNote(answer.error),
      choice('', 'Default ($usual)'),
      for (final output in answer.outputs) choice(output.id, output.name),
    ];
  }
}
