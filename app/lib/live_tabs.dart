import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'analytics_pane.dart';
import 'controls.dart';
import 'inventory.dart';
import 'inventory_pane.dart';
import 'local_files.dart';
import 'machine_alerts.dart';
import 'machine_config.dart';
import 'machine_settings.dart';
import 'main.dart';
import 'metrics.dart';
import 'processes_pane.dart';
import 'recommended.dart';
import 'relay.dart';
import 'permissions.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// [none] only keeps the view, for what's beside it.
enum LiveTab { none, overview, analytics, processes, inventory, settings, alerts }

/// All of a machine's health, for whoever may see it.
List<LiveTab> healthOf(Machine machine) => [
  if (machine.hasMetrics) ...[
    if (machine.may('health.numbers')) LiveTab.analytics,
    if (machine.may('health.processes')) LiveTab.processes,
    if (machine.may('health.hardware') || machine.may('health.programs')) LiveTab.inventory,
  ],
];

/// To choose one of [healthOf].
class HealthPicker extends StatelessWidget {
  const HealthPicker({super.key, required this.machine, required this.value, required this.onChanged});

  static const _names = {LiveTab.analytics: 'Analytics', LiveTab.processes: 'Processes', LiveTab.inventory: 'Hardware'};

  final Machine machine;
  final LiveTab value;
  final ValueChanged<LiveTab> onChanged;

  @override
  Widget build(BuildContext context) => Segmented(
    options: [for (final one in healthOf(machine)) (one, _names[one]!)],
    value: value,
    onChanged: onChanged,
  );
}

/// Where a view stands: up, confirmed with a code, and whether the machine
/// tells its health.
typedef ViewState = ({bool watching, bool elevated, bool metrics});

/// What the machine itself tells: its health, its processes and its config.
/// They come over a view that's only for these, as in the dashboard: nobody is
/// told that someone watches. One serves them all, for as long as this is on the page.
class LiveTabs extends StatefulWidget {
  const LiveTabs({
    super.key,
    required this.client,
    required this.machine,
    required this.events,
    required this.tab,
    required this.onLocalAlerts,
    required VoidCallback this.onAlerts,
    required ValueNotifier<Unsaved?> this.unsaved,
    required Widget Function(Metrics?, Widget? note) this.overview,
    this.sampling = false,
  }) : over = null;

  /// Its health over a view that's there already, and stays after.
  const LiveTabs.over(
    ViewState this.over, {
    super.key,
    required this.client,
    required this.machine,
    required this.events,
    required this.tab,
    this.sampling = false,
  }) : overview = null,
       onLocalAlerts = null,
       onAlerts = null,
       unsaved = null;

  /// How that view was when this came up.
  final ViewState? over;

  final Client client;
  final Machine machine;
  final Stream<AppEvent> events;
  final LiveTab tab;

  /// To set what this app checks itself.
  final VoidCallback? onLocalAlerts;

  /// From the settings to the alerts.
  final VoidCallback? onAlerts;

  /// What there is to save of the settings.
  final ValueNotifier<Unsaved?>? unsaved;

  /// Its numbers once there are any, or why there are none.
  final Widget Function(Metrics?, Widget? note)? overview;

  /// Something else needs the machine's numbers too, whatever the tab.
  final bool sampling;

  @override
  State<LiveTabs> createState() => _LiveTabsState();
}

class _LiveTabsState extends State<LiveTabs> {
  /// The relay drops what it won't pass on without a word, and a machine can go
  /// away before it answers.
  static const _patience = Duration(seconds: 10);

  late final StreamSubscription<AppEvent> _events;
  Metrics _metrics = Metrics();
  MachineConfig? _config;

  /// By the relay, on top of Hawk's. Without it, Hawk's own still show.
  Map<String, String> _recommended = const {};
  bool _asked = false;

  /// Changes for once the view is confirmed, those sent, and what came of the
  /// last ones.
  Map<String, Object?>? _held;
  Map<String, Object?>? _sent;
  Saved? _saved;
  bool _watching = false;
  bool _elevated = false;
  bool _allowed = false;

  /// The machine sends its numbers.
  bool _subscribed = false;
  String? _notice;
  String? _note;

  /// Run while the machine's answer is waited for.
  Timer? _reading;
  Timer? _saving;
  Timer? _ending;
  Timer? _alerting;

  /// What the overview shows is asked for again, more often than its history.
  Timer? _again;
  static const _often = Duration(seconds: 5);
  static const _historyEvery = 12;

  Client get _client => widget.client;
  Machine get _machine => widget.machine;

  @override
  void initState() {
    super.initState();
    _events = widget.events.listen(_onEvent);
    if (widget.over case (:final watching, :final elevated, :final metrics)) {
      _asked = true;
      _watching = watching;
      _elevated = elevated;
      _allowed = metrics;
      _follow();
    }
    // A share for one visit is used up by this: only if they say so.
    if (_mayLook) _connect();
  }

  /// There's something it may tell.
  bool get _useful =>
      _machine.canSeeConfig ||
      (_machine.hasMetrics &&
          const [
            'health.numbers',
            'health.processes',
            'health.hardware',
            'health.programs',
            'alerts.see',
          ].any(_machine.may));

  bool get _mayLook => _machine.online && !_asked && !_machine.singleView && _useful;

  @override
  void didUpdateWidget(LiveTabs old) {
    super.didUpdateWidget(old);
    if (_mayLook) _connect();
    if (old.tab != widget.tab) {
      _note = null;
      _follow();
    } else if (old.sampling != widget.sampling) {
      _sample();
    }
  }

  @override
  void dispose() {
    _reading?.cancel();
    _saving?.cancel();
    _ending?.cancel();
    _alerting?.cancel();
    _again?.cancel();
    unawaited(_events.cancel());
    if (widget.over == null) {
      if (_asked) _client.stop();
    } else if (_subscribed && !widget.sampling) {
      _client.askMetrics(op: MetricsOp.unsubscribe);
    }
    super.dispose();
  }

  void _connect() {
    _asked = true;
    _notice = null;
    _client.watch(machine: _machine.id, wants: Wants.numbers);
  }

  /// Asks for what the shown tab needs.
  void _follow() {
    _sample();
    _again?.cancel();
    if (_glancing && _watching && _allowed) {
      _askGlance(0);
      _again = Timer.periodic(_often, (timer) => _askGlance(timer.tick));
    }
    if (_watching && widget.tab == LiveTab.settings && _machine.canSeeConfig) _readConfig();
    _askAlerts();
    _askInventory();
  }

  bool get _glancing => widget.tab == LiveTab.overview;

  void _askGlance(int tick) {
    if (_machine.may('health.processes')) _askProcesses();
    if (_machine.may('health.history') && tick % _historyEvery == 0) _askHistory(HistoryRange.last1h);
  }

  void _sample() {
    final live = _watching && _allowed && (widget.sampling || widget.tab == LiveTab.analytics || _asksFirst);
    if (live != _subscribed) {
      _subscribed = live;
      _client.askMetrics(op: live ? MetricsOp.subscribe : MetricsOp.unsubscribe);
      if (live && _machine.may('health.history')) _askHistory(HistoryRange.last5m);
    }
  }

  bool get _forAlerts => widget.tab == LiveTab.alerts;

  /// The settings say in a line what the alerts are.
  bool get _readsAlerts =>
      _forAlerts || (widget.tab == LiveTab.settings && _machine.hasMetrics && _machine.may('alerts.see'));

  /// These need its first answer to being subscribed to: it says whether it
  /// can.
  bool get _asksFirst => _readsAlerts || _glancing || widget.tab == LiveTab.inventory;

  void _askInventory() {
    final wanted = widget.tab == LiveTab.inventory || (_glancing && _machine.may('health.hardware'));
    if (wanted && _watching && _metrics.info?.inventory == true) {
      _client.askMetrics(op: MetricsOp.inventory);
    }
  }

  Future<void> _savePrograms(String csv) async {
    final name = csvName(_machine.name);
    try {
      if (await saveText(_client, name, csv) && mounted) setState(() => _note = 'Saved $name.');
    } catch (error) {
      if (mounted) setState(() => _note = describe(error));
    }
  }

  void _askAlerts() {
    if (_readsAlerts && _watching && _metrics.info?.alerts == true) _client.askMetrics(op: MetricsOp.alerts);
  }

  void _saveAlerts(Json rules) {
    _client.setAlerts(rules: jsonEncode(rules));
    setState(() {
      _metrics.error = null;
      _alerting = _waiting();
    });
  }

  void _askHistory(HistoryRange range) {
    if (_watching) _client.askMetrics(op: MetricsOp.history, range: range.id);
  }

  void _readConfig() {
    _client.readConfig();
    _reading?.cancel();
    _reading = Timer(_patience, () => setState(() {}));
    unawaited(_readRecommended());
  }

  Future<void> _readRecommended() async {
    try {
      final answer = await _client.get('/api/recommended');
      if (mounted && answer is Json) setState(() => _recommended = readRecommended(answer['settings']));
    } on RelayError {
      // Hawk's own are enough.
    }
  }

  Future<void> _saveConfig(Map<String, Object?> changes) async {
    if (!_elevated && !await _unlock()) return;
    if (!mounted) return;
    setState(() {
      _note = null;
      _saved = null;
      _held = changes;
      _saving?.cancel();
      _saving = Timer(
        _patience,
        () => setState(() {
          _held = null;
          _note = 'No answer from the machine. Try again.';
        }),
      );
    });
    _send();
  }

  /// Once the view is confirmed, which the relay says when it is.
  void _send() {
    final (changes, config) = (_held, _config);
    if (changes == null || config == null || !_elevated) return;
    _held = null;
    _sent = changes;
    _client.changeConfig(change: jsonEncode({'version': config.version, 'changes': changes}));
  }

  /// The machine may tell its config again right after it saved, so it's its
  /// values that say whether it did.
  void _settle(MachineConfig config) {
    final sent = _sent;
    _sent = null;
    if (sent == null) return;
    final mine = config.settings.where((one) => sent.containsKey(one.key));
    if (mine.isNotEmpty && mine.every((one) => one.value == sent[one.key])) {
      _saved = Saved(restart: mine.any((one) => !one.live));
    }
  }

  void _end(Process process) {
    _client.endProcess(pid: process.pid, started: process.started);
    setState(() {
      _note = 'Ending ${process.name.isEmpty ? 'PID ${process.pid}' : process.name}…';
      _ending = _waiting();
    });
  }

  Timer _waiting() => Timer(_patience, () => setState(() => _note = 'No answer from the machine. Try again.'));

  static bool _runs(Timer? timer) => timer?.isActive ?? false;

  void _onEvent(AppEvent event) {
    switch (event) {
      case AppEvent_Watching(:final metrics):
        setState(() {
          _watching = true;
          _subscribed = false;
          _allowed = metrics;
          _metrics = Metrics();
          _notice = null;
          _follow();
        });
      case AppEvent_Elevated(:final elevated):
        setState(() => _elevated = elevated);
        _send();
      case AppEvent_Metrics(:final op, :final data):
        setState(() => _metrics.handle(op, data));
        if (op == MetricsOp.info) {
          _askAlerts();
          _askInventory();
        }
        if (op == MetricsOp.alertsNow || op == MetricsOp.error) _alerting?.cancel();
      case AppEvent_Config(:final config):
        final parsed = MachineConfig.parse(config);
        if (parsed == null) return;
        _reading?.cancel();
        _saving?.cancel();
        setState(() {
          _config = parsed;
          _note = null;
          _settle(parsed);
        });
      case AppEvent_ProcessEnded(:final pid, :final name, :final failure):
        _ending?.cancel();
        final process = '${name.isEmpty ? 'The process' : name} (PID $pid)';
        setState(() => _note = failure == null ? 'Ended $process.' : '$process wasn\'t ended: $failure.');
        // So that it goes from the list at once.
        _askProcesses();
      case AppEvent_Offline():
        _stopped('The machine is offline.');
      case AppEvent_Reconnecting():
        _stopped('Lost the relay. Reconnecting…');
      case AppEvent_Refused(:final reason):
        _stopped(reason);
      default:
        break;
    }
  }

  void _askProcesses() {
    if (_watching && _allowed) _client.askMetrics(op: MetricsOp.processes);
  }

  void _stopped(String notice) => setState(() {
    _notice = notice;
    _watching = _elevated = _subscribed = false;
    _config = _held = _sent = null;
    _reading?.cancel();
    _saving?.cancel();
    _ending?.cancel();
    _alerting?.cancel();
    _again?.cancel();
  });

  /// Whether the relay took the code.
  Future<bool> _unlock() async {
    final code = await showDialog<String>(context: context, builder: (_) => const CodeDialog());
    if (code == null) return false;
    try {
      await _client.stepUp(code: code);
      return true;
    } catch (error) {
      if (mounted) setState(() => _note = describe(error));
      return false;
    }
  }

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    if (widget.tab == LiveTab.none) return const SizedBox.shrink();
    if (_glancing) {
      final ready = _watching && _allowed;
      // That it's offline is said above.
      final quiet = ready || !_useful || !_machine.hasMetrics || !_machine.online;
      return widget.overview!(ready ? _metrics : null, quiet ? null : _shown());
    }
    if (!_forAlerts && widget.tab != LiveTab.settings) return _shown();
    // What's drafted of the settings stays while the alerts show.
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Offstage(offstage: _forAlerts, child: _settings()),
        if (_forAlerts) Padding(padding: const EdgeInsets.all(14), child: _alerts()),
      ],
    );
  }

  Widget _settings() => MachineSettings(
    client: _client,
    machine: _machine,
    config: _config,
    note: _machine.canSeeConfig && _config == null ? _noConfig() : null,
    byRelay: _recommended,
    alerts: _metrics.alerts,
    saving: _runs(_saving),
    saved: _saved,
    failure: _forAlerts ? null : _note,
    onSave: (changes) => unawaited(_saveConfig(changes)),
    onAlerts: _forAlerts ? null : widget.onAlerts,
    unsaved: widget.unsaved!,
  );

  Widget _noConfig() => !_watching
      ? _shown()
      : _runs(_reading)
      ? _line('Asking the machine…')
      : _line('No answer from the machine.', action: HawkButton('Try again', onPressed: () => setState(_readConfig)));

  Widget _alerts() {
    final info = _metrics.info;
    final ready = _watching && _allowed && (info?.alerts ?? false) && _metrics.alerts != null;
    return MachineAlertsPane(
      client: _client,
      machine: _machine,
      alerts: _metrics.alerts,
      note: ready ? null : _shown(),
      editable: _machine.may('alerts.change'),
      saving: _runs(_alerting),
      failure: _metrics.error ?? _note,
      onSave: _saveAlerts,
      onLocal: widget.onLocalAlerts!,
    );
  }

  Widget _shown() {
    if (!_watching) {
      if (!_machine.online && _notice == null) return _line('The machine is offline.');
      if (!_asked) {
        return _line(
          'Your access is for one visit, and connecting for this uses it.',
          action: HawkButton('Connect', look: Look.accent, onPressed: () => setState(_connect)),
        );
      }
      return _line(_notice ?? 'Connecting…');
    }
    if (!_allowed) {
      return _line('This machine\'s config has its analytics off.');
    }
    if (_forAlerts) {
      return _line(
        _metrics.info?.alerts == false
            ? 'This machine\'s Hawk can\'t watch its own numbers yet. Update it to use this.'
            : 'Asking the machine…',
      );
    }
    if (widget.tab == LiveTab.inventory) {
      final inventory = _metrics.inventory;
      if (inventory != null) {
        return InventoryPane(
          inventory: inventory,
          hardware: _machine.may('health.hardware'),
          programs: _machine.may('health.programs'),
          note: _note,
          onSave: _savePrograms,
        );
      }
      return _line(
        _metrics.info?.inventory == false
            ? 'This machine\'s Hawk can\'t tell what\'s in it yet. Update it to use this.'
            : _metrics.error ?? 'Asking the machine…',
      );
    }
    if (widget.tab == LiveTab.analytics) {
      return AnalyticsPane(metrics: _metrics, history: _machine.may('health.history'), onAsk: _askHistory);
    }
    final canEnd = _machine.canEndProcesses;
    return _under(
      canEnd && !_elevated ? 'Ending a process' : null,
      ProcessesPane(
        metrics: _metrics,
        canEnd: canEnd,
        note: _note,
        onAsk: _askProcesses,
        onEnd: _elevated && !_runs(_ending) ? _end : null,
      ),
    );
  }

  /// Below the way to confirm [what] with a code, if that needs one still.
  Widget _under(String? what, Widget child) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      if (what != null)
        Padding(
          padding: const EdgeInsets.only(bottom: 16),
          child: _line(
            '$what needs a fresh code from your authenticator.',
            action: HawkButton('Confirm', look: Look.accent, onPressed: () => unawaited(_unlock())),
          ),
        ),
      child,
    ],
  );

  Widget _line(String text, {Widget? action}) => Wrap(
    spacing: 12,
    runSpacing: 10,
    crossAxisAlignment: WrapCrossAlignment.center,
    children: [
      Text(text, style: const TextStyle(color: Hawk.fg2)),
      ?action,
    ],
  );
}
