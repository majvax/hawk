import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'activity.dart';
import 'alert_watch.dart';
import 'controls.dart';
import 'enrollment.dart';
import 'fleet_view.dart';
import 'format.dart';
import 'glance.dart';
import 'live_tabs.dart';
import 'machine_settings.dart';
import 'main.dart';
import 'metrics.dart';
import 'permissions.dart';
import 'power.dart';
import 'relay.dart';
import 'sharing.dart';
import 'src/rust/api.dart';
import 'tags.dart';
import 'theme.dart';
import 'view_page.dart';
import 'widgets.dart';

enum _Tab {
  overview('Overview'),
  access('Access'),
  settings('Settings'),
  activity('Activity');

  const _Tab(this.label);

  final String label;
}

enum _Part {
  machine('This machine'),
  alerts('Alerts'),
  config('Config');

  const _Part(this.label);

  final String label;
}

/// A machine's own page, as in dashboard/src/pages/MachinePage.tsx: how it's
/// doing, who has access, its settings and what happened on it. Looking at it
/// doesn't count as watching the machine.
class MachinePage extends StatefulWidget {
  const MachinePage({
    super.key,
    required this.client,
    required this.account,
    required this.machine,
    required this.machines,
    required this.events,
    required this.alerts,
    required this.check,
    required this.opened,
    required this.installing,
    required this.onOpen,
    required this.onInstall,
    required this.onLocalAlerts,
    required this.onHome,
  });

  final Client client;
  final String account;
  final Machine machine;
  final List<Machine> machines;
  final Stream<AppEvent> events;
  final AlertWatch alerts;
  final KeyCheck? check;

  /// Its screen or the like is over the page, with a view of its own.
  final bool opened;

  /// The update it was told to install.
  final bool installing;
  final ValueChanged<Pane> onOpen;
  final ValueChanged<String> onInstall;

  /// To set what this app checks itself.
  final VoidCallback onLocalAlerts;
  final VoidCallback onHome;

  @override
  State<MachinePage> createState() => MachinePageState();
}

class MachinePageState extends State<MachinePage> {
  static const _details = {
    LiveTab.analytics: 'Analytics',
    LiveTab.processes: 'Processes',
    LiveTab.inventory: 'Hardware',
  };

  late final StreamSubscription<AppEvent> _events;
  _Tab _tab = _Tab.overview;
  _Part _part = _Part.machine;

  /// More of the overview.
  LiveTab? _detail;

  /// The page's view is up, and confirmed.
  bool _watching = false;
  bool _elevated = false;

  Machine get _machine => widget.machine;

  @override
  void initState() {
    super.initState();
    _events = widget.events.listen((event) {
      switch (event) {
        case AppEvent_Watching():
          setState(() => _watching = true);
        case AppEvent_Elevated(:final elevated):
          setState(() => _elevated = elevated);
        case AppEvent_Offline() || AppEvent_Refused() || AppEvent_Reconnecting():
          setState(() => _watching = _elevated = false);
        default:
          break;
      }
    });
  }

  @override
  void didUpdateWidget(MachinePage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.opened != widget.opened) _watching = _elevated = false;
  }

  @override
  void dispose() {
    unawaited(_events.cancel());
    super.dispose();
  }

  /// From one of the overview's details. False if it's on none.
  bool back() {
    if (_shown != _Tab.overview || _detail == null) return false;
    setState(() => _detail = null);
    return true;
  }

  List<LiveTab> get _detailsHere => [
    if (_machine.hasMetrics) ...[
      if (_machine.may('health.numbers')) LiveTab.analytics,
      if (_machine.may('health.processes')) LiveTab.processes,
      if (_machine.may('health.hardware') || _machine.may('health.programs')) LiveTab.inventory,
    ],
  ];

  List<_Part> get _parts => [
    if (_machine.fleet == null || _machine.may('machine.rename') || _machine.may('machines.remove')) _Part.machine,
    if (_machine.fleet != null) ...[
      if (_machine.mine || (_machine.hasMetrics && _machine.may('alerts.see'))) _Part.alerts,
      if (_machine.canSeeConfig) _Part.config,
    ],
  ];

  List<_Tab> get _tabs => [
    // Until it's in a fleet, there's only putting it there.
    if (_machine.fleet != null) ...[
      _Tab.overview,
      if (_machine.may('access.see') || _machine.may('access.share')) _Tab.access,
      if (_parts.isNotEmpty) _Tab.settings,
      _Tab.activity,
    ],
  ];

  _Tab get _shown => _machine.fleet == null
      ? _Tab.settings
      : _tabs.contains(_tab)
      ? _tab
      : _Tab.overview;

  void _say(String text) => ScaffoldMessenger.of(context)
    ..clearSnackBars()
    ..showSnackBar(SnackBar(content: Text(text)));

  Future<void> _power() async {
    if (!_elevated) {
      final code = await showDialog<String>(context: context, builder: (_) => const CodeDialog());
      if (code == null) return;
      try {
        await widget.client.stepUp(code: code);
      } catch (error) {
        if (mounted) _say(describe(error));
        return;
      }
      if (!mounted) return;
    }
    final chosen = await showDialog<Object>(
      context: context,
      builder: (_) => PowerDialog(machine: _machine, keys: false),
    );
    if (chosen is! Power || !mounted) return;
    // It may have gone while the question was up.
    if (!_watching) return _say('The machine isn\'t connected right now.');
    widget.client.power(action: chosen.action);
    _say(chosen.sent(_machine.name));
  }

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final wide = MediaQuery.sizeOf(context).width >= Hawk.wide;
    final tab = _shown;
    final detail = _detailsHere.contains(_detail) ? _detail : null;
    final parts = _parts;
    final part = parts.contains(_part) ? _part : parts.firstOrNull;
    final live = switch (tab) {
      _Tab.overview => detail ?? LiveTab.overview,
      _Tab.settings when part == _Part.alerts => LiveTab.alerts,
      _Tab.settings when part == _Part.config => LiveTab.config,
      _ => LiveTab.none,
    };
    final Widget? body = switch (tab) {
      _Tab.access => SharingPanel(client: widget.client, machine: _machine),
      _Tab.activity => ActivityList(client: widget.client, machine: _machine.id),
      _Tab.settings when part == _Part.machine => MachineSettings(
        client: widget.client,
        account: widget.account,
        machine: _machine,
        check: widget.check,
      ),
      _ => null,
    };
    return SingleChildScrollView(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ..._head(wide: wide),
          if (_tabs.length > 1)
            HawkTabs(
              tabs: [for (final tab in _tabs) (tab, tab.label)],
              selected: tab,
              onSelect: (tab) => setState(() => _tab = tab),
            ),
          if (tab == _Tab.overview && detail != null) _line([_backTo(), _detailPicker(detail)]),
          if (tab == _Tab.settings && parts.length > 1)
            _line([
              Segmented(
                options: [for (final part in parts) (part, part.label)],
                value: part!,
                onChanged: (part) => setState(() => _part = part),
              ),
            ]),
          if (tab != _Tab.activity && tab != _Tab.access)
            if (_hint case final hint?)
              Padding(
                padding: const EdgeInsets.fromLTRB(14, 14, 14, 0),
                child: Text(hint, style: const TextStyle(color: Hawk.fg2, height: 1.5)),
              ),
          if (body != null) Padding(padding: const EdgeInsets.all(14), child: body),
          // One view for all that the machine itself tells, whatever the tab.
          if (!widget.opened && _machine.fleet != null)
            Padding(
              // Whatever comes and goes above it.
              key: const ValueKey('live'),
              padding: EdgeInsets.all(live == LiveTab.overview || live == LiveTab.none ? 0 : 14),
              child: LiveTabs(
                client: widget.client,
                machine: _machine,
                events: widget.events,
                tab: live,
                sampling: widget.alerts.rules(_machine.id).needSamples,
                onLocalAlerts: widget.onLocalAlerts,
                overview: (metrics, note) => GlancePane(
                  machine: _machine,
                  metrics: metrics,
                  note: note,
                  details: _detailsHere,
                  facts: _facts,
                  onDetail: (detail) => setState(() => _detail = detail),
                ),
              ),
            ),
          // Without its own alerts, there are still those of this app.
          if (tab == _Tab.overview && detail == null && !parts.contains(_Part.alerts))
            _line(top: true, [
              const Text('This app can warn you while it runs.', style: TextStyle(color: Hawk.fg2)),
              HawkButton('Alerts', small: true, onPressed: widget.onLocalAlerts),
            ]),
        ],
      ),
    );
  }

  static Widget _line(List<Widget> children, {bool top = false}) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
    decoration: BoxDecoration(
      border: top ? const Border(top: Hawk.hairline) : const Border(bottom: Hawk.hairline),
    ),
    child: Wrap(
      alignment: WrapAlignment.spaceBetween,
      crossAxisAlignment: WrapCrossAlignment.center,
      spacing: 12,
      runSpacing: 8,
      children: children,
    ),
  );

  Widget _backTo() => HawkButton('‹ Overview', small: true, look: Look.ghost, onPressed: back);

  Widget _detailPicker(LiveTab detail) => Segmented(
    options: [for (final one in _detailsHere) (one, _details[one]!)],
    value: detail,
    onChanged: (detail) => setState(() => _detail = detail),
  );

  List<Widget> _head({required bool wide}) {
    final panes = [
      if (_machine.canView) (Pane.screen, 'Connect'),
      if (_machine.canShell) (Pane.terminal, 'Terminal'),
      if (_machine.canUseFiles) (Pane.files, 'Files'),
    ];
    final buttons = [
      for (final (index, (pane, name)) in panes.indexed)
        HawkButton(
          name,
          look: index == 0 ? Look.accent : Look.plain,
          onPressed: _machine.online ? () => widget.onOpen(pane) : null,
        ),
      if (_watching && !widget.opened && Power.of(_machine).isNotEmpty) HawkButton('Power', onPressed: _power),
    ];
    final status = [
      statusOf(_machine),
      if (!_machine.online && _machine.lastSeen != null) 'seen ${formatAgo(_machine.lastSeen!)}',
    ].join(', ');
    final firing = widget.alerts.active(_machine.id);
    return [
      Padding(
        padding: EdgeInsets.fromLTRB(wide ? 6 : 4, 8, 14, 8),
        child: Row(
          spacing: 8,
          children: [
            IconButton(onPressed: widget.onHome, icon: const Icon(Icons.arrow_back, size: 20), tooltip: 'Machines'),
            Expanded(
              child: Row(
                spacing: 8,
                children: [
                  Flexible(
                    child: Text(
                      _machine.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: Theme.of(context).textTheme.titleLarge,
                    ),
                  ),
                  Dot(toneOf(_machine)),
                  Text(status, style: const TextStyle(fontSize: 12, color: Hawk.fg2)),
                  if (firing.isNotEmpty) AlertTag(firing),
                ],
              ),
            ),
            if (wide) ...buttons,
          ],
        ),
      ),
      if (!wide && buttons.isNotEmpty)
        Padding(
          padding: const EdgeInsets.fromLTRB(14, 0, 14, 10),
          child: Wrap(spacing: 8, runSpacing: 8, children: buttons),
        ),
      if (_machine.update case final update?)
        _line(top: true, [
          Text.rich(
            TextSpan(
              text: 'Hawk $update is out ',
              children: [
                TextSpan(
                  text: '(it has ${_machine.version ?? 'an older one'})',
                  style: const TextStyle(color: Hawk.fg2),
                ),
              ],
            ),
          ),
          Tooltip(
            message: 'The machine checks the release\'s signature before installing it, then restarts its agent',
            child: HawkButton(
              widget.installing ? 'Installing…' : 'Update to $update',
              look: Look.accent,
              small: true,
              onPressed: widget.installing || !_machine.online ? null : () => widget.onInstall(update),
            ),
          ),
        ]),
    ];
  }

  String? get _hint => switch (_machine) {
    Machine(fleet: null) => 'It isn\'t in a fleet yet, so nobody has access to it, you included.',
    Machine(online: false) => 'It connects by itself once it\'s on and has a network.',
    Machine(hasScreen: false) => 'This machine has no screen.',
    Machine(canView: false) => 'Your access is to other things than its screen.',
    _ => null,
  };

  List<Fact> _facts(Metrics? metrics) {
    final inventory = metrics?.inventory;
    final system = inventory?.os ?? metrics?.info?.os ?? '';
    Fact? text(String label, String? value) =>
        value == null || value.isEmpty ? null : (label, Text(value, softWrap: true));
    return [
      ?text('Name on its network', _machine.hostname),
      ?text('Model', inventory?.computer),
      ?text('System', system),
      ?text('Processor', inventory?.cpu),
      if (_machine.online)
        ?text('Up for', switch (metrics?.latest?.uptime ?? uptime(_machine)?.inSeconds) {
          final seconds? => formatUptime(seconds),
          _ => null,
        })
      else
        ?text('Last seen', _machine.lastSeen == null ? 'never' : formatTime(_machine.lastSeen!)),
      ?text('Your access', _machine.access),
      if (_machine.accessEnds case final ends?) ?text('Share ends', formatTime(ends)),
      if (_machine.singleView) ?text('Share', 'One visit'),
      if (!_machine.mine) ?text('Owner', _machine.owner),
      if (_machine.watching case final watching?)
        ?text('Watching now', watching.isEmpty ? 'nobody' : watching.join(', ')),
      ?text('Hawk', _machine.version),
      if (_machine.mine) ?text('Its key', keyStorageName(_machine)),
      if (_machine.tags != null)
        ('Your tags', TagEditor(client: widget.client, machine: _machine, machines: widget.machines)),
    ];
  }
}

/// Of the dot beside its name.
Color toneOf(Machine machine) => switch (machine) {
  Machine(restarting: true) => Hawk.warn,
  Machine(online: true) => Hawk.ok,
  _ => Hawk.idle,
};

String statusOf(Machine machine) => switch (machine) {
  Machine(restarting: true) => 'Restarting',
  Machine(online: true) => 'Online',
  _ => 'Offline',
};
