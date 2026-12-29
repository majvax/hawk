import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'permissions.dart';
import 'widgets.dart';

/// What someone may do on a machine: a ready-made set to start from, and a
/// tick for each thing. As in dashboard/src/pages/PermissionPicker.tsx.
class PermissionPicker extends StatelessWidget {
  const PermissionPicker({super.key, required this.value, required this.fits, required this.onChanged});

  final List<String> value;

  /// Whether the machine has a part: what's about the others isn't shown.
  final bool Function(String part) fits;
  final ValueChanged<List<String>> onChanged;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    spacing: 14,
    children: [
      Wrap(
        spacing: 6,
        runSpacing: 6,
        children: [
          for (final (name, set) in sets)
            if (fitting(set, fits) case final fitted when fitted.isNotEmpty)
              Semantics(
                selected: same(value, fitted),
                child: HawkButton(
                  name,
                  small: true,
                  look: same(value, fitted) ? Look.primary : Look.plain,
                  onPressed: () => onChanged(fitted),
                ),
              ),
        ],
      ),
      LayoutBuilder(
        builder: (context, box) {
          final columns = (box.maxWidth / 300).floor().clamp(1, 3);
          return Wrap(
            spacing: 18,
            runSpacing: 14,
            children: [
              for (final section in sections)
                if (section.part == null || fits(section.part!))
                  SizedBox(
                    width: (box.maxWidth - 18 * (columns - 1)) / columns,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      spacing: 4,
                      children: [Label(section.name), for (final tick in section.ticks) _tick(tick)],
                    ),
                  ),
            ],
          );
        },
      ),
    ],
  );

  Widget _tick(Tick tick) => Check(
    tick.label,
    hint: tick.hint,
    value: has(value, tick.id),
    onChanged: (on) => onChanged(ticked(value, tick.id, on: on)),
  );
}
