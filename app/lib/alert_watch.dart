import 'dart:async';

import 'package:clock/clock.dart';
import 'package:material_ui/material_ui.dart';

import 'alerts.dart';
import 'controls.dart';
import 'kept.dart';
import 'metrics.dart';
import 'notifications.dart';
import 'permissions.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// Something that just fired or cleared, shown for a while.
class AlertToast {
  AlertToast._(this.machine, this.change, this._gone);

  final Machine machine;
  final Change change;
  final Timer _gone;
}

/// Checks each machine's rules once a second while the app is open, as in
/// dashboard/src/analytics/useAlerts.ts: offline by the relay's word, the rest
/// by the numbers of the one machine that's being watched.
class AlertWatch extends ChangeNotifier {
  static const _stale = Duration(seconds: 5);
  static const _shownFor = Duration(seconds: 12);
  static const _mostShown = 5;

  final _states = <String, AlertState>{};
  final toasts = <AlertToast>[];
  List<Machine> _machines = const [];

  /// Without the relay, nothing is known of who's offline.
  bool _linked = false;
  Timer? _timer;

  String? _watched;
  bool _watching = false;
  ({Reading reading, DateTime at})? _latest;

  /// The machine a view is asked of; its numbers follow.
  set watched(String? machine) {
    if (machine == _watched) return;
    _watched = machine;
    _watching = false;
    _latest = null;
  }

  Rules rules(String machine) => kept.alerts(machine);

  void setRules(String machine, Rules rules) {
    kept.setAlerts(machine, rules);
    _run();
    notifyListeners();
  }

  List<AlertKind> active(String machine) => _states[machine]?.active ?? const [];

  void onEvent(AppEvent event) {
    switch (event) {
      case AppEvent_Machines(:final machines):
        _machines = machines;
        _linked = true;
        _states.removeWhere((id, _) => !machines.any((machine) => machine.id == id));
        _run();
      case AppEvent_Reconnecting():
        _linked = _watching = false;
      case AppEvent_Watching():
        _watching = true;
        _latest = null;
      case AppEvent_Offline() || AppEvent_Refused():
        _watching = false;
      case AppEvent_Metrics(op: MetricsOp.sample, :final data) when _watching:
        // By when it came: the machine's clock needn't agree with this one.
        if (Sample.parse(data) case final sample?) _latest = (reading: Reading.of(sample), at: clock.now());
      default:
        break;
    }
  }

  /// Only while there's something to check.
  void _run() {
    if (_machines.any((machine) => rules(machine.id).any)) {
      _timer ??= Timer.periodic(const Duration(seconds: 1), (_) => _check());
    } else {
      _timer?.cancel();
      _timer = null;
      _states.clear();
    }
  }

  void _check() {
    if (!_linked) return;
    final now = clock.now();
    var changed = false;
    for (final machine in _machines) {
      final latest = machine.id == _watched && _watching ? _latest : null;
      final state = _states.putIfAbsent(machine.id, AlertState.new);
      final before = state.active.length;
      final changes = state.check(
        rules(machine.id),
        online: machine.online,
        reading: latest == null || now.difference(latest.at) > _stale ? null : latest.reading,
        now: now,
      );
      for (final change in changes) {
        late final AlertToast toast;
        toast = AlertToast._(machine, change, Timer(_shownFor, () => dismiss(toast)));
        toasts.add(toast);
        if (change.fired && kept.notifies) {
          final about = (title: '${machine.name}: ${change.kind.label}', tag: '${machine.id} ${change.kind.name}');
          unawaited(notify(tag: about.tag, title: about.title, body: change.message, open: machine.id));
        }
      }
      changed |= changes.isNotEmpty || state.active.length != before;
    }
    while (toasts.length > _mostShown) {
      toasts.removeAt(0)._gone.cancel();
    }
    if (changed) notifyListeners();
  }

  void dismiss(AlertToast toast) {
    toast._gone.cancel();
    toasts.remove(toast);
    notifyListeners();
  }

  @override
  void dispose() {
    _timer?.cancel();
    for (final toast in toasts) {
      toast._gone.cancel();
    }
    super.dispose();
  }
}

/// Names what's firing.
class AlertTag extends StatelessWidget {
  const AlertTag(this.kinds, {super.key});

  final List<AlertKind> kinds;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: kinds.map((kind) => kind.label).join(', '),
    child: Tag(
      kinds.length == 1 ? 'Alert: ${kinds.single.label}' : '${kinds.length} alerts',
      tone: Hawk.err,
      solid: true,
    ),
  );
}

/// The latest as they fire and clear, over whatever page is open.
class AlertToasts extends StatelessWidget {
  const AlertToasts({super.key, required this.alerts, required this.onOpen});

  final AlertWatch alerts;

  /// Null where there's no going to another machine.
  final ValueChanged<Machine>? Function() onOpen;

  @override
  Widget build(BuildContext context) => SafeArea(
    child: Align(
      alignment: Alignment.bottomRight,
      child: Padding(
        // Above the status bar.
        padding: const EdgeInsets.fromLTRB(14, 14, 14, 38),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 340),
          child: ListenableBuilder(
            listenable: alerts,
            builder: (context, _) => Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: 8,
              children: [for (final toast in alerts.toasts) _toast(toast)],
            ),
          ),
        ),
      ),
    ),
  );

  Widget _toast(AlertToast toast) {
    final (kind: kind, fired: fired, message: message) = toast.change;
    final open = onOpen();
    return Semantics(
      container: true,
      liveRegion: true,
      child: Material(
        color: Hawk.raise,
        shape: Border(
          left: BorderSide(color: fired ? Hawk.err : Hawk.ok, width: 2),
          top: Hawk.hairline,
          right: Hawk.hairline,
          bottom: Hawk.hairline,
        ),
        child: Row(
          children: [
            Expanded(
              child: InkWell(
                onTap: open == null
                    ? null
                    : () {
                        alerts.dismiss(toast);
                        open(toast.machine);
                      },
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(12, 10, 4, 10),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    spacing: 3,
                    children: [
                      Text(
                        '${toast.machine.name} · ${kind.label}${fired ? '' : ' · cleared'}',
                        style: const TextStyle(fontWeight: FontWeight.w500),
                      ),
                      Text(message, style: const TextStyle(fontSize: 12, color: Hawk.fg2)),
                    ],
                  ),
                ),
              ),
            ),
            IconButton(
              onPressed: () => alerts.dismiss(toast),
              icon: const Icon(Icons.close, size: 16),
              tooltip: 'Dismiss',
            ),
          ],
        ),
      ),
    );
  }
}

/// Sets a machine's rules, as in dashboard/src/pages/Alerts.tsx. Pops them.
class AlertsDialog extends StatefulWidget {
  const AlertsDialog({super.key, required this.machine, required this.rules});

  final Machine machine;
  final Rules rules;

  @override
  State<AlertsDialog> createState() => _AlertsDialogState();
}

class _AlertsDialogState extends State<AlertsDialog> {
  late final _on = {
    for (final kind in AlertKind.values)
      if (widget.rules[kind].on) kind,
  };
  late final _limits = {
    for (final kind in AlertKind.values) kind: TextEditingController(text: '${widget.rules[kind].limit}'),
  };
  bool _notifies = kept.notifies;
  bool _forbidden = false;
  late final _seconds = TextEditingController(text: '${widget.rules[AlertKind.cpu].seconds}');

  @override
  void dispose() {
    _limits.values.forEach(_dispose);
    _dispose(_seconds);
    super.dispose();
  }

  static void _dispose(TextEditingController controller) => controller.dispose();

  /// For every machine, and at once: the system may ask first.
  Future<void> _setNotifies(bool on) async {
    final allowed = on && await allowNotifications();
    kept.notifies = allowed;
    if (!mounted) return;
    setState(() {
      _notifies = allowed;
      _forbidden = on && !allowed;
    });
  }

  /// What isn't a number is as it was; [Rules.parse] keeps it in range.
  void _save() => Navigator.pop(
    context,
    Rules.parse({
      for (final kind in AlertKind.values)
        kind.name: {
          'on': _on.contains(kind),
          'limit': int.tryParse(_limits[kind]!.text.trim()) ?? widget.rules[kind].limit,
          'seconds': int.tryParse(_seconds.text.trim()) ?? widget.rules[AlertKind.cpu].seconds,
        },
    }),
  );

  @override
  Widget build(BuildContext context) {
    final samples = widget.machine.hasMetrics && widget.machine.may('health.numbers');
    return HawkDialog(
      title: 'Alerts for ${widget.machine.name}',
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          Prose(
            'Checked by this app while it\'s open: the machine\'s numbers are end-to-end encrypted, so the relay can\'t '
            'watch them for you. CPU, memory, disk and temperature are checked while you\'re connected to the machine, '
            'or have its Analytics, Processes or Config open${samples ? '' : ', and need a share with its numbers'}. '
            'Offline is checked for every machine.',
          ),
          for (final kind in AlertKind.values) _rule(kind, enabled: samples || !kind.needsSamples),
          Check('Also as this device\'s notifications', value: _notifies, onChanged: _setNotifies),
          Text(
            _forbidden
                ? 'They\'re blocked for Hawk in this device\'s settings.'
                : Hawk.isTouch(context)
                ? 'For every machine, while the app is open. Android cuts it off a few seconds after you leave it, so '
                      'the rest comes when you\'re back.'
                : 'For every machine, while the app is open, also behind other windows.',
            style: TextStyle(fontSize: 12, color: _forbidden ? Hawk.warn : Hawk.fg2),
          ),
          HawkButton(
            'Turn all off',
            look: Look.ghost,
            small: true,
            onPressed: _on.isEmpty ? null : () => setState(_on.clear),
          ),
        ],
      ),
      actions: [
        HawkButton('Cancel', look: Look.ghost, onPressed: () => Navigator.pop(context)),
        HawkButton('Save', look: Look.primary, onPressed: _save),
      ],
    );
  }

  Widget _rule(AlertKind kind, {required bool enabled}) {
    final on = _on.contains(kind);
    const quiet = TextStyle(color: Hawk.fg2);
    Widget number(String label, TextEditingController controller, String unit, {String? before}) => Row(
      mainAxisSize: MainAxisSize.min,
      spacing: 6,
      children: [
        if (before != null) Text(before, style: quiet),
        SizedBox(
          width: 60,
          child: Entry(controller: controller, label: label, keyboard: TextInputType.number, enabled: enabled && on),
        ),
        Text(unit, style: quiet),
      ],
    );
    return Wrap(
      spacing: 10,
      runSpacing: 4,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Opacity(
          opacity: enabled ? 1 : 0.5,
          child: Check(
            kind.question,
            value: on,
            onChanged: enabled ? (on) => setState(() => on ? _on.add(kind) : _on.remove(kind)) : null,
          ),
        ),
        number('${kind.question}, in ${kind.unit}', _limits[kind]!, kind.unit),
        if (kind == AlertKind.cpu) number('CPU over that for, in seconds', _seconds, 's', before: 'for'),
      ],
    );
  }
}
