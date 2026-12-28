import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// What a machine calls all of its displays in one picture.
const allDisplays = 'all';

/// "Display 2" for DISPLAY2, as Windows' own settings number them.
String displayLabel(String id) {
  if (id == allDisplays) return 'All displays';
  final number = RegExp(r'^DISPLAY(\d+)$').firstMatch(id)?.group(1);
  return number == null ? id : 'Display $number';
}

/// The machine's displays, to scale and where they sit, to pick one from. Gives
/// back its id.
class DisplaysDialog extends StatelessWidget {
  const DisplaysDialog({super.key, required this.displays, required this.current});

  final List<PcDisplay> displays;
  final String current;

  @override
  Widget build(BuildContext context) => HawkDialog(
    title: 'Display',
    body: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 14,
      children: [
        const Text('Everyone watching sees the one you pick.', style: TextStyle(color: Hawk.fg2)),
        _map(context),
        HawkButton(
          displayLabel(allDisplays),
          look: current == allDisplays ? Look.accent : Look.plain,
          onPressed: () => Navigator.pop(context, allDisplays),
        ),
      ],
    ),
    actions: [HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context))],
  );

  Widget _map(BuildContext context) {
    final left = displays.map((display) => display.x).reduce(min);
    final top = displays.map((display) => display.y).reduce(min);
    final width = displays.map((display) => display.x + display.width).reduce(max) - left;
    final height = displays.map((display) => display.y + display.height).reduce(max) - top;
    return ConstrainedBox(
      // Displays above each other would make it taller than the window.
      constraints: const BoxConstraints(maxHeight: 220),
      child: Center(
        heightFactor: 1,
        child: AspectRatio(
          aspectRatio: width / height,
          child: LayoutBuilder(
            builder: (context, box) {
              final scale = box.maxWidth / width;
              return Stack(
                children: [
                  for (final display in displays)
                    Positioned(
                      left: (display.x - left) * scale,
                      top: (display.y - top) * scale,
                      width: display.width * scale,
                      height: display.height * scale,
                      child: _display(context, display),
                    ),
                ],
              );
            },
          ),
        ),
      ),
    );
  }

  Widget _display(BuildContext context, PcDisplay display) {
    final shown = display.id == current;
    final label = displayLabel(display.id);
    final color = shown ? Hawk.accent : Hawk.fg2;
    return Padding(
      padding: const EdgeInsets.all(1),
      child: Tooltip(
        message: '$label, ${display.width}×${display.height}${display.primary ? ', primary' : ''}',
        child: Semantics(
          button: true,
          selected: shown,
          label: label,
          excludeSemantics: true,
          child: Material(
            color: Hawk.base,
            shape: Border.all(color: shown ? Hawk.accent : Hawk.lineStrong),
            child: InkWell(
              onTap: () => Navigator.pop(context, display.id),
              child: Center(
                child: Text(
                  label.replaceFirst('Display ', ''),
                  overflow: TextOverflow.ellipsis,
                  style: Hawk.mono.copyWith(fontSize: 18, color: color),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
