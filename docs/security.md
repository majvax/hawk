# Security design

What Hawk defends against, and how. To report a vulnerability, see
[SECURITY.md](../SECURITY.md). For people using Hawk, the same ground is
covered in [the user docs](../dashboard/docs/08-security.md). Accounts,
two-factor, TLS and pinning are in [the relay's README](../relay/README.md).

## Security Mitigations
* **Relay Authentication:** The cloud relay acts as the primary gatekeeper. Access requires strong authentication to prevent unauthorized remote sessions.
* **End-to-End Encryption (E2EE):** Video frames and input events are encrypted end-to-end between `hawk-service` and your browser, and the relay only routes ciphertext. The relay is also not trusted to decide who may watch: the owner's browser signs every share, and the machine checks those signatures against the owner key it pinned at enrollment. Each view is an ECDH exchange signed by the viewer's identity key and by the machine's TPM key; frames use AES-256-GCM under a stream key that rotates when a viewer leaves. Passwords never reach the relay; the browser derives what it sends from them. Details [below](#end-to-end-encryption).
* **Granular IPC & Shared Memory Hardening:**
  * **Strict DACLs (No Broad `AU` Grants):** Cross-session shared memory objects (`Global\`) and synchronization events (`CreateEvent`) created by the SYSTEM service must not grant blanket `Authenticated Users` (`AU`) access. Instead, construct explicit SDDL strings or programmatic DACLs granting permissions strictly to `NT AUTHORITY\SYSTEM` and the specific logged-on user's SID retrieved via `WTSQueryUserToken`.
  * **Double-Buffering & State Validation:** Use double-buffered (ping-pong) shared memory paired with named Win32 events (`SetEvent` / `WaitForSingleObject`) with reasonable timeouts (e.g., 50–100ms) to prevent deadlock or race conditions if one process crashes or hangs mid-write.
* **Channel Separation (Control vs. Data):**
  * **Shared Memory (`CreateFileMapping` + `MapViewOfFile`):** Exclusively utilized for zero-copy transmission of bulk frame buffers.
  * **Named Pipes (`CreateNamedPipe`):** Retained for low-frequency control signaling, heartbeats, and input ingestion, isolated using strict pipe security descriptors and `PIPE_REJECT_REMOTE_CLIENTS`. Video and input get a pipe each, one-directional and in opposite directions, so a stalled video reader can never hold up input (or the other way round): `hawk-capture-<pid>-<n>` carries encoded frames up, `hawk-input-<pid>-<n>` carries input events down, one fixed-size message per event.
* **Self-Signed Scope & Isolation:** The custom root certificate generated for `uiAccess` signing is restricted strictly to the local machine's `Root` and `TrustedPublisher` stores and must never be distributed or imported onto foreign devices.
* **TLS Public Key Pinning (Anti-MITM):** The background service and capture helper do not rely solely on the Windows root trust store. They implement **SPKI (Subject Public Key Info) SHA-256 pinning** on outbound TLS/WSS connections to the relay server. Any connection where the server's public key hash does not match the embedded pin is immediately dropped, thwarting DNS hijacking, malicious proxies, and compromised root Certificate Authorities.
* **Hardware-Bound Identity via TPM 2.0:** The SYSTEM service leverages the **Microsoft Platform Crypto Provider** (ncrypt) to generate an asymmetric device identity key directly inside the motherboard's physical TPM. The private key is non-exportable and never enters system RAM or disk storage. During relay connection handshakes, the service signs authentication challenges entirely within the secure cryptoprocessor, preventing device spoofing even in the event of local disk imaging or storage theft.

## End-to-end encryption

The relay carries the stream and input but can read neither, and nothing
it says is taken on trust. Formats are in `relay/src/e2e.rs`,
`dashboard/src/e2e.ts` and `machine/service/e2e.cpp`.

- **Identity keys:** every account has an ECDSA P-256 key. Its private half
  is stored on the relay encrypted under the password-derived wrapping key,
  and kept in each signed-in browser as a non-extractable WebCrypto key.
- **Enrollment:** the machine and the owner's browser each MAC their own
  public key with the enrollment code, which the relay never sees. The
  machine pins the owner's key only if its MAC checks out; the browser that
  made the code checks the machine's MAC, then signs the machine's key (an
  endorsement). From another browser, the owner can compare the machine's
  fingerprint (logged by the service as `machine key fingerprint`) instead.
- **Trust:** viewers trust the machine's key through the owner's
  endorsement. The owner trusts their own key; everyone else pins the
  owner's key the first time they see it.
- **Each view:** the browser sends a join signed with its identity key and a
  fresh ECDH key. The machine checks the owner's grant for that key,
  answers with its own ECDH key signed by its machine key, and sends the
  stream key wrapped for that viewer alone. Keys come from HKDF over the
  shared secret.
- **Frames:** AES-256-GCM under the stream key, with a counter nonce. The
  header (keyframe flag, timestamp, key id) stays readable, so the relay can
  still start a viewer on a keyframe, and is authenticated. When a viewer
  leaves, everyone else moves to a new stream key.
- **Input:** AES-256-GCM under a key only that viewer and the machine
  share, with a counter the machine requires to keep increasing.
- **Clipboard:** a viewer's paste or read request is sealed like input
  (same key, same counter, its own associated data, so neither can be
  replayed as the other). The machine's answer is sealed under a third
  per-viewer key, the reply key, with its own counter. The relay passes
  requests on for any role while the viewer is watching, and leaves the
  rest to the machine. Each message is at most about 342 KB, and there are
  at most 2 a second per dashboard and per viewer.
- **Clipboard pictures** (protocol 9): PNG of up to 8 MB, far past that
  cap, so it goes in 64 KB chunks over an image channel of its own rather
  than as clipboard text. A viewer's requests (hello, ack, cancel) are
  sealed like input; the chunks of a picture it pastes are sealed apart
  from them, with their own associated data, so the relay can pass those
  on for control alone while the requests go for any role watching. What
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
  out of order with the rest. Only passed on for control, dev or owner. The relay queues
  file data per dashboard in a bounded queue, written after events and
  video, and drops what overflows. It caps each message at about 171 KB and
  each dashboard at 64 MB/s of uploads.
- **Shells:** the same scheme with a fifth per-viewer key for output, and
  their own associated data. Only passed on for roles that may open shells
  (dev and owner); output shares the bounded per-dashboard queue with file
  data, and keystrokes are budgeted at 1 MB/s per dashboard.
- **Config:** a request for the machine's config, or the owner's change to
  it, is sealed like input with its own associated data. The machine's
  answer (the schema, the values, or why a change was refused) uses an
  eighth per-viewer key with its own counter. The relay passes requests on
  for control and the owner, and changes for the owner alone, elevated;
  the machine checks the role and every value again. At most 16 KB a
  request, one a second per dashboard.
- **Roles** are capabilities, not a ladder (see
  [the `dev` role](roadmap.md#dev-role-a-shell-and-nothing-else-built)): dev
  gets shells and files but no screen. The machine never gives a dev viewer
  the stream key, and the relay neither starts capture for it nor forwards
  it frames.
- **Limits:** the relay can still refuse service, see who watches what and
  when, and delay a revocation it should pass on, though not past the
  share's expiry. A dashboard served by a compromised relay could be
  modified to leak keys; a separately hosted dashboard (see
  [Frontend Hosting](architecture.md#frontend-hosting)) closes that.
- Machines enrolled before end-to-end encryption have no pinned owner key
  and refuse every viewer until they're enrolled again.
