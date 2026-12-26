import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'activity.dart';
import 'controls.dart';
import 'format.dart';
import 'live_tabs.dart';
import 'kept.dart';
import 'machine_settings.dart';
import 'main.dart';
import 'sharing.dart';
import 'sign_in_page.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'view_page.dart';
import 'widgets.dart';

enum _Tab {
  analytics('Analytics', LiveTab.analytics),
  processes('Processes', LiveTab.processes),
  config('Config', LiveTab.config),
  activity('Activity'),
  sharing('Sharing'),
  machine('Machine');

  const _Tab(this.label, [this.live]);

  final String label;
  final LiveTab? live;
}

/// The account's machines. Keeps the connection for the view page too.
class MachinesPage extends StatefulWidget {
  const MachinesPage({super.key, required this.client, required this.account});

  final Client client;

  /// The email signed in with.
  final String account;

  @override
  State<MachinesPage> createState() => _MachinesPageState();
}

class _MachinesPageState extends State<MachinesPage> {
  final _events = StreamController<AppEvent>.broadcast();
  final _connected = ValueNotifier(false);
  StreamSubscription<AppEvent>? _connection;
  late final AppLifecycleListener _lifecycle;
  List<Machine> _machines = const [];
  String? _selected;
  _Tab _tab = _Tab.activity;
  bool _viewing = false;

  @override
  void initState() {
    super.initState();
    _connect();
    _lifecycle = AppLifecycleListener(onResume: widget.client.retryNow);
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    unawaited(_connection?.cancel());
    unawaited(_events.close());
    _connected.dispose();
    super.dispose();
  }

  void _connect() {
    _connection = widget.client.run(owners: kept.owners(widget.client.relay())).listen((event) {
      switch (event) {
        case AppEvent_Connected():
          _connected.value = true;
        case AppEvent_Reconnecting():
          _connected.value = false;
        case AppEvent_Machines(:final machines):
          setState(() => _machines = machines);
        case AppEvent_OwnerSeen(:final email, :final key):
          tryKeeping(kept.ownerSeen(widget.client.relay(), email, key));
        case AppEvent_SignedOut(:final reason, :final over):
          if (over) tryKeeping(kept.signedOut());
          _leave(reason);
        default:
          break;
      }
      _events.add(event);
    });
  }

  void _leave(String? reason) {
    if (!mounted) return;
    Navigator.pushAndRemoveUntil(
      context,
      MaterialPageRoute<void>(builder: (_) => SignInPage(message: reason)),
      (_) => false,
    );
  }

  Future<void> _signOut() async {
    // First, so that it's forgotten even if the app is closed now.
    tryKeeping(kept.signedOut(byThem: true));
    try {
      await widget.client.logOut();
    } catch (error) {
      // The relay couldn't be told, but the session is forgotten here.
      debugPrint(describe(error));
    }
    _leave(null);
  }

  /// There's one view at a time: a tab lets go of its own first, and takes it
  /// again once the page is gone.
  Future<void> _watch(Machine machine, {Pane pane = Pane.screen}) async {
    if (_viewing) return;
    setState(() => _viewing = true);
    await WidgetsBinding.instance.endOfFrame;
    if (!mounted) return;
    final page = MaterialPageRoute<void>(
      builder: (_) => ViewPage(client: widget.client, machine: machine, events: _events.stream, pane: pane),
    );
    unawaited(Navigator.push(context, page));
    await page.completed;
    if (!mounted) return;
    await WidgetsBinding.instance.endOfFrame;
    if (mounted) setState(() => _viewing = false);
  }

  static List<_Tab> _tabs(Machine machine) => [
    if (machine.canSeeMetrics) ...[_Tab.analytics, _Tab.processes],
    if (machine.canSeeConfig) _Tab.config,
    _Tab.activity,
    if (machine.role == 'owner') ...[_Tab.sharing, _Tab.machine],
  ];

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final wide = MediaQuery.sizeOf(context).width >= Hawk.wide;
    final selected = _machines.where((machine) => machine.id == _selected).firstOrNull;
    // On a phone the machine takes the list's place, and Back brings it back.
    final Widget body = switch (selected) {
      _ when wide => Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Tab goes through the list, then the machine, not across them.
          SizedBox(width: 296, child: FocusTraversalGroup(child: _rail(wide: true))),
          Expanded(child: FocusTraversalGroup(child: selected == null ? _overview() : _pane(selected, wide: true))),
        ],
      ),
      null => _rail(wide: false),
      _ => _pane(selected, wide: false),
    };
    return PopScope(
      canPop: wide || selected == null,
      onPopInvokedWithResult: (popped, _) {
        if (!popped) setState(() => _selected = null);
      },
      child: Scaffold(
        backgroundColor: Hawk.rail,
        body: SafeArea(
          child: ValueListenableBuilder(
            valueListenable: _connected,
            builder: (context, connected, _) => Column(
              children: [
                _topBar(wide: wide),
                Expanded(
                  child: ColoredBox(color: Hawk.base, child: body),
                ),
                _statusBar(connected: connected),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _topBar({required bool wide}) => Bar(
    height: Hawk.isTouch(context) ? 52 : 40,
    children: [
      const BarCell(padding: 14, child: Row(spacing: 9, children: [Logo(size: 20), Wordmark(size: 12)])),
      const Spacer(),
      if (wide)
        BarCell(
          end: true,
          padding: 14,
          child: Text(widget.account, style: Hawk.mono.copyWith(fontSize: 12, color: Hawk.fg2)),
        ),
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6),
        child: Center(
          child: HawkButton('Log out', look: Look.ghost, small: true, onPressed: _signOut),
        ),
      ),
    ],
  );

  Widget _statusBar({required bool connected}) {
    final encrypted = widget.client.isEncrypted();
    final text = Hawk.mono.copyWith(fontSize: 11, color: Hawk.fg2);
    Widget cell(Color? tone, String words, {bool end = false}) => BarCell(
      end: end,
      child: Row(
        spacing: 7,
        children: [
          if (tone != null) Dot(tone),
          Text(words, style: text),
        ],
      ),
    );
    return Bar(
      height: 26,
      bottom: true,
      children: [
        connected ? cell(Hawk.ok, 'Relay linked') : cell(Hawk.warn, 'Connecting…'),
        cell(null, '$_online/${_machines.length} online'),
        const Spacer(),
        cell(encrypted ? Hawk.ok : Hawk.warn, encrypted ? 'TLS' : 'No TLS', end: true),
      ],
    );
  }

  int get _online => _machines.where((machine) => machine.online).length;

  Widget _rail({required bool wide}) => DecoratedBox(
    decoration: BoxDecoration(
      color: Hawk.rail,
      border: Border(right: wide ? Hawk.hairline : BorderSide.none),
    ),
    child: Column(
      children: [
        Bar(
          height: 36,
          children: [
            const SizedBox(width: 12),
            const Expanded(
              child: Align(alignment: Alignment.centerLeft, child: Label('Machines')),
            ),
            Center(
              child: Text('$_online/${_machines.length}', style: Hawk.mono.copyWith(color: Hawk.fg3)),
            ),
            const SizedBox(width: 12),
          ],
        ),
        Expanded(
          child: ListView(
            padding: EdgeInsets.zero,
            children: [
              if (wide)
                _RailItem(
                  name: 'Overview',
                  details: '${_machines.length} ${_machines.length == 1 ? 'machine' : 'machines'}, $_online online',
                  tone: Hawk.fg2,
                  selected: _selected == null,
                  onTap: () => setState(() => _selected = null),
                ),
              for (final machine in _machines)
                _RailItem(
                  name: machine.name,
                  details: [machine.hostname, roleName(machine.role).toLowerCase()].join('  '),
                  tone: _tone(machine),
                  dimmed: !machine.online,
                  tag: _tag(machine),
                  selected: wide && machine.id == _selected,
                  onTap: () => setState(() => _selected = machine.id),
                ),
              if (!wide && _machines.isEmpty && _connected.value)
                const Padding(padding: EdgeInsets.all(16), child: _NoMachines()),
            ],
          ),
        ),
        if (wide)
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
            child: Text(
              'Machines shared with you appear here too.',
              style: Theme.of(context).textTheme.bodySmall!.copyWith(fontSize: 11),
            ),
          ),
      ],
    ),
  );

  Widget _overview() {
    final mine = _machines.where((machine) => machine.role == 'owner').length;
    return ListView(
      padding: EdgeInsets.zero,
      children: [
        Container(
          height: 52,
          padding: const EdgeInsets.symmetric(horizontal: 14),
          alignment: Alignment.centerLeft,
          child: Text('Overview', style: Theme.of(context).textTheme.titleLarge),
        ),
        MetricStrip([
          (label: 'Online', value: '$_online', dot: _online > 0 ? Hawk.ok : Hawk.idle),
          (label: 'Offline', value: '${_machines.length - _online}', dot: null),
          (label: 'Yours', value: '$mine', dot: null),
          (label: 'Shared with you', value: '${_machines.length - mine}', dot: null),
        ]),
        if (_machines.isEmpty && _connected.value) const Padding(padding: EdgeInsets.all(14), child: _NoMachines()),
      ],
    );
  }

  Widget _pane(Machine machine, {required bool wide}) {
    final watching = machine.watching;
    final ends = machine.accessEnds;
    final tabs = _tabs(machine);
    final tab = tabs.contains(_tab) ? _tab : _Tab.activity;
    return ListView(
      padding: EdgeInsets.zero,
      children: [
        Padding(
          padding: EdgeInsets.fromLTRB(wide ? 14 : 4, 8, 14, 8),
          child: Row(
            children: [
              if (!wide)
                IconButton(
                  onPressed: () => setState(() => _selected = null),
                  icon: const Icon(Icons.arrow_back, size: 20),
                  tooltip: 'Machines',
                ),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: 2,
                  children: [
                    Text(
                      machine.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: Theme.of(context).textTheme.titleLarge,
                    ),
                    Text(machine.hostname, style: Hawk.mono.copyWith(fontSize: 11.5, color: Hawk.fg3)),
                  ],
                ),
              ),
              if (machine.canShell)
                Padding(
                  padding: const EdgeInsets.only(right: 8),
                  child: HawkButton(
                    'Terminal',
                    look: machine.canView ? Look.plain : Look.accent,
                    onPressed: machine.online ? () => _watch(machine, pane: Pane.terminal) : null,
                  ),
                ),
              if (machine.canView)
                HawkButton('Connect', look: Look.accent, onPressed: machine.online ? () => _watch(machine) : null),
            ],
          ),
        ),
        MetricStrip([
          (label: 'Status', value: _status(machine), dot: _tone(machine)),
          if (!machine.online)
            (label: 'Last seen', value: machine.lastSeen == null ? 'never' : formatTime(machine.lastSeen!), dot: null),
          (label: 'Access', value: roleName(machine.role), dot: null),
          if (machine.role != 'owner') (label: 'Owner', value: machine.owner, dot: null),
          if (ends != null) (label: 'Share ends', value: formatTime(ends), dot: null),
          if (machine.singleView) (label: 'Share', value: 'One viewing', dot: null),
          if (machine.version != null) (label: 'Version', value: machine.version!, dot: null),
          if (watching != null)
            (label: 'Watching', value: watching.isEmpty ? 'nobody' : watching.join(', '), dot: null),
        ]),
        if (_hint(machine) case final hint?)
          Padding(
            padding: const EdgeInsets.all(14),
            child: Text(hint, style: const TextStyle(color: Hawk.fg2, height: 1.5)),
          ),
        if (tabs.length > 1)
          HawkTabs(
            tabs: [for (final tab in tabs) (tab, tab.label)],
            selected: tab,
            onSelect: (tab) => setState(() => _tab = tab),
          ),
        Padding(
          // Each machine's own.
          key: ValueKey(machine.id),
          padding: const EdgeInsets.all(14),
          child: switch (tab) {
            // They share one view.
            _Tab(live: final live?) when !_viewing => LiveTabs(
              client: widget.client,
              machine: machine,
              events: _events.stream,
              tab: live,
            ),
            _Tab.activity => ActivityList(client: widget.client, machine: machine.id),
            _Tab.sharing => SharingPanel(client: widget.client, machine: machine),
            _Tab.machine => MachineSettings(client: widget.client, machine: machine),
            _ => const SizedBox(),
          },
        ),
      ],
    );
  }

  String? _hint(Machine machine) => switch (machine) {
    Machine(online: false) => 'It connects by itself once it\'s on and has a network.',
    Machine(hasScreen: false) => 'This machine has a terminal and no screen.',
    Machine(canView: false) => 'Your access is to its terminal, not its screen.',
    _ => null,
  };

  Color _tone(Machine machine) => switch (machine) {
    Machine(restarting: true) => Hawk.warn,
    Machine(online: true) => Hawk.ok,
    _ => Hawk.idle,
  };

  String _status(Machine machine) => switch (machine) {
    Machine(restarting: true) => 'Restarting',
    Machine(online: true) => 'Online',
    _ => 'Offline',
  };

  Tag? _tag(Machine machine) => switch (machine.watching?.length ?? 0) {
    0 => null,
    final watching => Tag('$watching watching'),
  };
}

String roleName(String role) => switch (role) {
  'owner' => 'Owner',
  'control' => 'Can control',
  'view' => 'View only',
  'dev' => 'Shell only',
  _ => role,
};

class _NoMachines extends StatelessWidget {
  const _NoMachines();

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 6,
    children: [
      Text('No machines yet', style: Theme.of(context).textTheme.titleMedium),
      const Text(
        'Add a PC from the web dashboard, or ask someone on this server to share one of theirs with your account.',
        style: TextStyle(color: Hawk.fg2, height: 1.5),
      ),
    ],
  );
}

class _RailItem extends StatelessWidget {
  const _RailItem({
    required this.name,
    required this.details,
    required this.tone,
    required this.selected,
    required this.onTap,
    this.dimmed = false,
    this.tag,
  });

  final String name;
  final String details;
  final Color tone;
  final bool selected;
  final bool dimmed;
  final Tag? tag;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Semantics(
    selected: selected,
    button: true,
    child: Material(
      color: selected ? Hawk.raise : Colors.transparent,
      child: InkWell(
        onTap: onTap,
        child: Container(
          padding: EdgeInsets.fromLTRB(10, Hawk.isTouch(context) ? 12 : 8, 10, Hawk.isTouch(context) ? 12 : 8),
          decoration: BoxDecoration(
            border: Border(
              left: BorderSide(color: selected ? Hawk.fg : Colors.transparent, width: 2),
              bottom: Hawk.hairline,
            ),
          ),
          child: Row(
            spacing: 10,
            children: [
              Dot(tone),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: 2,
                  children: [
                    Text(
                      name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontWeight: FontWeight.w500, color: dimmed ? Hawk.fg2 : Hawk.fg),
                    ),
                    Text(
                      details,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: Hawk.mono.copyWith(fontSize: 11, color: Hawk.fg3),
                    ),
                  ],
                ),
              ),
              ?tag,
            ],
          ),
        ),
      ),
    ),
  );
}
