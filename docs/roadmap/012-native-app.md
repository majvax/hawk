# Native dashboard app

*Status: built, then replaced. This is the plan of the first app, the dashboard
in a Tauri window. The one there is now is [app/](../../app/README.md), in
Flutter on a shared Rust client.*

End-to-end encryption keeps the relay from reading the stream and from
deciding who watches it, but in a browser the code doing the encrypting is
downloaded on every visit — in the default same-origin mode, from the relay
itself. A compromised relay doesn't need to break the encryption; it serves
a modified script that captures the password the keys are derived from,
signs with the identity key while the page is open, or reads the decoded
frames. A separately hosted dashboard (see [Frontend Hosting](../008-dashboard-hosting.md)) moves that
trust to whoever controls *that* host; an installed app narrows it to
whoever signs its updates. The app also gets what a browser won't give a
remote desktop: the whole keyboard, and somewhere better than IndexedDB to
keep keys.

* **Both, from one codebase.** The web dashboard stays — any browser,
  nothing installed, the borrowed laptop — and is documented as the weaker
  option for E2EE. The app is a Tauri shell around the same React
  dashboard, with a Rust side like the relay's, so a feature lands in both
  at once.
* **Built on the separate-origin mode.** To the relay, the app is one more
  origin: it uses the bearer-token sessions, the relay address entered by
  the user and the protocol version in the handshake described under
  [Frontend Hosting](../008-dashboard-hosting.md), and the relay owner lists its fixed origin
  (`tauri://localhost`, or `http://tauri.localhost` on Windows) in
  `HAWK_ALLOWED_ORIGINS`. Nothing about sessions is app-specific, and one
  install can remember several relays.
* **Keys in the OS keychain.** The browser keeps the identity key as a
  non-extractable WebCrypto key and other accounts' keys as first seen,
  all in IndexedDB — per browser, per origin, and gone when site data is
  cleared, which also forgets the first-seen record that makes a changed
  key noticeable. The app keeps the same keys in the OS keychain
  (Credential Manager, Keychain, Secret Service), out of reach of a
  browser reset. The E2EE protocol itself doesn't change.
* **The whole keyboard.** Browsers keep Win, Alt+Tab, Ctrl+W and friends
  for themselves; the Keyboard Lock API gets some of them back, in
  Chromium, in fullscreen only. The app grabs keys while focused and
  forwards them as the same `KeyboardEvent.code` scancodes, with an
  on-screen escape chord to release the grab. A few combinations belong to
  the client OS no matter what — Ctrl+Alt+Del and Win+L on Windows — so
  they get menu actions instead.
* **Signed releases, signed updates.** Builds come from CI on tagged
  releases, reproducible where the toolchain allows, with their hashes
  published. Tauri's updater verifies a signature before installing, which
  makes that signing key the most valuable secret in the project — it ships
  code to every install — so releases are signed outside CI, with the key
  offline or in hardware. Platform signing on top: Authenticode on Windows
  (or SmartScreen warns on every download) and notarization on macOS.
* **Platform reality.** Tauri renders with the system WebView: WebView2
  (Chromium) on Windows, WKWebView on macOS, WebKitGTK on Linux. The last
  has the weakest codec support, so the MSE fallback that exists for
  Firefox on Android probably carries Linux too — worth testing before
  anything else is built on it. Tauri 2 also targets iOS and Android, but
  store review and touch input (see *Touch and mobile input*) make mobile
  its own decision, not a build flag.

The order follows from the dependencies: the separate-origin mode first,
then the app. E2EE is already in place and the app reuses it unchanged, and
nothing in the separate-origin work is wasted if the app comes later, or
never.
