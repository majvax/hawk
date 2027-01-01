import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'recommended.dart';
import 'relay.dart';
import 'src/rust/api.dart';

/// What the relay recommends on top of Hawk. Without an answer, Hawk's own are
/// enough.
Future<Map<String, String>> recommendedBy(Client client) async {
  try {
    final answer = await client.get('/api/recommended');
    return readRecommended(answer is Json ? answer['settings'] : null);
  } on RelayError {
    return const {};
  }
}

/// What a machine is for (recommended.dart): it fills its settings in, to be
/// looked at and changed before anything is saved. As in
/// dashboard/src/pages/ProfilePicker.tsx.
class ProfilePicker extends StatelessWidget {
  const ProfilePicker({super.key, required this.value, required this.onPick, this.none = 'Settings of its own.'});

  /// Null for none of them, which is then called [none].
  final Profile? value;
  final ValueChanged<Profile>? onPick;
  final String none;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 8,
    children: [
      Segmented<String?>.snug(
        label: 'What it\'s for',
        options: [for (final one in profiles) (one.name, one.label)],
        value: value?.name,
        onChanged: switch (onPick) {
          final onPick? => (name) => onPick(profiles.firstWhere((one) => one.name == name)),
          null => null,
        },
      ),
      Prose(value?.about ?? none),
    ],
  );
}
