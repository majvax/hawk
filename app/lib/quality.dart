import 'package:material_ui/material_ui.dart';

import 'theme.dart';
import 'widgets.dart';

/// The stream's presets, as in dashboard/src/stream/quality.ts: change them
/// together. The machine holds the numbers (agent/windows/service/quality.hpp).
enum Quality {
  auto('Auto', 'Follows the connection, from 0.5 to 12 Mb/s'),
  low('Low', '1 Mb/s, 30 fps'),
  balanced('Balanced', '4 Mb/s'),
  high('High', '8 Mb/s'),
  max('Max', '16 Mb/s');

  const Quality(this.label, this.hint);

  final String label;
  final String hint;
}

/// Gives back the one picked.
class QualityDialog extends StatelessWidget {
  const QualityDialog({super.key, required this.current});

  /// The machine's name for it.
  final String current;

  @override
  Widget build(BuildContext context) => HawkDialog(
    title: 'Quality',
    body: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 8,
      children: [
        const Text('It changes for everyone watching.', style: TextStyle(color: Hawk.fg2)),
        for (final quality in Quality.values)
          Row(
            spacing: 12,
            children: [
              SizedBox(
                width: 110,
                child: HawkButton(
                  quality.label,
                  look: quality.name == current ? Look.accent : Look.plain,
                  onPressed: () => Navigator.pop(context, quality),
                ),
              ),
              Expanded(
                child: Text(quality.hint, style: const TextStyle(color: Hawk.fg2)),
              ),
            ],
          ),
      ],
    ),
    actions: [HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context))],
  );
}
