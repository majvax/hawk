import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'activity.dart';
import 'add_machine.dart';
import 'admin_page.dart';
import 'alert_watch.dart';
import 'alerts.dart';
import 'banners.dart';
import 'controls.dart';
import 'enrollment.dart';
import 'fleet.dart';
import 'fleet_view.dart';
import 'fleets_page.dart';
import 'format.dart';
import 'live_tabs.dart';
import 'kept.dart';
import 'machine_filter.dart';
import 'machine_settings.dart';
import 'notifications.dart';
import 'main.dart';
import 'phone_alerts.dart';
import 'metrics.dart';
import 'relay.dart';
import 'saved_scripts.dart';
import 'scripts.dart';
import 'scripts_page.dart';
import 'settings_page.dart';
import 'sharing.dart';
import 'sign_in_page.dart';
import 'permissions.dart';
import 'src/rust/api.dart';
import 'tags.dart';
import 'theme.dart';
import 'two_factor.dart';
import 'view_page.dart';
import 'widgets.dart';

enum _Tab {
  analytics('Analytics', LiveTab.analytics),
  processes('Processes', LiveTab.processes),
  inventory('Inventory', LiveTab.inventory),
  config('Config', LiveTab.config),
  alerts('Alerts', LiveTab.alerts),
  activity('Activity'),
  sharing('Sharing'),
  machine('Machine');

  const _Tab(this.label, [this.live]);

  final String label;
  final LiveTab? live;
}

enum _Page {
  machines('Machines'),
  fleets('Fleets'),
  scripts('Scripts'),
  settings('Settings'),
  admin('Admin');

  const _Page(this.label);

  final String label;
}

/// The account's machines, and its settings. Keeps the connection for the view page too.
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
  Account? _account;
  _Page _page = _Page.machines;
  List<Machine> _machines = const [];
  String? _selected;
  _Tab _tab = _Tab.activity;
  bool _viewing = false;

  /// The overview's numbers, and the stretch of time it shows.
  late final _fleet = Numbers(widget.client);

  /// On the Fleets page.
  Open? _openFleet;

  /// How often a company's was made from here: the page starts over.
  int _made = 0;
  HistoryRange _range = HistoryRange.last1h;

  /// From any page: a script goes on, and its results come in.
  late final _scripts = ScriptRunner(
    widget.client,
    owners: () => kept.owners(widget.client.relay()),
    onOwnerSeen: (email, key) => tryKeeping(kept.ownerSeen(widget.client.relay(), email, key)),
    lists: () => kept.lists(widget.client.relay()),
    onListSeen: (fleet, number) => tryKeeping(kept.listSeen(widget.client.relay(), fleet, number)),
    stepUp: _stepUp,
  );

  /// The ones the account keeps.
  late final _saved = SavedScripts(widget.client);

  /// The script being written, there to come back to.
  final _script = ScriptForm();

  /// The machines looked for, in the list and the overview.
  MachineFilter _filter = const MachineFilter();

  /// Whether the window can be seen.
  bool _shown = true;

  /// The code on show, and the machine that used it.
  NewCode? _code;

  /// The fleet it's for, by name, if it was chosen.
  String? _into;
  String? _added;
  String? _addError;
  bool _adding = false;
  final _checks = <String, KeyCheck>{};

  final _alerts = AlertWatch();
  late final _toasts = OverlayEntry(
    builder: (_) => AlertToasts(alerts: _alerts, onOpen: () => _viewing ? null : _open),
  );

  /// The update each machine was told to install.
  final _installing = <String, String>{};

  @override
  void initState() {
    super.initState();
    _connect();
    unawaited(_meet());
    _alerts.addListener(_onAlerts);
    onNotificationPressed(_openPressed);
    unawaited(
      openedByNotification().then((id) {
        _toOpen = id;
        if (_machines.isNotEmpty) _openAsked();
      }),
    );
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) Overlay.of(context).insert(_toasts);
    });
    _lifecycle = AppLifecycleListener(
      onResume: widget.client.retryNow,
      // At once: nothing is built while it's hidden.
      onHide: () {
        _shown = false;
        _fleet.watch(null);
      },
      onShow: () => setState(() => _shown = true),
    );
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    unawaited(_connection?.cancel());
    unawaited(_events.close());
    _connected.dispose();
    if (_toasts.mounted) _toasts.remove();
    _toasts.dispose();
    onNotificationPressed(null);
    _alerts.dispose();
    _fleet.dispose();
    _scripts.dispose();
    _saved.dispose();
    _script.dispose();
    super.dispose();
  }

  void _onAlerts() => setState(() {});

  /// For the machines a script is for. False if they'd rather not.
  Future<bool> _stepUp() async {
    var why = 'To run a script.';
    while (true) {
      if (!mounted) return false;
      final code = await showDialog<String>(
        context: context,
        builder: (_) => CodeDialog(why: why),
      );
      if (code == null) return false;
      try {
        await widget.client.stepUp(code: code);
        return true;
      } catch (error) {
        why = describe(error);
      }
    }
  }

  void _open(Machine machine) => setState(() {
    _page = _Page.machines;
    _selected = machine.id;
  });

  /// Not out of a view of another one: its own toast is there too.
  /// What a notification asked for before the machines were there.
  String? _toOpen;

  void _openAsked() {
    if (_toOpen case final id? when mounted) _openPressed(id);
    _toOpen = null;
  }

  void _openPressed(String id) {
    if (_machine(id) case final machine? when !_viewing) _open(machine);
  }

  Future<void> _setAlerts(Machine machine) async {
    final dialog = AlertsDialog(machine: machine, rules: _alerts.rules(machine.id));
    final rules = await showDialog<Rules>(context: context, builder: (_) => dialog);
    if (rules != null && mounted) _alerts.setRules(machine.id, rules);
  }

  void _install(Machine machine, String update) {
    widget.client.installUpdate(machine: machine.id);
    setState(() => _installing[machine.id] = update);
  }

  Future<void> _meet() async {
    try {
      final account = await widget.client.get('/api/session') as Json?;
      if (mounted && account != null) setState(() => _account = Account(account));
    } catch (error) {
      // The page goes without it. If the session is over, the connection says so.
      debugPrint('Not told who this is: ${describe(error)}');
    }
  }

  Future<void> _nowHasTwoFactor() async {
    await _meet();
    widget.client.retryNow();
  }

  void _connect() {
    final relay = widget.client.relay();
    _connection = widget.client.run(owners: kept.owners(relay), lists: kept.lists(relay)).listen((event) {
      switch (event) {
        case AppEvent_Connected():
          _connected.value = true;
        case AppEvent_Reconnecting():
          _connected.value = false;
        case AppEvent_Machines(:final machines):
          setState(() => _machines = machines);
          _openAsked();
          machines.forEach(_checkKey);
        case AppEvent_OwnerSeen(:final email, :final key):
          tryKeeping(kept.ownerSeen(relay, email, key));
        case AppEvent_ListSeen(:final fleet, :final number):
          tryKeeping(kept.listSeen(relay, fleet, number));
        case AppEvent_SignedOut(:final reason, :final over):
          if (over) tryKeeping(kept.signedOut());
          _leave(reason);
        default:
          break;
      }
      _alerts.onEvent(event);
      _fleet.onEvent(event);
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
    unawaited(phoneAlerts.leave());
    try {
      await widget.client.logOut();
    } catch (error) {
      // The relay couldn't be told, but the session is forgotten here.
      debugPrint(describe(error));
    }
    _leave(null);
  }

  /// For the fleet [into], in the top one [fleet]; without those, for this
  /// account's own.
  Future<void> _add({String? fleet, String? into, String? name}) async {
    setState(() {
      _adding = true;
      _addError = null;
    });
    final client = widget.client;
    try {
      final made = await confirmed(
        context,
        client,
        () => client.newEnrollment(email: widget.account, fleet: fleet, into: into),
      );
      if (made == null || !mounted) return;
      // First: a machine that uses it is checked against it, whenever that is.
      tryKeeping(kept.codeMade(made.hash, made.code, fleet: made.fleet, into: made.into));
      final body = {'codeHash': made.hash, 'fleet': made.fleet, 'into': made.into, 'fleetBinding': made.fleetBinding};
      final answer = await confirmed(context, client, () => client.send('POST', '/api/machines/enroll', body));
      if (answer case {'expiresAt': final int expiresAt, 'relayPin': final String? pin} when mounted) {
        setState(() {
          _code = (code: made.code, hash: made.hash, expiresAt: expiresAt, pin: pin);
          _into = name ?? made.fleetName;
          _selected = null;
          _page = _Page.machines;
          _added = null;
        });
      }
    } catch (error) {
      if (mounted) setState(() => _addError = describe(error));
    } finally {
      if (mounted) setState(() => _adding = false);
    }
  }

  /// A new machine that used a code made here proves its key with it. Then
  /// it's put in the fleet the code was for with that key, and can be used.
  void _checkKey(Machine machine) {
    if (machine.fleet != null || _checks.containsKey(machine.id)) return;
    final (hash, key, proof) = (machine.enrollCode, machine.publicKey, machine.enrollProof);
    if (hash == null || key == null || proof == null) return;
    final code = kept.code(hash);
    if (code == null) return;
    final matches = widget.client.enrolledWith(code: code.code, key: key, proof: proof);
    setState(() {
      _checks[machine.id] = matches ? KeyCheck.matches : KeyCheck.mismatch;
      if (hash == _code?.hash) _added = machine.id;
    });
    if (matches) unawaited(_put(machine, key, hash, code.fleet, code.into));
  }

  Future<void> _put(Machine machine, String key, String hash, String fleet, String into) async {
    try {
      final done = await confirmed(
        context,
        widget.client,
        () async {
          await widget.client.addMachine(fleet: fleet, into: into, machine: machine.id, key: key);
          return true;
        },
        why:
            '${machine.name} connected with your code, and its key matches. Add it to the fleet, so that it can be used.',
      );
      if (done == true) tryKeeping(kept.codeDone(hash));
    } catch (error) {
      // Its Machine tab has a button to try again.
      debugPrint('Not added: ${describe(error)}');
    }
  }

  /// There's one view at a time: a tab lets go of its own first, and takes it
  /// again once the page is gone.
  Future<void> _watch(Machine machine, {Pane pane = Pane.screen}) async {
    if (_viewing) return;
    setState(() => _viewing = true);
    await WidgetsBinding.instance.endOfFrame;
    if (!mounted) return;
    _alerts.watched = machine.id;
    final page = MaterialPageRoute<void>(
      builder: (_) => ViewPage(
        client: widget.client,
        machine: machine,
        events: _events.stream,
        pane: pane,
        sampling: _alerts.rules(machine.id).needSamples,
      ),
    );
    unawaited(Navigator.push(context, page));
    await page.completed;
    if (!mounted) return;
    await WidgetsBinding.instance.endOfFrame;
    if (mounted) setState(() => _viewing = false);
  }

  static List<_Tab> _tabs(Machine machine) => [
    // Until it's in a fleet, there's only putting it there.
    if (machine.fleet != null) ...[
      if (machine.hasMetrics) ...[
        if (machine.may('health.numbers')) _Tab.analytics,
        if (machine.may('health.processes')) _Tab.processes,
        if (machine.may('health.hardware') || machine.may('health.programs')) _Tab.inventory,
      ],
      if (machine.canSeeConfig) _Tab.config,
      if (machine.mine || (machine.hasMetrics && machine.may('alerts.see'))) _Tab.alerts,
      _Tab.activity,
      if (machine.may('access.see') || machine.may('access.share')) _Tab.sharing,
    ],
    if (machine.fleet == null || machine.may('machine.rename') || machine.may('machines.remove')) _Tab.machine,
  ];

  // --- Layout ----------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final wide = MediaQuery.sizeOf(context).width >= Hawk.wide;
    final selected = _machine(_selected);
    if (!_viewing) _alerts.watched = selected?.id;
    // On a phone the machine takes the list's place, and Back brings it back.
    final setup = _account?.mfaSetupRequired ?? false;
    final admin = _account?.runsRelay ?? false;
    final overview = _page == _Page.machines && selected == null && !setup && (wide || _code == null);
    _fleet.watch(overview && _shown && !_viewing && _machines.isNotEmpty ? _range : null);
    final Widget body = switch (selected) {
      _ when setup => RequiredTwoFactor(client: widget.client, email: widget.account, onDone: _nowHasTwoFactor),
      _ when _page == _Page.admin && admin => AdminPage(client: widget.client, me: _account!, onAccountChanged: _meet),
      _ when _page == _Page.fleets => FleetsPage(
        key: ValueKey(_made),
        client: widget.client,
        account: widget.account,
        machines: _machines,
        wide: wide,
        open: _openFleet,
        onOpen: (open) => setState(() => _openFleet = open),
        onAdd: ({required fleet, required into, required name}) => _add(fleet: fleet, into: into, name: name),
      ),
      _ when _page == _Page.scripts => ScriptsPage(
        client: widget.client,
        runner: _scripts,
        saved: _saved,
        form: _script,
        machines: [
          for (final machine in _machines)
            if (_runsScripts(machine)) machine,
        ],
        wide: wide,
      ),
      _ when _page == _Page.settings => SettingsPage(
        client: widget.client,
        email: widget.account,
        account: _account,
        onAccountChanged: _meet,
        onSignOut: wide ? null : _signOut,
      ),
      _ when wide => Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Tab goes through the list, then the machine, not across them.
          SizedBox(width: 296, child: FocusTraversalGroup(child: _rail())),
          Expanded(
            child: FocusTraversalGroup(child: selected == null ? _overview(wide: true) : _pane(selected, wide: true)),
          ),
        ],
      ),
      null when _code != null => ListView(padding: EdgeInsets.zero, children: [_addMachine()]),
      null => _overview(wide: false),
      _ => _pane(selected, wide: false),
    };
    return PopScope(
      canPop: _page == _Page.machines && (wide || (selected == null && _code == null)),
      onPopInvokedWithResult: (popped, _) {
        if (popped) return;
        setState(() {
          if (_page == _Page.fleets && !wide && _openFleet != null) {
            _openFleet = null;
          } else if (_page != _Page.machines) {
            _page = _Page.machines;
          } else if (selected != null) {
            _selected = null;
          } else {
            _code = null;
          }
        });
      },
      child: Scaffold(
        backgroundColor: Hawk.rail,
        body: SafeArea(
          child: ValueListenableBuilder(
            valueListenable: _connected,
            builder: (context, connected, _) => Column(
              children: [
                _topBar(wide: wide, nav: !setup),
                if (!setup)
                  Banners(
                    client: widget.client,
                    account: _account,
                    onSettings: () => _go(_Page.settings),
                    onCompany: () => setState(() {
                      _made++;
                      _openFleet = null;
                      _page = _Page.fleets;
                    }),
                  ),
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

  Machine? _machine(String? id) => _machines.where((machine) => machine.id == id).firstOrNull;

  Widget _addMachine() => AddMachine(
    // Each code's own.
    key: ValueKey(_code!.hash),
    client: widget.client,
    code: _code!,
    into: _into,
    added: _machine(_added),
    check: _checks[_added],
    onOpen: () => setState(() {
      _code = null;
      _selected = _added;
    }),
    onMany: _page == _Page.fleets
        ? null
        : () => setState(() {
            _code = null;
            _page = _Page.fleets;
          }),
    onDone: () => setState(() => _code = null),
  );

  Widget _addButton({Look look = Look.plain, bool small = false}) =>
      HawkButton('Add machine', look: look, small: small, onPressed: _adding ? null : () => _add());

  static bool _runsScripts(Machine machine) => hasAsAny(machine.permissions, 'scripts.run');

  bool _has(_Page page) => switch (page) {
    _Page.scripts => _page == page || _machines.any(_runsScripts),
    _Page.admin => _account?.runsRelay ?? false,
    _ => true,
  };

  void _go(_Page page) => setState(() => _page = page);

  Widget _topBar({required bool wide, required bool nav}) => Bar(
    height: Hawk.isTouch(context) ? 52 : 40,
    children: [
      BarCell(
        padding: 14,
        child: Row(
          spacing: 9,
          children: [
            const Logo(size: 20),
            // A small phone has no room for it beside the pages.
            if (MediaQuery.sizeOf(context).width >= 480) const Wordmark(size: 12),
          ],
        ),
      ),
      // Sideways, where they don't all fit.
      Expanded(
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (nav)
                for (final page in _Page.values)
                  if (_has(page))
                    Semantics(
                      selected: page == _page,
                      button: true,
                      child: BarCell(
                        padding: wide ? 14 : 11,
                        color: page == _page ? Hawk.raise : null,
                        onTap: () => _go(page),
                        child: Label(page.label, style: Hawk.label.copyWith(color: page == _page ? Hawk.fg : Hawk.fg2)),
                      ),
                    ),
            ],
          ),
        ),
      ),
      if (wide)
        BarCell(
          end: true,
          padding: 14,
          child: Text(widget.account, style: Hawk.mono.copyWith(fontSize: 12, color: Hawk.fg2)),
        ),
      // On a phone it's in the settings, unless there's no way there.
      if (wide || !nav)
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

  Widget _rail() => DecoratedBox(
    decoration: const BoxDecoration(
      color: Hawk.rail,
      border: Border(right: Hawk.hairline),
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
        _filterBar(8, border: true),
        Expanded(
          child: ListView(
            padding: EdgeInsets.zero,
            children: [
              _RailItem(
                name: 'Overview',
                details: '${_machines.length} ${_machines.length == 1 ? 'machine' : 'machines'}, $_online online',
                tone: Hawk.fg2,
                selected: _selected == null,
                onTap: () => setState(() => _selected = null),
              ),
              for (final machine in _found)
                _RailItem(
                  name: machine.name,
                  details: [machine.hostname, machine.access.toLowerCase()].join('  '),
                  tone: _tone(machine),
                  dimmed: !machine.online,
                  tag: _tag(machine),
                  selected: machine.id == _selected,
                  onTap: () => setState(() => _selected = machine.id),
                ),
            ],
          ),
        ),
        Container(
          width: double.infinity,
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
          decoration: const BoxDecoration(border: Border(top: Hawk.hairline)),
          child: _filter.isEmpty
              ? Text(
                  'Machines shared with you appear here too.',
                  style: Theme.of(context).textTheme.bodySmall!.copyWith(fontSize: 11),
                )
              : _showAll(),
        ),
      ],
    ),
  );

  List<Machine> get _found => _filter.of(_machines);

  Widget _filterBar(double padding, {bool border = false}) {
    final bar = FilterBar(
      machines: _machines,
      filter: _filter,
      onChanged: (filter) => setState(() => _filter = filter),
    );
    if (!bar.isUseful) return const SizedBox.shrink();
    return Container(
      padding: EdgeInsets.all(padding),
      decoration: border ? const BoxDecoration(border: Border(bottom: Hawk.hairline)) : null,
      child: bar,
    );
  }

  Widget _showAll() => Row(
    children: [
      Expanded(
        child: Text(
          '${_found.length} of ${_machines.length} machines',
          style: Theme.of(context).textTheme.bodySmall!.copyWith(fontSize: 11),
        ),
      ),
      HawkButton('Show all', small: true, onPressed: () => setState(() => _filter = const MachineFilter())),
    ],
  );

  Widget _overview({required bool wide}) {
    final found = _found;
    return ListView(
      padding: EdgeInsets.zero,
      children: [
        if (wide && _code != null) _addMachine(),
        Container(
          height: 52,
          padding: const EdgeInsets.symmetric(horizontal: 14),
          child: Row(
            children: [
              Expanded(child: Text('Overview', style: Theme.of(context).textTheme.titleLarge)),
              _addButton(),
            ],
          ),
        ),
        ?_addFailure(),
        // The list has it where there is one.
        if (!wide) _filterBar(14),
        if (!wide && !_filter.isEmpty) Padding(padding: const EdgeInsets.fromLTRB(14, 0, 14, 14), child: _showAll()),
        if (_machines.isNotEmpty && found.isEmpty)
          const Padding(
            padding: EdgeInsets.all(14),
            child: Text('No machine matches.', style: TextStyle(color: Hawk.fg2)),
          ),
        if (found.isNotEmpty)
          FleetView(
            machines: found,
            fleet: _fleet,
            range: _range,
            onRange: (range) => setState(() => _range = range),
            tone: _tone,
            tag: _warning,
            access: _access,
            onOpen: _open,
            onConnect: (machine) => _watch(machine, pane: _first(machine)),
          ),
        if (_machines.isEmpty && _connected.value) Padding(padding: const EdgeInsets.all(14), child: _noMachines()),
      ],
    );
  }

  /// Where connecting to it leads.
  static Pane _first(Machine machine) => machine.canView
      ? Pane.screen
      : machine.canShell
      ? Pane.terminal
      : Pane.files;

  Widget? _addFailure() => switch (_addError) {
    final error? => Padding(padding: const EdgeInsets.all(14), child: ErrorNote(error)),
    null => null,
  };

  Widget _noMachines() => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 12,
    children: [
      Text('No machines yet', style: Theme.of(context).textTheme.titleMedium),
      const Text(
        'Add a machine by enrolling it with a one-time code, or ask someone on this relay to share one of theirs with '
        'your account.',
        style: TextStyle(color: Hawk.fg2, height: 1.5),
      ),
      _addButton(look: Look.primary),
    ],
  );

  Widget _pane(Machine machine, {required bool wide}) {
    final watching = machine.watching;
    final ends = machine.accessEnds;
    final tabs = _tabs(machine);
    final tab = [_tab, _Tab.activity].where(tabs.contains).firstOrNull ?? tabs.first;
    return ListView(
      padding: EdgeInsets.zero,
      children: [
        if (wide && _code != null) _addMachine(),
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
                    if (wide) _tagsOf(machine),
                  ],
                ),
              ),
              if (wide)
                Padding(
                  padding: const EdgeInsets.only(right: 8),
                  child: Row(spacing: 10, children: _alertsOf(machine)),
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
              if (machine.canUseFiles && !machine.canView && !machine.canShell)
                HawkButton(
                  'Files',
                  look: Look.accent,
                  onPressed: machine.online ? () => _watch(machine, pane: Pane.files) : null,
                ),
              if (machine.canView)
                HawkButton('Connect', look: Look.accent, onPressed: machine.online ? () => _watch(machine) : null),
            ],
          ),
        ),
        if (!wide || machine.update != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 0, 14, 10),
            child: Wrap(
              spacing: 10,
              runSpacing: 8,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                if (machine.update case final update?) _updateButton(machine, update),
                if (!wide) ..._alertsOf(machine),
              ],
            ),
          ),
        if (!wide && machine.tags != null)
          Padding(padding: const EdgeInsets.fromLTRB(14, 0, 14, 12), child: _tagsOf(machine)),
        MetricStrip([
          (label: 'Status', value: _status(machine), dot: _tone(machine)),
          if (!machine.online)
            (label: 'Last seen', value: machine.lastSeen == null ? 'never' : formatTime(machine.lastSeen!), dot: null)
          else if (uptime(machine) case final uptime?)
            (label: 'Uptime', value: formatUptime(uptime.inSeconds), dot: null),
          (label: 'Access', value: machine.access, dot: null),
          if (!machine.mine && machine.fleet != null) (label: 'Owner', value: machine.owner, dot: null),
          if (ends != null) (label: 'Share ends', value: formatTime(ends), dot: null),
          if (machine.singleView) (label: 'Share', value: 'One visit', dot: null),
          if (machine.mine) (label: 'Machine key', value: keyStorageName(machine), dot: null),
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
              sampling: _alerts.rules(machine.id).needSamples,
              onLocalAlerts: () => _setAlerts(machine),
            ),
            _Tab.activity => ActivityList(client: widget.client, machine: machine.id),
            _Tab.sharing => SharingPanel(client: widget.client, machine: machine),
            _Tab.machine => MachineSettings(
              client: widget.client,
              account: widget.account,
              machine: machine,
              check: _checks[machine.id],
            ),
            _ => const SizedBox(),
          },
        ),
      ],
    );
  }

  Widget _tagsOf(Machine machine) => Padding(
    padding: const EdgeInsets.only(top: 4),
    child: TagEditor(key: ValueKey(machine.id), client: widget.client, machine: machine, machines: _machines),
  );

  List<Widget> _alertsOf(Machine machine) => [
    if (_alerts.active(machine.id) case final firing when firing.isNotEmpty) AlertTag(firing),
    // For the others, on the tab.
    if (machine.fleet != null && !_tabs(machine).contains(_Tab.alerts))
      HawkButton('Alerts', small: true, onPressed: () => _setAlerts(machine)),
  ];

  Widget _updateButton(Machine machine, String update) {
    final installing = _installing[machine.id] == update;
    return Tooltip(
      message: 'The machine checks the release\'s signature before installing it, then restarts its agent',
      child: HawkButton(
        installing ? 'Installing…' : 'Update to $update',
        look: Look.accent,
        small: true,
        onPressed: installing || !machine.online ? null : () => _install(machine, update),
      ),
    );
  }

  String? _hint(Machine machine) => switch (machine) {
    Machine(fleet: null) => 'It isn\'t in a fleet yet, so nobody has access to it, you included.',
    Machine(online: false) => 'It connects by itself once it\'s on and has a network.',
    Machine(hasScreen: false) => 'This machine has no screen.',
    Machine(canView: false) => 'Your access is to other things than its screen.',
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

  String _access(Machine machine) => [
    machine.access,
    if (machine.accessEnds case final ends?) 'until ${formatShortTime(ends)}',
    if (machine.singleView) 'one visit',
    if (!machine.mine && machine.fleet != null) machine.owner,
  ].join(' · ');

  Widget? _tag(Machine machine) =>
      _warning(machine) ??
      switch (machine.watching) {
        [_, ...] && final watching => Tag('${watching.length} watching'),
        _ => null,
      };

  Widget? _warning(Machine machine) => switch (machine) {
    _ when _alerts.active(machine.id).isNotEmpty => AlertTag(_alerts.active(machine.id)),
    Machine(fleet: null) => const Tag('Not added', tone: Hawk.warn),
    _ => null,
  };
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
  final Widget? tag;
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
