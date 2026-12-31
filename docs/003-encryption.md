# End-to-end encryption

The relay carries the stream and input but can read neither, and nothing
it says is taken on trust. Formats are in `client/src/session.rs`,
`dashboard/src/security/e2e.ts` and `agent/windows/service/e2e.cpp`; those of a
fleet's list in `client/src/fleet.rs`, `dashboard/src/security/fleet.ts` and
`agent/windows/service/fleet.cpp`.

- **Identity keys:** every account has an ECDSA P-256 key. Its private half
  is stored on the relay encrypted under the password-derived wrapping key,
  and kept in each signed-in browser as a non-extractable WebCrypto key.
- **Fleets:** each has a list of changes, `hawk-fleet-v1`: a machine added or
  removed, a share given or taken back. Each is signed by whoever made it, has a number,
  and names the hash of the one before. Its first change names the owner's key, and the
  fleet's id comes from that change, so a list can't be passed off as another's. The
  relay keeps the lists and passes them on; the relay, devices and machines each check
  them themselves.
- **Enrollment:** the owner's browser or app MACs its fleet with the enrollment code,
  and the machine its own public key; the relay never sees the code. The
  machine joins the fleet only if its MAC checks out; the browser
  or app that made the code checks the machine's MAC, then signs the machine and its key
  into the list. From another one, the owner can compare the machine's
  fingerprint (logged by the agent as `machine key fingerprint`) instead.
  With an enrolment key, nobody has to check: the machine signs itself in with the key in
  its setup file, which also names the fleet's first change, so it can't be led into another.
- **Trust:** viewers trust the machine's key because it's in the fleet's list. The owner
  trusts their own key; everyone else pins the owner's key the first time they see it.
  Everyone remembers the newest number they've seen, so a relay can't show them an
  older list.
- **Each view:** the browser sends a join signed with its identity key, with a
  fresh ECDH key and the number of the newest change it knows (`hawk-join-v1`). A machine
  that is behind gets the rest first. It looks up what that key may do,
  answers with its own ECDH key and those permissions, signed by its machine key
  (`hawk-accept-v1`), and sends the stream key wrapped for that viewer alone. Keys come
  from HKDF over the shared secret.
- **Changes mid-view:** the machine looks at every viewer again when the list changes,
  and once a second for what starts and ends. What someone may no longer do stops there,
  and if it was the picture or the sound, the others move to new keys.
- **Frames:** AES-256-GCM under the stream key, with a counter nonce. The
  header (keyframe flag, timestamp, key id) stays readable, so the relay can
  still start a viewer on a keyframe, and is authenticated. When a viewer
  leaves, everyone else moves to a new stream key.
- **Sound** has a stream key of its own on Windows, which only those with
  `screen.sound` get, right after the machine's answer. Someone without it can't open
  the sound, whatever the relay sends them.
- **Input:** AES-256-GCM under a key only that viewer and the machine
  share, with a counter the machine requires to keep increasing.
- **Clipboard:** a viewer's paste or read request is sealed like input
  (same key, same counter, its own associated data, so neither can be
  replayed as the other). The machine's answer is sealed under a third
  per-viewer key, the reply key, with its own counter. The relay passes
  requests on for those who may read or paste while they're watching, and leaves
  which of the two it is to the machine. Each message is at most about 342 KB, and there are
  at most 2 a second per dashboard and per viewer.
- **Clipboard pictures** (protocol 9): PNG of up to 8 MB, far past that
  cap, so it goes in 64 KB chunks over an image channel of its own rather
  than as clipboard text. A viewer's requests (hello, ack, cancel) are
  sealed like input; the chunks of a picture it pastes are sealed apart
  from them, with their own associated data, so the relay can pass those
  on only for those who may paste. What
  the machine sends uses a ninth per-viewer key with its own counter, and
  is queued with file data, behind events and video; its small answers
  (progress, done, error, too large) are sealed on the reply key instead
  and go with the events, which are never dropped. A few chunks are
  unacknowledged at a time either way, so a large picture never holds up
  input or the stream. Requests are budgeted at 256 a second per dashboard
  and chunks at 32 MB/s, both apart from clipboard text's budget; each
  message is at most about 89 KB. Only for machines that speak protocol 9.
- **Files:** requests and upload chunks are sealed like input, with their
  own associated data. What the machine sends back (listings, progress,
  download chunks) uses a fourth per-viewer key with its own counter,
  because the relay queues it apart from everything else and may deliver it
  out of order with the rest. Only passed on for those with a permission for files. The relay queues
  file data per dashboard in a bounded queue, written after events and
  video, and drops what overflows. It caps each message at about 171 KB and
  each dashboard at 64 MB/s of uploads.
- **Shells:** the same scheme with a fifth per-viewer key for output, and
  their own associated data. Only passed on for those who may open shells
  or run scripts; output shares the bounded per-dashboard queue with file
  data, and keystrokes are budgeted at 1 MB/s per dashboard.
- **Config:** a request for the machine's config, or a change to
  it, is sealed like input with its own associated data. The machine's
  answer (the schema, the values, or why a change was refused) uses an
  eighth per-viewer key with its own counter. The relay passes requests on
  for `config.see`, and changes for `config.change`, elevated;
  the machine checks the permission and every value again, and takes one that lets
  people do more only with `config.loosen` and if its own file allows that from afar.
  A fleet's settings are in its signed list instead, which the relay can read. At most 16 KB a
  request, one a second per dashboard.
- **Without the screen**, a viewer never gets the
  stream key, and the relay neither starts capture for them nor forwards
  them frames. One who may watch and turned the screen off has the key, so it can be
  turned on again without another join; the relay treats them the same meanwhile.
- **Limits:** the relay can still refuse service, see who watches what and
  when, and keep a machine from hearing of newer changes, though a share still ends when
  it was due to. A dashboard served by a compromised relay could be
  modified to leak keys; a separately hosted dashboard (see
  [Frontend Hosting](008-dashboard-hosting.md)) closes that.
