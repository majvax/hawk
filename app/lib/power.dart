import 'package:material_ui/material_ui.dart';

import 'permissions.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// What can be done to a machine, in the dashboard's words
/// (dashboard/src/pages/Power.tsx): change them together. What closes
/// apps, or that the machine may not come back from by itself, has a warning.
enum Power {
  lock(PowerAction.lock, 'Lock', null, 'power.lock'),
  signOut(PowerAction.signOut, 'Sign out', 'Signs out whoever is using it; unsaved work is lost.', 'power.sign-out'),
  sleep(PowerAction.sleep, 'Sleep', 'It can\'t be reached until someone wakes it.', 'power.sleep'),
  hibernate(PowerAction.hibernate, 'Hibernate', 'It can\'t be reached until someone turns it on.', 'power.sleep'),
  restart(PowerAction.restart, 'Restart', 'Every app is closed, saved or not.', 'power.restart'),
  shutDown(
    PowerAction.shutDown,
    'Shut down',
    'Every app is closed, and it stays off until someone turns it on.',
    'power.shut-down',
  );

  const Power(this.action, this.label, this.warning, this.permission);

  final PowerAction action;
  final String label;
  final String? warning;
  final String permission;

  String sent(String name) => switch (this) {
    lock => 'Locked $name: its sign-in screen comes up, and the session waits behind it.',
    signOut => 'Signing out of $name. The view stays, at its sign-in screen.',
    sleep => 'Putting $name to sleep. Its apps stay open; it comes back online once it\'s woken.',
    hibernate => 'Hibernating $name. Its apps stay open; it comes back online once it\'s turned on.',
    restart => 'Restarting $name. The view comes back by itself, at its sign-in screen.',
    shutDown => 'Shutting down $name.',
  };

  static List<Power> of(Machine machine) => [
    if (machine.canPower)
      for (final power in values)
        if (power != sleep || machine.canSleep)
          if (power != hibernate || machine.canHibernate)
            if (machine.may(power.permission)) power,
  ];
}

/// Gives back a [Power], or true for Ctrl+Alt+Del.
class PowerDialog extends StatefulWidget {
  const PowerDialog({super.key, required this.machine, this.keys = true});

  final Machine machine;

  /// With Ctrl+Alt+Del, for who sees what comes of it.
  final bool keys;

  @override
  State<PowerDialog> createState() => _PowerDialogState();
}

class _PowerDialogState extends State<PowerDialog> {
  /// Asked for once, and to be confirmed.
  Power? _asked;

  @override
  Widget build(BuildContext context) {
    if (_asked case final asked?) {
      return HawkDialog(
        title: '${asked.label} ${widget.machine.name}?',
        body: Text(asked.warning!, style: const TextStyle(color: Hawk.fg2)),
        actions: [
          HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context)),
          HawkButton(asked.label, look: Look.primary, onPressed: () => Navigator.pop(context, asked)),
        ],
      );
    }
    return HawkDialog(
      title: 'Power',
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 8,
        children: [
          if (widget.keys && widget.machine.canPressSas)
            HawkButton('Send Ctrl+Alt+Del', onPressed: () => Navigator.pop(context, true)),
          for (final power in Power.of(widget.machine))
            HawkButton(
              power.label,
              onPressed: () => power.warning == null ? Navigator.pop(context, power) : setState(() => _asked = power),
            ),
        ],
      ),
      actions: [HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context))],
    );
  }
}
