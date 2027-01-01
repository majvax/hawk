import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:hawk/app_updates.dart';
import 'package:hawk/kept.dart';
import 'package:hawk/local_files.dart';
import 'package:hawk/permissions.dart';
import 'package:hawk/src/rust/api.dart';

/// The system's store for secrets, which can be locked.
class FakeVault implements Vault {
  FakeVault([this.text]);

  String? text;
  bool locked = false;

  Map<String, Object?> get all => jsonDecode(text!) as Map<String, Object?>;

  @override
  Future<String?> load() async => locked ? throw 'the keyring is locked' : text;

  @override
  Future<void> store(String text) async => locked ? throw 'the keyring is locked' : this.text = text;
}

/// The system's file dialogs, answered at once.
class FakeLocalFiles implements LocalFiles {
  List<String> chosen = [];
  bool calledOff = false;

  /// The names suggested for downloads, and those removed since.
  final saved = <String>[], discarded = <String>[];

  @override
  Future<List<({String name, LocalFile file})>> open() async => [
    for (final name in chosen) (name: name, file: LocalFile.path('/home/you/$name')),
  ];

  @override
  Future<Place?> save(String name) async {
    if (calledOff) return null;
    saved.add(name);
    return (file: LocalFile.path('/home/you/$name'), discard: () async => discarded.add(name));
  }
}

/// A relay with whatever machines a test wants, and no Rust.
class FakeClient implements Client {
  FakeClient({this.encrypted = true, this.needsCode = false});

  final bool encrypted;
  final bool needsCode;
  final events = StreamController<AppEvent>();

  /// What was asked of it, in order.
  final calls = <String>[];

  void show(List<Machine> machines) => events
    ..add(const AppEvent.connected())
    ..add(AppEvent.machines(machines: machines));

  @override
  bool isEncrypted() => encrypted;

  /// The keys it was told to go by.
  Map<String, String>? owners;

  @override
  Stream<AppEvent> run({required Map<String, String> owners, required Map<String, int> lists}) {
    this.owners = owners;
    return events.stream;
  }

  @override
  String relay() => 'https://relay.example.com';

  /// Whether invites are for the relay's first account.
  bool invitesAdmin = false;

  /// The only address they're for.
  String? invited;

  @override
  Future<Invite> checkInvite({required String link}) async {
    if (!link.endsWith('/invite/good')) throw 'this invite link has expired or was already used';
    return Invite(grantsAdmin: invitesAdmin, email: invited);
  }

  @override
  Future<Waits?> signUp({String? link, required String email, required String password, String? note}) async {
    calls.add('$email signed up with $password${note == null ? '' : ', as $note'}');
    return waits;
  }

  /// What a new account waits for.
  Waits? waits;
  WhoCanJoin who = WhoCanJoin.invited;
  OperatorsSee operators = const OperatorsSee(machines: false, actions: false);

  @override
  Future<Joining> joining() async => Joining(who: who, operators: operators);

  @override
  String? session() => 'the session';

  @override
  void watch({required String machine, required Wants wants}) => calls.add(switch (wants) {
    Wants.screen => 'watch $machine',
    Wants.tools => 'watch $machine without its screen',
    Wants.numbers => 'look at $machine',
  });

  @override
  void showScreen({required String machine, required bool shown}) =>
      calls.add('${shown ? 'show' : 'hide'} the screen of $machine');

  /// The messages to the machine's shells, taken out as they're read.
  final shell = <(int, Map<String, Object?>, String)>[];

  @override
  void sendShell({required int op, required String header, required List<int> data}) =>
      shell.add((op, jsonDecode(header) as Map<String, Object?>, utf8.decode(data)));

  /// Whether the machine's sound is to be heard.
  bool? sound;

  @override
  void mute({required bool muted}) => sound = !muted;

  @override
  void listFiles() => calls.add('list files');

  /// What was given to sign in to the machine's accounts with.
  final signIns = <({bool files, String id, String account, String password})>[];

  @override
  void signIn({required bool files, required String id, required String account, required String password}) =>
      signIns.add((files: files, id: id, account: account, password: password));

  @override
  void chooseFiles({required String account}) => calls.add('files of $account');

  @override
  Future<String> upload({required String name, required LocalFile from, String? account}) async {
    if (name == 'broken') throw 'it can\'t be read';
    calls.add('upload $name${account == null ? '' : ' to $account'}');
    return 'id of $name';
  }

  /// Where the machine's pointer was last sent.
  (double, double)? pointer;

  @override
  void pressButton({required MouseButton button, required bool down}) =>
      calls.add('${button.name} ${down ? 'down' : 'up'}');

  @override
  void turnWheel({required double x, required double y}) => calls.add('wheel $x $y');

  @override
  void typeText({required String text}) => calls.add('type $text');

  @override
  void pressShortcut({required String text, required List<String> held}) => calls.add('${held.join('+')}+$text');

  @override
  void moveMouse({required double x, required double y}) => pointer = (x, y);

  @override
  void placeTransfers({required List<String> ids, required double x, required double y}) =>
      calls.add('place ${ids.join(', ')} at ${x.toStringAsFixed(2)} ${y.toStringAsFixed(2)}');

  @override
  Future<String> download({required String name, required int size, required LocalFile to}) async {
    calls.add('download $name');
    return 'id of $name';
  }

  @override
  void cancelTransfer({required String id}) => calls.add('cancel $id');

  @override
  void retryTransfer({required String id}) => calls.add('retry $id');

  @override
  void dismissTransfer({required String id}) => calls.add('dismiss $id');

  @override
  void paste({required String text}) => calls.add('paste $text');

  /// Why it doesn't take pictures.
  String? pictureProblem;

  @override
  Future<void> pastePicture({required List<int> png}) async {
    if (pictureProblem case final problem?) throw problem;
    calls.add('paste a picture of ${png.length} bytes');
  }

  @override
  void selectQuality({required String preset}) => calls.add('quality $preset');

  @override
  void power({required PowerAction action}) => calls.add('power ${action.name}');

  @override
  void pressSas() => calls.add('Ctrl+Alt+Del');

  @override
  void selectDisplay({required String id}) => calls.add('show $id');

  @override
  void readClipboard() => calls.add('read the clipboard');

  /// What the relay answers, by "GET /path", up to the query. A [RelayError]
  /// is thrown.
  final answers = <String, Object?>{};

  /// What it was sent, by the same.
  final sent = <(String, Object?)>[];

  @override
  Future<String> ask({required String method, required String path, String? body}) async {
    final what = '$method ${path.split('?').first}';
    if (method != 'GET') sent.add((what, body == null ? null : jsonDecode(body)));
    final answer = answers[what];
    if (answer is RelayError) throw answer;
    return answer == null ? '' : jsonEncode(answer);
  }

  /// Who each machine is shared with, by its id.
  final shared = <String, List<Share>>{};

  /// What was changed in a fleet, in order: what's there before it's done.
  final changes = <String>[];

  /// Why changes aren't taken.
  RelayError? changeError;

  /// How many more are taken before one isn't.
  int? failAfter;

  Future<void> _change(String what) async {
    if (changeError case final error?) throw error;
    if (failAfter case final left?) {
      if (left == 0) throw const RelayError(message: 'no connection', stepUp: false);
      failAfter = left - 1;
    }
    changes.add(what);
  }

  @override
  Future<List<Share>> shares({required String fleet, required String machine}) async => [...?shared[machine]];

  @override
  Future<Made> share({required String fleet, required String machine, required Share share}) async {
    await _change('share $machine by ${share.id}');
    if (large('share')) return Made.proposed;
    final shares = shared[machine] ??= [];
    final before = shares.indexWhere((other) => other.id == share.id);
    before < 0 ? shares.add(share) : shares[before] = share;
    return Made.now;
  }

  /// Whether a change takes a second person, and is only proposed.
  bool Function(String kind) large = (_) => false;

  @override
  Future<bool> shareTakesAnother({required String fleet, required String machine, required Share share}) async =>
      large('share');

  @override
  Future<bool> takesAnother({
    required String fleet,
    required String kind,
    required List<(String, String)> fields,
  }) async => large(kind);

  @override
  Future<void> unshare({required String fleet, required String share}) async {
    await _change('unshare $share');
    for (final shares in shared.values) {
      shares.removeWhere((other) => other.id == share);
    }
  }

  @override
  String newId() => 'new ${++_newIds}';
  int _newIds = 0;

  @override
  Future<void> addMachine({
    required String fleet,
    required String into,
    required String machine,
    required String key,
  }) => _change('add $machine with $key to $into');

  /// The top fleets, as their lists have them, and why one couldn't be read.
  List<Fleet> lists = const [];
  String? listProblem;

  @override
  Future<Fleets> fleets() async => Fleets(all: [for (final list in lists) _withShares(list)], problem: listProblem);

  Fleet _withShares(Fleet list) => Fleet(
    id: list.id,
    owner: list.owner,
    ownerAddress: list.ownerAddress,
    me: list.me,
    fleets: list.fleets,
    machines: list.machines,
    groups: [
      ...list.groups,
      for (final MapEntry(key: machine, value: shares) in shared.entries)
        if (list.machines.any((listed) => listed.id == machine))
          for (final share in shares)
            Group(
              id: share.id,
              permissions: share.permissions,
              covers: ['machine:$machine'],
              people: [Member(person: share.person, address: share.address, from: share.from, until: share.until)],
              once: share.once,
              used: share.used,
            ),
    ],
    secondPerson: list.secondPerson,
    proposals: list.proposals,
    offer: list.offer,
    keys: list.keys,
  );

  @override
  Future<SetupFile> newSetupFile({
    required String fleet,
    required String into,
    required String name,
    required int machines,
    required int until,
    required Map<String, String> settings,
    required String relay,
  }) async {
    await _change('a setup file "$name" for $machines in $into on $relay, $settings');
    return SetupFile(text: 'the file', made: large('add-key') ? Made.proposed : Made.now);
  }

  @override
  Future<void> startFleet({required String email}) => _change('start a fleet for $email');

  /// The one it's set up for.
  Company? relayFor;

  @override
  Future<Company?> company() async => relayFor;

  @override
  Future<void> setUpCompany({required String email, required Company company}) async {
    await _change('make the fleet of ${company.name} for $email, with ${company.sites.join(', ')}');
    relayFor = null;
  }

  @override
  Future<void> forgetCompany() async => relayFor = null;

  @override
  Future<Made> changeFleet({
    required String fleet,
    required String kind,
    required List<(String, String)> fields,
  }) async {
    await _change('$kind ${[for (final (name, value) in fields) '$name=$value'].join(' ')}');
    return large(kind) ? Made.proposed : Made.now;
  }

  @override
  Future<void> removeMachine({required String fleet, required String machine}) => _change('remove $machine');

  @override
  Future<String?> machineKey({required String fleet, required String machine}) async => 'key of $machine';

  @override
  Future<void> changePassword({required String email, required String current, required String next}) async {
    if (current != 'the password') throw const RelayError(message: 'the current password is wrong', stepUp: false);
    calls.add('password of $email is now $next');
  }

  @override
  Future<String> authKey({required String email, required String password}) async => 'key from $password';

  @override
  String ownFingerprint() => 'CAFE BABE of mine';

  @override
  Future<Enrollment> newEnrollment({required String email, String? fleet, String? into}) async => Enrollment(
    code: _code,
    hash: 'the hash',
    fleet: fleet ?? 'home',
    into: into ?? fleet ?? 'home',
    fleetBinding: 'the binding',
  );

  static const _code = '01234-56789-ABCDE-FGHJK-MNPQR';

  /// Whether machines have the codes they say they used.
  bool honest = true;

  @override
  bool enrolledWith({required String code, required String key, required String proof}) =>
      honest && code == _code && proof == 'proof of the hash';

  /// What was written, by where.
  final written = <LocalFile, String>{};

  @override
  Future<void> writeFile({required LocalFile to, required String text}) async => written[to] = text;

  @override
  String fingerprint({required String key}) => 'F00D BEEF of $key';

  @override
  void setAlerts({required String rules}) => calls.add('alerts $rules');

  @override
  void askMetrics({required int op, String? range}) => calls.add('metrics $op${range == null ? '' : ' $range'}');

  /// Whether every machine's numbers are wanted, and what each was asked.
  bool numbersWanted = false;
  final numbersAsked = <String>[];

  @override
  void watchNumbers({required bool wanted}) => numbersWanted = wanted;

  @override
  void askNumbers({required String machine, required int op, String? range}) =>
      numbersAsked.add('$machine $op${range == null ? '' : ' $range'}');

  /// The connection scripts go over, while there's one, and its machines.
  StreamController<ScriptEvent>? scripts;
  List<String> reached = const [];

  /// What was said to a machine over it, taken out as it's read.
  final scriptsSaid = <(String, int, Map<String, Object?>, List<int>)>[];

  @override
  Stream<ScriptEvent> runScripts({required Map<String, String> owners, required Map<String, int> lists}) =>
      (scripts = StreamController<ScriptEvent>()).stream;

  @override
  void stopScripts() => scripts = null;

  @override
  void reachScripts({required List<String> machines}) => reached = machines..sort();

  @override
  void sendScript({required String machine, required int op, required String header, required List<int> data}) =>
      scriptsSaid.add((machine, op, jsonDecode(header) as Map<String, Object?>, data));

  /// What the account keeps on the relay; null for one that's too old.
  List<SavedScript>? savedOnes = [];

  @override
  Future<List<SavedScript>?> savedScripts() async => savedOnes == null ? null : [...savedOnes!];

  @override
  Future<bool> saveScript({required String id, required String header, required String script, int? replaces}) async {
    final old = savedOnes!.where((saved) => saved.id == id).firstOrNull;
    if (old?.version != replaces) return false;
    savedOnes!
      ..remove(old)
      ..add(SavedScript(id: id, version: (replaces ?? 0) + 1, header: header, script: script));
    return true;
  }

  /// The relay's copies of results, and their output by run; null for a relay
  /// that keeps none.
  List<ResultCopy>? copies;
  final copiedOutput = <String, String>{};

  @override
  Future<List<ResultCopy>?> scriptResults() async => copies == null ? null : [...copies!];

  @override
  Future<Uint8List> scriptResult({required ResultCopy copy}) async => switch (copiedOutput[copy.run]) {
    final output? => utf8.encode(output),
    null => throw const RelayError(message: 'not found', stepUp: false),
  };

  /// What waits on the relay; null for one that holds none. By machine and run.
  Map<(String, String), WaitingScript>? waiting;

  /// The kinds each machine can be left.
  Map<String, List<String>> takes = const {};

  /// Why nothing can be left, once.
  RelayError? leaveError;

  /// Said instead, whenever it comes.
  Completer<WaitingScripts?>? waitingAnswer;

  @override
  Future<WaitingScripts?> waitingScripts({required Map<String, String> owners}) async {
    if (waitingAnswer case final answer?) return answer.future;
    final waiting = this.waiting;
    return waiting == null ? null : WaitingScripts(scripts: [...waiting.values], takes: takes, ownersSeen: const {});
  }

  @override
  Future<void> leaveScript({
    required String machine,
    required String run,
    required LeftScript script,
    required int until,
  }) async {
    if (leaveError case final error?) {
      leaveError = null;
      throw error;
    }
    final about = {
      'id': run,
      'name': script.name,
      'language': script.language,
      'minutes': script.minutes,
      'account': script.account,
      'state': 'waiting',
      'sent': 5,
    };
    waiting![(machine, run)] = WaitingScript(machine: machine, run: run, about: jsonEncode(about), until: until);
  }

  @override
  HandedKey handKey({required String machine}) => HandedKey(key: 'for $machine', sealed: 'sealed');

  @override
  void elevateScripts({required String machine}) => calls.add('elevate $machine');

  @override
  void installUpdate({required String machine}) => calls.add('update $machine');

  @override
  void askOutputs() => calls.add('outputs');

  @override
  void selectOutput({required String id}) => calls.add('output $id');

  @override
  void readConfig() => calls.add('config');

  @override
  void changeConfig({required String change}) => calls.add('config $change');

  @override
  void endProcess({required int pid, required int started}) => calls.add('end $pid $started');

  @override
  void trust({required String email, required String key}) => calls.add('trust $email $key');

  @override
  void stop() => calls.add('stop');

  @override
  Future<void> logOut() async => calls.add('log out');

  @override
  Future<void> stepUp({required String code}) async => calls.add('code $code');

  @override
  void pressKey({required String code, required bool down}) => calls.add('$code ${down ? 'down' : 'up'}');

  @override
  dynamic noSuchMethod(Invocation invocation) => null;
}

/// This account's own, or somebody else's shared with these permissions.
Machine machine(
  String name, {
  List<String>? permissions,
  bool online = true,
  bool hasScreen = true,
  bool hasSound = true,
  List<String>? watching = const [],
  bool added = true,
  String? enrollCode,
  bool singleView = false,
  String? update,
  List<String>? tags = const [],
  List<String> scripts = const [],
  List<WaitingChange> waiting = const [],
}) => Machine(
  scripts: scripts,
  id: name,
  name: name,
  hostname: name.toLowerCase().replaceAll(' ', '-'),
  owner: permissions == null ? 'you@example.com' : 'friend@example.com',
  mine: added && permissions == null,
  fleet: added ? 'home' : null,
  permissions: _allowed(permissions, added),
  online: online,
  restarting: false,
  canView: hasScreen && has(_allowed(permissions, added), 'screen.watch'),
  hasScreen: hasScreen,
  hasShell: true,
  hasFiles: hasScreen,
  canShell: hasAsAny(_allowed(permissions, added), 'terminal.open'),
  canUseFiles: hasScreen && hasAsAny(_allowed(permissions, added), 'files.send'),
  canPower: hasScreen && has(_allowed(permissions, added), 'power.lock'),
  canSleep: true,
  canHibernate: false,
  canPressSas: hasScreen && has(_allowed(permissions, added), 'screen.sas'),
  listsOutputs: hasScreen && hasSound,
  connectedAt: online ? DateTime.now().subtract(const Duration(days: 2, hours: 1)).toUtc().toIso8601String() : null,
  version: '1.0.0',
  update: update,
  hasMetrics: hasScreen,
  canSeeConfig: hasScreen && has(_allowed(permissions, added), 'config.see'),
  canEndProcesses: hasScreen && hasAsAny(_allowed(permissions, added), 'health.end'),
  publicKey: 'key of $name',
  keyStorage: 'tpm',
  enrollCode: enrollCode,
  enrollProof: enrollCode == null ? null : 'proof of $enrollCode',
  enrollFleet: added ? null : 'home',
  lastSeen: online ? null : 1766600000,
  singleView: singleView,
  waiting: waiting,
  watching: permissions == null ? watching : null,
  tags: tags,
);

/// The owner's.
const owners = ['*', '*@*'];

List<String> _allowed(List<String>? permissions, bool added) => added ? permissions ?? owners : const [];

/// One of the ready-made sets.
List<String> named(String name) => sets.firstWhere((set) => set.$1 == name).$2;

/// Finds [next], and says what it was asked for.
class FakeUpdater implements Updater {
  final calls = <String>[];
  AppUpdate? next;
  Object? error;

  void _said(String call) {
    calls.add(call);
    if (error case final error?) throw error;
  }

  @override
  final version = '1.0.0';
  @override
  UpdatesBy by = UpdatesBy.itself;

  @override
  Future<AppUpdate?> find(UpdateFeed feed) async {
    _said(['look', feed.channel, feed.url, feed.publicKey].where((part) => part.isNotEmpty).join(' '));
    return next;
  }

  @override
  Future<void> fetch(UpdateFeed feed, String version) async => _said('fetch $version');
  @override
  bool restarts = true;
  @override
  Future<void> install({required bool restart}) async => _said(restart ? 'install and restart' : 'install');

  late void Function(String problem) fail;
  @override
  void onFailed(void Function(String problem) told) => fail = told;
  @override
  Future<void> open(String link) async => _said('open $link');
  @override
  void quit() => calls.add('quit');
}
