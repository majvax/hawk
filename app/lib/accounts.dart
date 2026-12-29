import 'package:material_ui/material_ui.dart';

import 'controls.dart';
import 'widgets.dart';

/// As whom something is done on a machine, as in dashboard/src/accounts.ts:
/// `user` for whoever is signed in there, `account:NAME` for one of its
/// people's, and `system` for the one with full control.
bool isAccount(Object? value) =>
    value == 'user' || value == 'system' || (value is String && value.length > 8 && value.startsWith('account:'));

String accountOf(Object? value) => isAccount(value) ? value! as String : 'user';

/// Of one that's by name.
String? accountName(String account) => account.startsWith('account:') ? account.substring('account:'.length) : null;

/// One the machine offers. Without a name, nobody is signed in there.
typedef Offered = ({String id, String? name});

List<Offered> parseOffered(Object? value) => [
  if (value is List<Object?>)
    for (final one in value)
      if (one case {'id': final String id} when isAccount(id))
        (id: id, name: one['name'] is String ? one['name']! as String : null),
];

String accountLabel(String account, List<Offered> offered) {
  final name = offered.where((one) => one.id == account).firstOrNull?.name;
  if (account == 'user') return name == null ? 'Signed-in user' : 'Signed-in user ($name)';
  return name ?? accountName(account) ?? 'SYSTEM';
}

/// The account with full control where such a script runs.
String systemName(String language) => language == 'shell' ? 'root' : 'SYSTEM';

/// Goes after what's done: nothing for the signed-in user, which is the usual.
String asWhom(String account, String language) =>
    account == 'user' ? '' : ' as ${accountName(account) ?? systemName(language)}';

/// As which of the computer's accounts: one of those offered, or typed.
class AccountPicker extends StatefulWidget {
  const AccountPicker({
    super.key,
    required this.label,
    required this.value,
    required this.offered,
    required this.any,
    required this.onChanged,
  });

  final String label, value;
  final List<Offered> offered;

  /// One that isn't offered may be named.
  final bool any;
  final ValueChanged<String>? onChanged;

  @override
  State<AccountPicker> createState() => _AccountPickerState();
}

class _AccountPickerState extends State<AccountPicker> {
  static const _other = 'other';

  final _typed = TextEditingController();
  bool _typing = false;

  @override
  void dispose() {
    _typed.dispose();
    super.dispose();
  }

  void _settle() {
    final name = _typed.text.trim();
    setState(() => _typing = false);
    if (name.isNotEmpty) widget.onChanged?.call('account:$name');
  }

  @override
  Widget build(BuildContext context) {
    final AccountPicker(:label, :value, :offered, :any, :onChanged) = widget;
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        Select<String>(
          label: label,
          options: [
            for (final one in offered) (one.id, accountLabel(one.id, offered)),
            if (!offered.any((one) => one.id == value)) (value, accountLabel(value, offered)),
            if (any) (_other, 'Another account…'),
          ],
          value: _typing ? _other : value,
          onChanged: onChanged == null
              ? null
              : (account) {
                  _typed.clear();
                  setState(() => _typing = account == _other);
                  if (account != _other) onChanged(account);
                },
        ),
        if (_typing) AccountEntry(controller: _typed, button: 'Use', onDone: _settle),
      ],
    );
  }
}

/// The name of one of the computer's accounts.
class AccountEntry extends StatelessWidget {
  const AccountEntry({super.key, required this.controller, required this.button, required this.onDone});

  final TextEditingController controller;
  final String button;
  final VoidCallback onDone;

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    spacing: 8,
    children: [
      SizedBox(
        width: 240,
        child: Entry(
          controller: controller,
          label: 'Another of the computer\'s accounts',
          hint: r'Another: kim, or CORP\kim',
          onSubmitted: (_) => onDone(),
        ),
      ),
      ListenableBuilder(
        listenable: controller,
        builder: (context, _) =>
            HawkButton(button, small: true, onPressed: controller.text.trim().isEmpty ? null : onDone),
      ),
    ],
  );
}
