import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'account.dart';
import 'controls.dart';
import 'format.dart';
import 'kept.dart';
import 'main.dart';
import 'notifications.dart';
import 'phone_alerts.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

// Alerts with no app open, as in dashboard/src/analytics/machineAlerts.ts:
// change them together. A machine checks its own numbers against its owner's
// rules and asks the relay to tell them, by the ways set in Settings. That a
// machine is offline is the relay's to say. What this app checks itself while
// it's open is alerts.dart.

const _waysPath = '/api/alert-ways';

enum RuleKind {
  cpu('CPU over', '%', (1, 100)),
  memory('Memory over', '%', (1, 100)),
  disk('A drive\'s free space under', '%', (1, 99), timed: false),
  temperature('Temperature over', '°C', (20, 130));

  const RuleKind(this.question, this.unit, this.range, {this.timed = true});

  final String question;
  final String unit;
  final (int, int) range;

  /// A disk doesn't fill for a moment.
  final bool timed;
}

List<String> _names(Object? value) => value is List ? value.whereType<String>().toList() : const [];
int _whole(Object? value, int usual) => value is num ? value.round() : usual;

/// When to say something, and by which ways.
class MachineRule {
  const MachineRule({required this.on, required this.limit, required this.seconds, required this.tell});

  factory MachineRule.parse(Object? json) {
    final rule = json is Json ? json : const <String, Object?>{};
    return MachineRule(
      on: rule['enabled'] == true,
      limit: _whole(rule['limit'], 90),
      seconds: _whole(rule['seconds'], 0),
      tell: _names(rule['tell']),
    );
  }

  final bool on;
  final int limit;
  final int seconds;
  final List<String> tell;
}

typedef AlertEntry = ({DateTime at, bool fired, String message});

/// What a machine says of its own alerts.
class MachineAlerts {
  MachineAlerts(Json json)
    : rules = {for (final kind in RuleKind.values) kind: MachineRule.parse((json['rules'] as Json?)?[kind.name])},
      discreet = _names((json['rules'] as Json?)?['discreet']),
      over = (json['rules'] as Json?)?['over'] != false,
      log = [
        for (final entry in (json['log'] as List? ?? const []).whereType<Json>())
          (
            at: DateTime.fromMillisecondsSinceEpoch(_whole(entry['t'], 0)),
            fired: entry['fired'] == true,
            message: entry['message'] as String? ?? '',
          ),
      ];

  final Map<RuleKind, MachineRule> rules;

  /// The ways that aren't told what happened.
  final List<String> discreet;

  /// Whether to say when it's back to normal.
  final bool over;

  /// Newest first.
  final List<AlertEntry> log;
}

/// "Offline for 5 min · CPU over 90%": what its owner is told of. For the
/// owner, a rule that tells nobody doesn't count. [offline] is as the relay has
/// it.
String rulesText(Json? offline, MachineAlerts? alerts, {required bool owner}) {
  bool tells({required bool on, required List<String> tell}) => on && (!owner || tell.isNotEmpty);
  return [
    if (offline != null && tells(on: offline['enabled'] == true, tell: _names(offline['tell'])))
      'Offline for ${(_whole(offline['seconds'], 300) / 60).round()} min',
    for (final MapEntry(key: kind, value: rule) in (alerts?.rules ?? const {}).entries)
      if (tells(on: rule.on, tell: rule.tell))
        '${kind.question} ${rule.limit}${kind.unit == '%' ? '%' : ' ${kind.unit}'}',
  ].join(' · ');
}

enum WayKind {
  email('Email', 'To this account\'s own address.', null),
  ntfy(
    'ntfy',
    'The address of a topic. Anyone who knows it can read it, so choose a name nobody would guess.',
    'https://ntfy.sh/your-topic',
  ),
  sms('Text message', 'Your number, with its country. It gets a code to type in here.', '+33 6 12 34 56 78'),
  discord(
    'Discord',
    'In Discord: the channel\'s settings, Integrations, Webhooks, Copy webhook URL.',
    'https://discord.com/api/webhooks/…',
  ),
  slack(
    'Slack',
    'The address of an incoming webhook, from your Slack app\'s settings.',
    'https://hooks.slack.com/services/…',
  ),
  webhook('Webhook', 'Called with a POST and JSON: event, machine, message, details, at.', 'https://example.com/hook'),

  /// Not to choose: a phone adds itself.
  app('Phone app', '', null);

  const WayKind(this.label, this.about, this.example);

  final String label;
  final String about;

  /// Null where there's no address to give.
  final String? example;
}

/// One way to tell the account's owner. The relay keeps its address.
class AlertWay {
  AlertWay(Json json)
    : id = json['id']! as String,
      kind = WayKind.values.asNameMap()[json['kind']] ?? WayKind.webhook,
      name = json['name']! as String,
      host = json['host'] as String?,
      confirmed = json['confirmed'] != false,
      lastError = json['lastError'] as String?;

  final String id;
  final WayKind kind;
  final String name;
  final String? host;

  /// Not yet for a number whose code hasn't been typed in.
  final bool confirmed;
  final String? lastError;
}

Future<({List<AlertWay> ways, bool email, bool sms, bool app})> _loadWays(Client client) async {
  final view = await client.get(_waysPath) as Json?;
  return (
    ways: [for (final way in (view?['ways'] as List? ?? const []).cast<Json>()) AlertWay(way)],
    email: view?['email'] == true,
    sms: view?['sms'] == true,
    app: view?['app'] == true,
  );
}

// --- Settings ----------------------------------------------------------------

/// How this account is told about its machines. Nothing with a relay too old to
/// do it.
class AlertWaysSection extends StatefulWidget {
  const AlertWaysSection({super.key, required this.client});

  final Client client;

  @override
  State<AlertWaysSection> createState() => _AlertWaysSectionState();
}

class _AlertWaysSectionState extends State<AlertWaysSection> with Asking {
  final _name = TextEditingController();
  final _address = TextEditingController();
  final _code = TextEditingController();
  List<AlertWay>? _ways;
  bool _email = false;
  bool _sms = false;
  bool _app = false;

  /// Null where the app can't be told once it's closed.
  PhoneState? _phone;
  WayKind _kind = WayKind.ntfy;

  /// The one a test just went to.
  String? _tested;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    // Back from the system's question about the battery.
    _lifecycle = AppLifecycleListener(onResume: () => unawaited(_look()));
  }

  late final AppLifecycleListener _lifecycle;

  @override
  void dispose() {
    _lifecycle.dispose();
    _name.dispose();
    _address.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final (:ways, :email, :sms, :app) = await _loadWays(client);
      if (!mounted) return;
      setState(() {
        _ways = ways;
        _email = email;
        _sms = sms;
        _app = app;
      });
      await _look();
    } catch (_) {
      // An older relay.
    }
  }

  Future<void> _look() async {
    final phone = await phoneAlerts.state();
    if (mounted) setState(() => _phone = phone);
  }

  bool _isThisPhone(AlertWay way) => way.kind == WayKind.app && way.id == _phone?.way;

  Future<void> _addPhone(PhoneState phone) async {
    if (!await allowNotifications()) {
      setState(() => error = 'Notifications are blocked for Hawk: allow them in the phone\'s settings first.');
      return;
    }
    final way = {'kind': WayKind.app.name, 'name': phone.name};
    final added = await doing(() => client.send('POST', _waysPath, way));
    if (added case {'id': final String id, 'token': final String token}) {
      await phoneAlerts.start(way: id, relay: client.relay(), pin: kept.pin, token: token);
    }
    await _load();
  }

  Future<void> _add() async {
    final name = _name.text.trim();
    final way = {
      'kind': _kind.name,
      'name': name.isEmpty ? _kind.label : name,
      'address': _kind.example == null ? '' : _address.text.trim(),
    };
    if (!await sending('POST', _waysPath, way)) return;
    _name.clear();
    _address.clear();
    await _load();
  }

  Future<void> _test(AlertWay way) async {
    setState(() => _tested = null);
    final sent = await sending('POST', '$_waysPath/${way.id}/test');
    if (mounted && sent) setState(() => _tested = way.name);
    await _load();
  }

  Future<void> _confirm(AlertWay way) async {
    final right = await sending('POST', '$_waysPath/${way.id}/confirm', {'code': _code.text.trim()});
    _code.clear();
    if (right) await _load();
  }

  Future<void> _remove(AlertWay way) async {
    await sending('DELETE', '$_waysPath/${way.id}');
    await _load();
  }

  /// Telling this phone while the app is closed.
  List<Widget> _thisPhone(List<AlertWay> ways, PhoneState phone) {
    Widget button(String text, VoidCallback pressed, {Look look = Look.plain}) => Align(
      alignment: Alignment.centerLeft,
      child: HawkButton(text, look: look, onPressed: busy ? null : pressed),
    );
    if (!ways.any(_isThisPhone)) {
      return [
        const Prose(
          'This phone can be told directly, with the app closed. It then keeps a small connection to your relay, and '
          'no other service is involved. Android shows a quiet notification for as long.',
        ),
        button('Tell this phone', () => _addPhone(phone), look: Look.primary),
      ];
    }
    return [
      if (!phone.unlimited) ...[
        const Prose(
          'To save battery, Android holds alerts back while the phone lies still. Let Hawk run in the background to '
          'get them at once.',
        ),
        button('Allow it', () => unawaited(phoneAlerts.unlimit())),
      ],
    ];
  }

  @override
  Widget build(BuildContext context) {
    final ways = _ways;
    if (ways == null) return const SizedBox.shrink();
    return Section(
      'Alerts',
      about:
          'How to tell you that something is up with one of your machines, with no app or dashboard open. Choose what '
          'each machine tells, and by which of these, on its Alerts tab. What\'s sent is read by this relay and by the '
          'service that carries it.',
      children: [
        if (ways.isNotEmpty)
          Rows([
            for (final way in ways)
              (
                title: way.name,
                tag: Tag(way.kind.label),
                details: [
                  if (_isThisPhone(way)) 'this phone',
                  ?way.host,
                  if (!way.confirmed) 'not confirmed yet',
                  if (way.lastError case final failure?) 'the last one didn\'t get through: $failure',
                ].join('  '),
                action: Wrap(
                  spacing: 8,
                  runSpacing: 6,
                  children: [
                    if (way.confirmed) HawkButton('Test', small: true, onPressed: busy ? null : () => _test(way)),
                    HawkButton('Remove', small: true, look: Look.danger, onPressed: busy ? null : () => _remove(way)),
                  ],
                ),
              ),
          ]),
        // One at a time: the last one added is the one that has a fresh code.
        if (ways.where((way) => !way.confirmed).lastOrNull case final way?) ...[
          Field(
            label: 'The code sent to ${way.name}',
            controller: _code,
            hint: '123456',
            keyboard: TextInputType.number,
            onSubmitted: () => _confirm(way),
          ),
          Align(
            alignment: Alignment.centerLeft,
            child: HawkButton('Confirm', look: Look.primary, onPressed: busy ? null : () => _confirm(way)),
          ),
        ],
        if (_phone case final phone? when _app) ..._thisPhone(ways, phone),
        if (_tested case final name?) DoneNote('Sent to $name. It should be there in a moment.'),
        Align(
          alignment: Alignment.centerLeft,
          child: Select(
            label: 'Tell me by',
            options: [
              for (final kind in WayKind.values)
                if (switch (kind) {
                  WayKind.email => _email,
                  WayKind.sms => _sms,
                  WayKind.app => false,
                  _ => true,
                })
                  (kind, kind.label),
            ],
            value: _kind,
            onChanged: (kind) => setState(() => _kind = kind),
          ),
        ),
        Field(label: 'Name', controller: _name, hint: _kind.label, onSubmitted: _add),
        if (_kind.example case final example?)
          Field(
            label: _kind == WayKind.sms ? 'Number' : 'Address',
            controller: _address,
            hint: example,
            keyboard: _kind == WayKind.sms ? TextInputType.phone : TextInputType.url,
            onSubmitted: _add,
          ),
        Prose(_kind.about),
        if (!_email) const Prose('Email needs a relay that sends it, and an address you\'ve confirmed.'),
        if (!_sms) const Prose('Text messages need a relay that sends them.'),
        if (error case final error?) ErrorNote(error),
        Align(
          alignment: Alignment.centerLeft,
          child: HawkButton('Add', look: Look.primary, onPressed: busy ? null : _add),
        ),
      ],
    );
  }
}

// --- A machine ---------------------------------------------------------------

/// The ways to tick.
class _Tell extends StatelessWidget {
  const _Tell({required this.ways, required this.told, required this.what, required this.onChanged});

  final List<AlertWay> ways;
  final Set<String> told;

  /// For whoever can't see where these are.
  final String what;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) => Wrap(
    spacing: 16,
    runSpacing: 4,
    children: [
      if (ways.isEmpty) const Text('Nobody to tell yet.', style: TextStyle(fontSize: 12, color: Hawk.fg2)),
      for (final way in ways)
        Check(
          way.name,
          label: '$what: tell',
          value: told.contains(way.id),
          onChanged: (on) {
            on ? told.add(way.id) : told.remove(way.id);
            onChanged();
          },
        ),
    ],
  );
}

class _Number extends StatelessWidget {
  const _Number({required this.controller, required this.label, required this.unit, required this.on, this.before});

  final TextEditingController controller;
  final String label;
  final String unit;
  final bool on;
  final String? before;

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    spacing: 6,
    children: [
      if (before case final before?) Text(before, style: const TextStyle(color: Hawk.fg2)),
      SizedBox(
        width: 60,
        child: Entry(controller: controller, label: label, keyboard: TextInputType.number, enabled: on),
      ),
      Text(unit, style: const TextStyle(color: Hawk.fg2)),
    ],
  );
}

/// What isn't a number is as it was.
int _typed(TextEditingController field, int usual, (int, int) range) =>
    (int.tryParse(field.text.trim()) ?? usual).clamp(range.$1, range.$2);

/// A machine's Alerts tab. Its owner can set Offline at any time; the rest is
/// set with the machine there. It's the owner's ways that are told, so only
/// they choose among them.
class MachineAlertsPane extends StatefulWidget {
  const MachineAlertsPane({
    super.key,
    required this.client,
    required this.machine,
    required this.alerts,
    required this.note,
    required this.editable,
    required this.saving,
    required this.failure,
    required this.onSave,
    required this.onLocal,
  });

  final Client client;
  final Machine machine;

  /// Null until the machine has told; [note] says why not.
  final MachineAlerts? alerts;
  final Widget? note;
  final bool editable;
  final bool saving;

  /// Why the machine didn't take the last ones.
  final String? failure;
  final ValueChanged<Json> onSave;

  /// To set what this app checks itself.
  final VoidCallback onLocal;

  @override
  State<MachineAlertsPane> createState() => _MachineAlertsPaneState();
}

class _MachineAlertsPaneState extends State<MachineAlertsPane> with Asking {
  List<AlertWay>? _ways;

  @override
  Client get client => widget.client;

  @override
  void initState() {
    super.initState();
    if (widget.machine.mine) unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final ways = (await _loadWays(client)).ways;
      if (mounted) setState(() => _ways = [...ways.where((way) => way.confirmed)]);
    } catch (failure) {
      // An older one has nothing there.
      if (mounted) setState(() => error = 'This server can\'t pass alerts on: ${describe(failure)}');
    }
  }

  @override
  Widget build(BuildContext context) {
    final here = Block(
      'In this app',
      children: [
        const Prose('Warnings on this device while the app is open, and nowhere else.'),
        Align(
          alignment: Alignment.centerLeft,
          child: HawkButton('Set up', onPressed: widget.onLocal),
        ),
      ],
    );
    if (error case final error?) {
      return Column(crossAxisAlignment: CrossAxisAlignment.stretch, spacing: 16, children: [ErrorNote(error), here]);
    }
    final ways = _ways;
    if (ways == null && widget.machine.mine) return const Prose('Loading…');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (ways != null && ways.isEmpty)
          const Padding(
            padding: EdgeInsets.only(bottom: 16),
            child: Prose('First add a way to tell you, such as email or ntfy, under Alerts in your own Settings.'),
          ),
        if (ways != null) _Offline(client: client, machine: widget.machine, ways: ways),
        Block(
          'Its numbers',
          children: [
            Prose(
              'The machine checks these itself, whether or not anyone is connected, and tells '
              '${ways == null ? 'its owner, by the ways they chose' : 'you by the ways you choose'}.',
            ),
            if (widget.alerts case final alerts? when widget.note == null)
              _Numbers(
                alerts: alerts,
                ways: ways,
                editable: widget.editable,
                saving: widget.saving,
                failure: widget.failure,
                onSave: widget.onSave,
              )
            else
              ?widget.note,
          ],
        ),
        here,
      ],
    );
  }
}

class _Offline extends StatefulWidget {
  const _Offline({required this.client, required this.machine, required this.ways});

  final Client client;
  final Machine machine;
  final List<AlertWay> ways;

  @override
  State<_Offline> createState() => _OfflineState();
}

class _OfflineState extends State<_Offline> with Asking {
  final _minutes = TextEditingController();
  bool _loaded = false;
  bool _on = false;
  bool _over = true;
  Set<String> _tell = {};
  bool _done = false;

  @override
  Client get client => widget.client;

  String get _path => '/api/machines/${Uri.encodeComponent(widget.machine.id)}/offline-alert';

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _minutes.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final rule = await client.get(_path) as Json? ?? const {};
      if (!mounted) return;
      setState(() {
        _loaded = true;
        _on = rule['enabled'] == true;
        _over = rule['over'] != false;
        _minutes.text = '${(_whole(rule['seconds'], 300) / 60).round()}';
        _tell = _names(rule['tell']).toSet();
      });
    } catch (failure) {
      if (mounted) setState(() => error = describe(failure));
    }
  }

  Future<void> _save() async {
    final minutes = _typed(_minutes, 5, (1, 1440));
    _minutes.text = '$minutes';
    final saved = await sending('PUT', _path, {
      'enabled': _on,
      'seconds': minutes * 60,
      'tell': [
        for (final way in widget.ways)
          if (_tell.contains(way.id)) way.id,
      ],
      'over': _over,
    });
    if (mounted) setState(() => _done = saved);
  }

  void _change(VoidCallback change) => setState(() {
    _done = false;
    change();
  });

  @override
  Widget build(BuildContext context) => Block(
    'Offline',
    children: [
      const Prose('The server notices this one, so it can be changed while the machine is off.'),
      if (_loaded) ...[
        Wrap(
          spacing: 10,
          runSpacing: 4,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Check('Offline for', value: _on, onChanged: (on) => _change(() => _on = on)),
            _Number(controller: _minutes, label: 'Offline for, in minutes', unit: 'min', on: _on),
          ],
        ),
        if (_on)
          Padding(
            padding: const EdgeInsets.only(left: 24),
            child: _Tell(ways: widget.ways, told: _tell, what: 'Offline', onChanged: () => _change(() {})),
          ),
        Check('Tell me when it\'s back, too', value: _over, onChanged: (on) => _change(() => _over = on)),
        Align(
          alignment: Alignment.centerLeft,
          child: HawkButton(busy ? 'Saving…' : 'Save', look: Look.primary, onPressed: busy ? null : _save),
        ),
      ],
      if (_done) const DoneNote('Saved.'),
      if (error case final error?) ErrorNote(error),
    ],
  );
}

class _Numbers extends StatefulWidget {
  const _Numbers({
    required this.alerts,
    required this.ways,
    required this.editable,
    required this.saving,
    required this.failure,
    required this.onSave,
  });

  final MachineAlerts alerts;

  /// Null for all but the owner.
  final List<AlertWay>? ways;
  final bool editable;
  final bool saving;
  final String? failure;
  final ValueChanged<Json> onSave;

  @override
  State<_Numbers> createState() => _NumbersState();
}

class _NumbersState extends State<_Numbers> {
  final _limits = {for (final kind in RuleKind.values) kind: TextEditingController()};
  final _seconds = {for (final kind in RuleKind.values) kind: TextEditingController()};
  final _on = <RuleKind>{};
  final _tell = <RuleKind, Set<String>>{};
  final _discreet = <String>{};
  bool _over = true;

  /// The machine has what's shown.
  bool _done = false;

  @override
  void initState() {
    super.initState();
    _show();
  }

  @override
  void didUpdateWidget(_Numbers old) {
    super.didUpdateWidget(old);
    if (old.alerts == widget.alerts) return;
    _show();
    _done = old.saving;
  }

  @override
  void dispose() {
    for (final field in [..._limits.values, ..._seconds.values]) {
      field.dispose();
    }
    super.dispose();
  }

  void _show() {
    final alerts = widget.alerts;
    _on.clear();
    for (final MapEntry(key: kind, value: rule) in alerts.rules.entries) {
      if (rule.on) _on.add(kind);
      _limits[kind]!.text = '${rule.limit}';
      _seconds[kind]!.text = '${rule.seconds}';
      _tell[kind] = rule.tell.toSet();
    }
    _discreet
      ..clear()
      ..addAll(alerts.discreet);
    _over = alerts.over;
  }

  /// Without ways that have since been removed: the machine can't know.
  List<String> _known(Set<String> ids) => switch (widget.ways) {
    null => [...ids],
    final ways => [
      for (final way in ways)
        if (ids.contains(way.id)) way.id,
    ],
  };

  void _save() {
    setState(() => _done = false);
    widget.onSave({
      for (final MapEntry(key: kind, value: rule) in widget.alerts.rules.entries)
        kind.name: {
          'enabled': _on.contains(kind),
          'limit': _typed(_limits[kind]!, rule.limit, kind.range),
          'seconds': _typed(_seconds[kind]!, rule.seconds, (kind.timed ? 1 : 0, 3600)),
          'tell': _known(_tell[kind]!),
        },
      'discreet': _known(_discreet),
      'over': _over,
    });
  }

  void _change(VoidCallback change) => setState(() {
    _done = false;
    change();
  });

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 8,
    children: [
      for (final kind in RuleKind.values) ...[
        Wrap(
          spacing: 10,
          runSpacing: 4,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Check(
              kind.question,
              value: _on.contains(kind),
              onChanged: widget.editable ? (on) => _change(() => on ? _on.add(kind) : _on.remove(kind)) : null,
            ),
            _Number(
              controller: _limits[kind]!,
              label: '${kind.question}, in ${kind.unit}',
              unit: kind.unit,
              on: widget.editable && _on.contains(kind),
            ),
            if (kind.timed)
              _Number(
                controller: _seconds[kind]!,
                label: '${kind.question}: for how many seconds',
                unit: 's',
                before: 'for',
                on: widget.editable && _on.contains(kind),
              ),
          ],
        ),
        if (widget.ways case final ways? when _on.contains(kind))
          Padding(
            padding: const EdgeInsets.only(left: 24, bottom: 4),
            child: _Tell(ways: ways, told: _tell[kind]!, what: kind.question, onChanged: () => _change(() {})),
          ),
      ],
      Check(
        '${widget.ways == null ? 'Say' : 'Tell me'} when it\'s back to normal, too',
        value: _over,
        onChanged: widget.editable ? (on) => _change(() => _over = on) : null,
      ),
      if (widget.ways case final ways? when ways.isNotEmpty) ...[
        const Label('Without details'),
        _Tell(ways: ways, told: _discreet, what: 'Without details', onChanged: () => _change(() {})),
        const Prose('These only hear that the machine needs attention, not why.'),
      ],
      if (widget.editable)
        HawkButton(
          widget.saving ? 'Saving…' : 'Save on the machine',
          look: Look.primary,
          onPressed: widget.saving ? null : _save,
        ),
      if (_done) const DoneNote('The machine has it.'),
      if (widget.failure case final failure?) ErrorNote(failure),
      const Label('What happened'),
      if (widget.alerts.log.isEmpty) const Prose('Nothing so far.'),
      for (final entry in widget.alerts.log)
        Container(
          padding: const EdgeInsets.only(left: 10),
          decoration: BoxDecoration(
            border: Border(left: BorderSide(color: entry.fired ? Hawk.err : Hawk.ok, width: 2)),
          ),
          child: Wrap(
            spacing: 14,
            children: [
              Text(formatTime(entry.at.millisecondsSinceEpoch ~/ 1000), style: const TextStyle(color: Hawk.fg2)),
              Text(entry.message),
            ],
          ),
        ),
    ],
  );
}
