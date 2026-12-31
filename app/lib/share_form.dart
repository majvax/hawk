import 'package:material_ui/material_ui.dart';

import 'access.dart';
import 'controls.dart';
import 'groups.dart';
import 'main.dart';
import 'people.dart';
import 'permission_picker.dart';
import 'permissions.dart';
import 'proposals.dart';
import 'relay.dart';
import 'src/rust/api.dart';
import 'theme.dart';
import 'widgets.dart';

/// A machine to share. [machine] is null if it isn't in this account's list.
typedef Target = ({String id, String name, Machine? machine});

/// Whether it has a part: one that isn't known has what there is.
bool hasPartOf(Target target, String part) => target.machine?.hasPart(part) ?? true;

/// Giving one person access to one machine, or to several alike: whose account,
/// what they may do and for how long. Each machine's is a change of its own to
/// the fleet's list, signed here. As in dashboard/src/pages/ShareForm.tsx.
class ShareForm extends StatefulWidget {
  const ShareForm({
    super.key,
    required this.client,
    required this.fleet,
    required this.targets,
    required this.onChanged,
    required this.onDone,
    this.before,
    this.person,
    this.already = const [],
    this.actions = const [],
  });

  final Client client;
  final Fleet fleet;

  /// More than one are to choose from.
  final List<Target> targets;

  /// What it's in place of.
  final Share? before;

  /// Their address, if that's not to be asked.
  final String? person;

  /// What groups give them there.
  final List<String> already;

  /// Beside the button.
  final List<Widget> actions;

  /// Reads the list again.
  final Future<void> Function() onChanged;
  final ValueChanged<Made> onDone;

  @override
  State<ShareForm> createState() => _ShareFormState();
}

class _ShareFormState extends State<ShareForm> {
  /// How many machines are listed before there's something to find them by.
  static const _shown = 50;

  late final _email = TextEditingController(text: widget.person ?? widget.before?.address);
  final _find = TextEditingController();
  late Set<String> _chosen = {if (widget.targets.length == 1) widget.targets.single.id};
  late List<String>? _permissions = widget.before?.permissions;
  late Term _term = switch (widget.before) {
    null => const Term(),
    Share(:final from, :final until) => Term.asItIs((from: from, until: until)),
  };
  late bool _once = widget.before?.once ?? false;
  String? _error;
  KeyChanged? _changed;
  bool _busy = false;

  Fleet get _fleet => widget.fleet;
  Client get _client => widget.client;
  String get _address => _email.text.trim().toLowerCase();

  List<Target> get _on => [
    for (final target in widget.targets)
      if (_chosen.contains(target.id)) target,
  ];

  bool _fits(String part) => (_on.isEmpty ? widget.targets : _on).any((target) => hasPartOf(target, part));

  List<String>? get _most =>
      _fleet.mine || _on.isEmpty ? null : _fleet.mostAt([for (final target in _on) 'machine:${target.id}']);

  List<String> get _may => _permissions ?? firstSet(_fits, most: _most);

  @override
  void initState() {
    super.initState();
    for (final text in [_email, _find]) {
      text.addListener(() => setState(() {}));
    }
  }

  @override
  void dispose() {
    _email.dispose();
    _find.dispose();
    super.dispose();
  }

  Share _share(String machine, {required String person, required Limits limits, required String Function() newId}) {
    // One for each person on each machine: another takes its place.
    final before = widget.before ?? _fleet.shareWith(_address, machine);
    return Share(
      id: before?.id ?? newId(),
      person: person,
      address: _address,
      permissions: _may,
      from: limits.from,
      until: limits.until,
      once: _once,
      used: false,
    );
  }

  Future<void> _submit() async {
    final on = _on;
    final Limits limits;
    try {
      limits = _term.limits;
      if (_address.isEmpty) throw 'Enter the email of their account.';
      if (_may.isEmpty) throw 'Choose what they may do.';
      if (on.isEmpty) throw 'Choose at least one machine.';
      for (final Target(:id, :name) in on) {
        final before = widget.before ?? _fleet.shareWith(_address, id);
        final given = (permissions: _may, covers: ['machine:$id']);
        final was = before == null ? null : _fleet.group(before.id)?.given;
        if (!_fleet.gives('access.share', before?.id, [was, given], limits.until)) {
          throw 'That\'s more than you have on $name yourself, or for longer.';
        }
      }
    } catch (error) {
      return setState(() => _error = describe(error));
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    var done = 0;
    var made = Made.now;
    try {
      final (address: _, :key) = await personBy(_client, _address);
      if (key == _fleet.owner) throw 'That\'s the fleet\'s owner, who may do everything already.';
      for (final target in on) {
        if (!mounted) return;
        final share = _share(target.id, person: key, limits: limits, newId: _client.newId);
        final one = await confirmed(
          context,
          _client,
          () => _client.share(fleet: _fleet.id, machine: target.id, share: share),
        );
        // They closed what asks for a code.
        if (one == null) break;
        if (one == Made.proposed) made = one;
        done++;
      }
      if (done > 0) await widget.onChanged();
      if (!mounted) return;
      if (done == on.length) return widget.onDone(made);
      _left(on, done, null);
    } catch (error) {
      if (done > 0) await widget.onChanged();
      if (mounted) _left(on, done, error);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// It stopped halfway: what's left stays ticked.
  void _left(List<Target> on, int done, Object? error) => setState(() {
    _chosen = {for (final target in on.skip(done)) target.id};
    if (error is KeyChanged) _changed = error;
    _error = [
      if (done > 0) 'Done for $done of ${on.length} machines, and not for those still ticked.',
      if (error != null) describe(error),
    ].join(' ');
    if (_error!.isEmpty) _error = null;
  });

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    spacing: 14,
    children: [
      if (widget.person == null && widget.before == null)
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Field(
            label: 'Their account\'s email',
            hint: 'name@example.com',
            controller: _email,
            keyboard: TextInputType.emailAddress,
            last: true,
            onSubmitted: _submit,
          ),
        ),
      if (widget.targets.length > 1) _targets(),
      const Label('What they may do'),
      PermissionPicker(
        value: _may,
        fits: _fits,
        most: _most,
        onChanged: (permissions) => setState(() => _permissions = permissions),
      ),
      if (_may.isNotEmpty && _may.every((one) => has(widget.already, one)))
        const Prose('Their groups give them all of this already. Shared too, they keep it if they leave those.'),
      TermFields(
        _term,
        onChanged: (term) => setState(() => _term = term),
        more: [Check('One visit only', value: _once, onChanged: (on) => setState(() => _once = on))],
      ),
      _takesAnother(),
      if (_error case final error?) ErrorNote(error),
      if (_changed case final changed?)
        KeyChangedBlock(
          changed,
          client: _client,
          onDone: (trusted) => setState(() {
            _changed = null;
            if (trusted) _error = null;
          }),
        ),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          HawkButton(
            _busy
                ? 'Signing…'
                : widget.before == null
                ? 'Share'
                : 'Save',
            look: Look.primary,
            onPressed: _busy || _on.isEmpty ? null : _submit,
          ),
          ...widget.actions,
        ],
      ),
    ],
  );

  Widget _targets() {
    final wanted = _find.text.trim().toLowerCase();
    final found = [
      for (final target in widget.targets)
        if (_chosen.contains(target.id) || target.name.toLowerCase().contains(wanted)) target,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 6,
      children: [
        const Label('On which machines'),
        if (widget.targets.length > 10)
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 420),
            child: Entry(controller: _find, label: 'Find a machine', hint: 'Find a machine'),
          ),
        for (final Target(:id, :name) in found.take(_shown))
          Check(
            name,
            value: _chosen.contains(id),
            onChanged: (on) => setState(() => _chosen = on ? {..._chosen, id} : ({..._chosen}..remove(id))),
          ),
        if (found.length > _shown)
          Text('${found.length - _shown} more: type a name.', style: const TextStyle(color: Hawk.fg2)),
      ],
    );
  }

  /// Beside the form; what doesn't fit is said on saving.
  Widget _takesAnother() {
    var shares = const <(String, Share)>[];
    try {
      if (_address.isNotEmpty && _may.isNotEmpty) {
        final limits = _term.limits;
        shares = [
          for (final Target(:id) in _on)
            // Whose key it is doesn't matter yet: the owner has no share.
            (
              id,
              _share(
                id,
                person: _fleet.shareWith(_address, id)?.person ?? _fleet.owner,
                limits: limits,
                newId: () => 'new',
              ),
            ),
        ];
      }
    } catch (_) {
      // The dates.
    }
    return TakesAnother(
      _fleet,
      about: shares.isEmpty
          ? null
          : [
              for (final (machine, share) in shares)
                [machine, share.id, _address, ...share.permissions, share.from, share.until, share.once].join(' '),
            ].join('\n'),
      ask: () async {
        for (final (machine, share) in shares) {
          if (await _client.shareTakesAnother(fleet: _fleet.id, machine: machine, share: share)) return true;
        }
        return false;
      },
    );
  }
}
