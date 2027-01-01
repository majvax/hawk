import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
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
import 'kept.dart';
import 'machine_filter.dart';
import 'machine_groups.dart';
import 'machine_page.dart';
import 'machine_settings.dart' show removing;
import 'notifications.dart';
import 'main.dart';
import 'phone_alerts.dart';
import 'metrics.dart';
import 'relay.dart';
import 'saved_scripts.dart';
import 'scripts.dart';
import 'scripts_page.dart';
import 'settings_page.dart';
import 'sign_in_page.dart';
import 'permissions.dart';
import 'src/rust/api.dart';
import 'tags.dart';
import 'theme.dart';
import 'two_factor.dart';
import 'view_page.dart';
import 'widgets.dart';

/// How all of them are shown.
enum _As {
  overview('Overview'),
  list('List');

  const _As(this.label);

  final String label;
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

  /// Of the one selected, a page each.
  var _machinePage = GlobalKey<MachinePageState>();
  _As _as = _As.values.asNameMap()[kept.machinesAs] ?? _As.overview;
  GroupBy _by = GroupBy.values.asNameMap()[kept.machinesBy] ?? GroupBy.fleet;

  /// What each machine's fleet is called, and the fleets that was read of.
  Map<String, String> _names = const {};
  String? _namesOf;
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
    _select(machine.id);
  });

  /// The one whose view is open.
  String? _viewed;

  /// It was on show, and can't be used any more.
  Machine? _gone;

  void _select(String? id) {
    _gone = null;
    if (id != _selected) _machinePage = GlobalKey();
    _selected = id;
    _namesOf = null;
  }

  /// Once each time the list is come back to, and when there's a new fleet.
  Future<void> _readNames() async {
    final lists = {for (final machine in _machines) ?machine.fleet}.toList()..sort();
    if (lists.isEmpty || lists.join(' ') == _namesOf) return;
    _namesOf = lists.join(' ');
    try {
      final read = await widget.client.fleets();
      if (mounted) setState(() => _names = {for (final list in read.all) ...fleetNames(list)});
    } catch (error) {
      // They're under whose they are.
      debugPrint('The fleets\' names weren\'t read: ${describe(error)}');
    }
  }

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
          setState(() {
            // The one on show, here or in its view.
            final used = _machine(_viewed ?? _selected);
            _machines = machines;
            // It's back.
            if (_machine(_gone?.id) != null) _gone = null;
            if (used != null && _machine(used.id) == null && !removing.contains(used.id)) _gone = used;
          });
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
          _select(null);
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
    _alerts.watched = _viewed = machine.id;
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
    _viewed = null;
    if (!mounted) return;
    await WidgetsBinding.instance.endOfFrame;
    if (mounted) setState(() => _viewing = false);
  }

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
    final list = _as == _As.list;
    // The list has one stretch of time: it's for finding a machine.
    final range = list ? HistoryRange.last1h : _range;
    _fleet.watch(overview && _shown && !_viewing && _machines.isNotEmpty ? range : null);
    if (overview && list && _by == GroupBy.fleet) unawaited(_readNames());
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
      null when _code != null && !wide => ListView(padding: EdgeInsets.zero, children: [_addMachine()]),
      null => _home(wide: wide, range: range),
      _ => _pane(selected),
    };
    return PopScope(
      canPop: _page == _Page.machines && selected == null && _code == null,
      onPopInvokedWithResult: (popped, _) {
        if (popped) return;
        setState(() {
          if (_page == _Page.fleets && !wide && _openFleet != null) {
            _openFleet = null;
          } else if (_page != _Page.machines) {
            _page = _Page.machines;
          } else if (selected != null) {
            if (!(_machinePage.currentState?.back() ?? false)) _select(null);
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
      _select(_added);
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

  /// Its own button again leads back to all the machines.
  void _go(_Page page) => setState(() {
    if (page == _Page.machines && _page == page) _select(null);
    _page = page;
    _namesOf = null;
  });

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

  bool _alerting(Machine machine) => _alerts.active(machine.id).isNotEmpty;

  Widget _home({required bool wide, required HistoryRange range}) {
    final list = _as == _As.list;
    final found = _filter.of(_machines, alerting: _alerting);
    final some = _machines.isNotEmpty;
    final count = Text(
      '$_online of ${_machines.length} online',
      maxLines: 1,
      style: const TextStyle(fontSize: 12, color: Hawk.fg2),
    );
    final shownAs = Segmented(
      options: [for (final way in _As.values) (way, way.label)],
      value: _as,
      onChanged: (way) => setState(() {
        _as = way;
        kept.machinesAs = way.name;
      }),
    );
    final how = list
        ? Segmented(
            options: [for (final by in GroupBy.values) (by, by.label)],
            value: _by,
            onChanged: (by) => setState(() {
              _by = by;
              kept.machinesBy = by.name;
            }),
          )
        : Segmented(
            options: [
              for (final range in HistoryRange.values) (range, range == HistoryRange.last5m ? 'Live' : range.label),
            ],
            value: _range,
            onChanged: (range) => setState(() => _range = range),
          );
    final filters = FilterBar(
      machines: _machines,
      filter: _filter,
      alerting: _alerting,
      onChanged: (filter) => setState(() => _filter = filter),
    );
    const below = EdgeInsets.fromLTRB(14, 0, 14, 12);
    return ListView(
      padding: EdgeInsets.zero,
      children: [
        if (_gone case final gone?)
          Notice(
            'You can\'t use ${gone.name} any more. It was removed, or your access to it ended.',
            actions: [HawkButton('OK', small: true, onPressed: () => setState(() => _select(null)))],
          ),
        if (wide && _code != null) _addMachine(),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
          child: Row(
            spacing: 12,
            children: [
              Text('Machines', style: Theme.of(context).textTheme.titleLarge),
              if (some && wide) ConstrainedBox(constraints: const BoxConstraints(maxWidth: 180), child: shownAs),
              if (some) Expanded(child: count) else const Spacer(),
              if (some && wide) ...[
                if (list) const Label('Grouped by'),
                ConstrainedBox(
                  constraints: BoxConstraints(maxWidth: list ? 240 : 380),
                  child: how,
                ),
              ],
              _addButton(),
            ],
          ),
        ),
        ?_addFailure(),
        if (some && !wide) ...[
          Padding(
            padding: below,
            child: Align(alignment: Alignment.centerLeft, child: shownAs),
          ),
          Padding(
            padding: below,
            child: Align(alignment: Alignment.centerLeft, child: how),
          ),
        ],
        if (filters.isUseful) Padding(padding: below, child: filters),
        if (some && found.isEmpty)
          const Padding(
            padding: EdgeInsets.all(14),
            child: Text('No machine matches.', style: TextStyle(color: Hawk.fg2)),
          ),
        if (found.isNotEmpty)
          FleetView(
            machines: found,
            groups: list ? groupMachines(found, _by, _names) : null,
            fleet: _fleet,
            range: range,
            tone: toneOf,
            tag: _warning,
            access: _access,
            onOpen: _open,
            onConnect: (machine) => _watch(machine, pane: _first(machine)),
            onTerminal: (machine) => _watch(machine, pane: Pane.terminal),
          ),
        if (!some && _connected.value) Padding(padding: const EdgeInsets.all(14), child: _noMachines()),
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

  Widget _pane(Machine machine) => MachinePage(
    key: _machinePage,
    client: widget.client,
    machine: machine,
    machines: _machines,
    events: _events.stream,
    alerts: _alerts,
    check: _checks[machine.id],
    opened: _viewing,
    installing: machine.update != null && _installing[machine.id] == machine.update,
    onOpen: (pane) => _watch(machine, pane: pane),
    onInstall: (update) => _install(machine, update),
    onLocalAlerts: () => _setAlerts(machine),
    onHome: () => setState(() => _select(null)),
  );

  String _access(Machine machine) => [
    machine.access,
    if (machine.accessEnds case final ends?) 'until ${formatShortTime(ends)}',
    if (machine.singleView) 'one visit',
    if (!machine.mine && machine.fleet != null) machine.owner,
  ].join(' · ');

  Widget? _warning(Machine machine) => switch (machine) {
    _ when _alerts.active(machine.id).isNotEmpty => AlertTag(_alerts.active(machine.id)),
    Machine(fleet: null) => const Tag('Not added', tone: Hawk.warn),
    _ => null,
  };
}
