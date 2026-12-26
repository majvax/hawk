import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'format.dart';
import 'metrics.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// Every machine at a glance, as in the dashboard's Overview
/// (dashboard/src/pages/Machines.tsx).
class MachineTable extends StatefulWidget {
  const MachineTable({
    super.key,
    required this.machines,
    required this.tone,
    required this.tag,
    required this.access,
    required this.onOpen,
    required this.onConnect,
  });

  final List<Machine> machines;
  final Color Function(Machine) tone;
  final Widget? Function(Machine) tag;
  final String Function(Machine) access;
  final ValueChanged<Machine> onOpen;
  final ValueChanged<Machine> onConnect;

  @override
  State<MachineTable> createState() => _MachineTableState();
}

class _MachineTableState extends State<MachineTable> {
  late final Timer _clock;

  @override
  void initState() {
    super.initState();
    // How long they've been up is in minutes.
    _clock = Timer.periodic(const Duration(seconds: 30), (_) => setState(() {}));
  }

  @override
  void dispose() {
    _clock.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final width = constraints.maxWidth;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _row(
            width,
            height: 30,
            machine: const Label('Machine'),
            host: const Label('Host'),
            status: const Label('Status'),
            access: const Label('Access'),
            watching: const Label('Watching'),
            action: null,
          ),
          for (final machine in widget.machines)
            Semantics(
              button: true,
              child: Material(
                type: MaterialType.transparency,
                child: InkWell(onTap: () => widget.onOpen(machine), child: _machine(width, machine)),
              ),
            ),
        ],
      );
    },
  );

  Widget _machine(double width, Machine machine) {
    const quiet = TextStyle(color: Hawk.fg2);
    final mono = Hawk.mono.copyWith(fontSize: 12, color: Hawk.fg2);
    final watching = machine.watching;
    return _row(
      width,
      height: 44,
      machine: Row(
        spacing: 9,
        children: [
          Dot(widget.tone(machine)),
          Flexible(child: _text(machine.name, const TextStyle(fontWeight: FontWeight.w500))),
          ?widget.tag(machine),
        ],
      ),
      host: _text(machine.hostname, mono),
      status: _text(presence(machine), mono.copyWith(color: machine.online ? Hawk.fg : Hawk.fg2)),
      access: _text(widget.access(machine), quiet),
      watching: _text(watching == null ? '' : (watching.isEmpty ? '—' : watching.join(', ')), quiet),
      action: machine.canView || machine.canShell
          ? HawkButton(
              machine.canView ? 'Connect' : 'Terminal',
              small: true,
              onPressed: machine.online ? () => widget.onConnect(machine) : null,
            )
          : null,
    );
  }

  static Widget _text(String text, TextStyle style) =>
      Text(text, maxLines: 1, overflow: TextOverflow.ellipsis, style: style);

  /// A narrow window has the first columns, which matter most.
  Widget _row(
    double width, {
    required double height,
    required Widget machine,
    required Widget host,
    required Widget status,
    required Widget access,
    required Widget watching,
    required Widget? action,
  }) => Container(
    height: height,
    padding: const EdgeInsets.symmetric(horizontal: 14),
    decoration: const BoxDecoration(border: Border(bottom: Hawk.hairline)),
    child: Row(
      spacing: 14,
      children: [
        Expanded(flex: 4, child: machine),
        if (width >= 760) Expanded(flex: 3, child: host),
        Expanded(flex: 2, child: status),
        if (width >= 560) Expanded(flex: 4, child: access),
        if (width >= 900) Expanded(flex: 3, child: watching),
        SizedBox(
          width: 84,
          child: Align(alignment: Alignment.centerRight, child: action),
        ),
      ],
    ),
  );
}

/// "up 3d 4h", or when it was last there.
String presence(Machine machine) {
  if (!machine.online) return machine.lastSeen == null ? 'Never connected' : 'seen ${formatAgo(machine.lastSeen!)}';
  final since = uptime(machine);
  return since == null || since.inMinutes < 1 ? 'Online' : 'up ${formatUptime(since.inSeconds)}';
}

/// How long it's been connected.
Duration? uptime(Machine machine) => switch (DateTime.tryParse(machine.connectedAt ?? '')) {
  final since? when machine.online => DateTime.now().difference(since),
  _ => null,
};
