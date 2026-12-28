import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:hawk/kept.dart';
import 'package:hawk/local_files.dart';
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
  Stream<AppEvent> run({required Map<String, String> owners}) {
    this.owners = owners;
    return events.stream;
  }

  @override
  String relay() => 'https://relay.example.com';

  /// Whether invites are for the relay's first account.
  bool invitesAdmin = false;

  @override
  Future<bool> checkInvite({required String link}) async {
    if (!link.endsWith('/invite/good')) throw 'this invite link has expired or was already used';
    return invitesAdmin;
  }

  @override
  Future<void> signUp({required String link, required String email, required String password}) async =>
      calls.add('$email signed up with $password');

  @override
  String? session() => 'the session';

  @override
  void watch({required String machine, required bool screen}) =>
      calls.add('watch $machine${screen ? '' : ' without its screen'}');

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

  @override
  Future<String> upload({required String name, required LocalFile from}) async {
    if (name == 'broken') throw 'it can\'t be read';
    calls.add('upload $name');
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

  @override
  Signed signShare({required String machine, required String recipient, required ShareTerms terms, String? before}) =>
      Signed(statement: 'share $machine with $recipient as ${terms.role} after $before', signature: 'signed');

  @override
  Signed signRevocation({required String machine, required String recipient, String? before}) =>
      Signed(statement: 'revoke $machine from $recipient after $before', signature: 'signed');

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
  Enrollment newEnrollment() =>
      const Enrollment(code: '01234-56789-ABCDE-FGHJK-MNPQR', hash: 'the hash', ownerBinding: 'the binding');

  /// Whether machines have the codes they say they used.
  bool honest = true;

  @override
  bool enrolledWith({required String code, required String key, required String proof}) =>
      honest && code == newEnrollment().code && proof == 'proof of the hash';

  /// What was written, by where.
  final written = <LocalFile, String>{};

  @override
  Future<void> writeFile({required LocalFile to, required String text}) async => written[to] = text;

  @override
  Signed signMachine({required String machine, required String key}) =>
      Signed(statement: '$machine has $key', signature: 'signed $key');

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
  Stream<ScriptEvent> runScripts({required Map<String, String> owners}) =>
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
      if (script.system) 'account': 'system',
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

Machine machine(
  String name, {
  String role = 'owner',
  bool online = true,
  bool hasScreen = true,
  List<String>? watching = const [],
  bool verified = true,
  String? enrollCode,
  bool singleView = false,
  String? update,
  List<String>? tags = const [],
  List<String> scripts = const [],
}) => Machine(
  scripts: scripts,
  id: name,
  name: name,
  hostname: name.toLowerCase().replaceAll(' ', '-'),
  owner: role == 'owner' ? 'you@example.com' : 'friend@example.com',
  role: role,
  online: online,
  restarting: false,
  canView: hasScreen && role != 'dev',
  hasScreen: hasScreen,
  canShell: role == 'owner' || role == 'dev',
  canSendFiles: hasScreen && role != 'view',
  canPower: hasScreen && (role == 'owner' || role == 'control'),
  canSleep: true,
  canHibernate: false,
  canPressSas: hasScreen && (role == 'owner' || role == 'control'),
  listsOutputs: hasScreen,
  connectedAt: online ? DateTime.now().subtract(const Duration(days: 2, hours: 1)).toUtc().toIso8601String() : null,
  version: '1.0.0',
  update: update,
  hasMetrics: hasScreen,
  canSeeMetrics: hasScreen,
  canSeeConfig: hasScreen,
  canEndProcesses: hasScreen,
  publicKey: 'key of $name',
  verified: verified,
  keyStorage: 'tpm',
  enrollCode: enrollCode,
  enrollProof: enrollCode == null ? null : 'proof of $enrollCode',
  lastSeen: online ? null : 1766600000,
  singleView: singleView,
  watching: role == 'owner' ? watching : null,
  tags: tags,
);
