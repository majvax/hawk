# Architecture

How the parts fit together, and why the Windows side is built the way it is.
Each part's own README says how to build and test it; what protects what is
in [security.md](security.md).

## Architecture Overview

```mermaid
flowchart TD
    subgraph RemoteClient [Remote Client]
        Browser["Web Browser (Anywhere)<br/>HTTPS / WSS"]
    end

    subgraph RelayHost [Self-Hosted Relay Server / VPS]
        Relay["Web & WebSocket Relay<br/>Auth + Stream Pairing"]
    end

    subgraph HostPC [Target Machine / Your PC]
        subgraph Session0 [Session 0: Background Services]
            Service["hawk-service.exe<br/>(Runs as SYSTEM at Boot)"]
        end

        subgraph UserSession [Interactive User Session]
            Overlay["overlay.exe (planned)<br/>(uiAccess=true, Self-Signed Topmost UI)"]
            Capture["hawk-capture.exe<br/>(SYSTEM in-session: DXGI Desktop Duplication + SendInput)"]
        end
    end

    %% Connections
    Browser <-->|HTTPS + WSS / 2FA| Relay
    Service <-->|Outbound WSS Control| Relay
    Service -->|CreateProcessAsUser| Overlay
    Service -->|CreateProcessAsUser| Capture
    Capture <-->|IPC: Named Pipe / Shared Memory| Overlay
    Capture <-->|E2E Encrypted Video & Input Stream| Relay
```

## Components

| Component | Privilege / Level | Session | Responsibility |
|---|---|---|---|
| **Relay Server** | User / Container | Cloud / VPS | Hosts the web client, and bridges outbound WebSockets between browser and host. |
| **`hawk-service.exe`** | `NT AUTHORITY\SYSTEM` | Session 0 | Boots before user login, maintains outbound relay heartbeat, monitors logon events, and spawns session helpers. |
| **`hawk-capture.exe`** | `NT AUTHORITY\SYSTEM` (in the user session) | Active / secure desktop | Low-overhead screen capture via DXGI Desktop Duplication and input via `SendInput`. Runs as SYSTEM in the session and follows the input desktop so the UAC prompt and lock screen are captured and controllable too. |

## Windows Security Subsystems & Design Choices

### 1. Session 0 Isolation
Introduced in Windows Vista, background services run in an isolated session (`Session 0`) without access to any display hardware or interactive input devices. A service cannot capture the screen or display windows directly. 
* **Implementation:** The service queries active session IDs via `WTSEnumerateSessions` / `WTSQueryUserToken` and spawns interactive components into the user's session using `CreateProcessAsUser`.

### 2. Secure desktop & integrity (SYSTEM in-session)
The UAC consent prompt and the lock screen run on a separate **secure desktop** (`Winlogon`), whose DACL admits only `SYSTEM`; a user-session process (with or without `uiAccess`) is refused there, so DXGI returns `DXGI_ERROR_ACCESS_LOST` and can't duplicate it. `uiAccess` only bypasses **UIPI** (integrity isolation *within* a desktop), not desktop isolation — the accessibility tools visible on the UAC screen are there because Winlogon itself launches allowlisted uiAccess apps onto it.
* **Implementation:** `hawk-service` (LocalSystem) builds a SYSTEM primary token retargeted to the interactive session (`DuplicateTokenEx` + `SetTokenInformation(TokenSessionId)`, which needs `SeTcbPrivilege`) and launches `hawk-capture.exe` from it. Running as SYSTEM *in the session*, the helper attaches its capture and input threads to whichever desktop currently holds input (`OpenInputDesktop`/`SetThreadDesktop`), re-duplicating on each switch — so it captures and drives the secure desktop, the way an installed remote-support service does. System integrity (above High) also means injected input reaches elevated windows without `uiAccess`.
* **Trade-off:** the capture helper runs as SYSTEM rather than as the user. This is the privilege that secure-desktop capture requires.

### 3. Input Injection
Mouse and keyboard from the browser are replayed inside the interactive session by `hawk-capture.exe` with `SendInput` — the same helper that captures the screen, because only a process in that session can type into it.
* **Physical keys, not characters:** keys travel as the browser's `KeyboardEvent.code` (the key's position) and are injected as PS/2 set-1 **scancodes** (`KEYEVENTF_SCANCODE`). The machine then applies its own keyboard layout, exactly as it would to a keyboard plugged into it, and games that read scancodes see what they expect.
* **Resolution-independent pointer:** positions travel as a fraction of the captured monitor and are injected as absolute virtual-desktop coordinates (`MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`), so neither side needs the other's resolution and a mode change can't put the pointer somewhere else.
* **Nothing stays pressed:** the relay tells the machine to let go when a viewer stops watching or loses the right to control it, the browser releases what it is holding when the screen loses focus, and the helper releases everything it pressed when the pipe closes or it exits.
* **Ctrl+Alt+Del is asked for, not typed:** it's the secure attention sequence, which Winlogon only takes from the keyboard driver or from `SendSAS`, never from `SendInput`. The live view's **Ctrl+Alt+Del** button (or `Ctrl+Alt+End` on the screen, as in Remote Desktop) sends a sealed request, and the SYSTEM service calls `SendSAS(FALSE)`, which Windows only honours when the `SoftwareSASGeneration` policy allows services; `hawk-setup install machine` turns that on and puts it back on uninstall. Updates leave the policy alone, so a machine that updates into this needs `hawk-setup install machine` run once.
* **What can't be forwarded:** shortcuts the browser keeps for itself (`Ctrl+W`, `Alt+Tab`) stay on the viewer's own machine, unless the viewer is in full screen on a Chromium browser, where the dashboard takes a keyboard lock and forwards them too.

### 4. Outbound-Only Networking
Instead of opening firewall ports or port-forwarding a home router, both the browser and the target PC initiate outbound WebSocket connections to the self-hosted relay server. The relay handles session handshakes and pairs the two connections.

## Frontend Hosting

The dashboard is a static bundle, so it doesn't have to be served by the relay. Two modes exist side by side, and a relay owner picks which ones their relay accepts (the desktop app uses the second):

* **Same origin (default, what exists today):** the relay serves the dashboard itself. Sessions are an `HttpOnly`, `SameSite=Strict` cookie and the dashboard socket is refused from any other `Origin`. Nothing cross-site is possible, and nothing changes for existing setups.
* **Separate origin (opt-in):** the dashboard is hosted anywhere static (GitHub Pages, a CDN, another server) and the user enters their relay's address, which is kept in their browser only, along with their session. Cross-site cookies are unreliable (third-party cookie blocking and partitioning), so this mode uses bearer tokens instead:
  * Login returns a session token that the page keeps in `localStorage` and sends as `Authorization: Bearer …`. A WebSocket can't carry headers, so the dashboard socket authenticates with its first message.
  * The relay only answers origins its owner lists (e.g. `HAWK_ALLOWED_ORIGINS=https://you.github.io`), through CORS for the API and an `Origin` allow-list for the socket. With the list empty, the relay behaves exactly as in same-origin mode.
  * The relay needs a certificate browsers trust (a domain with Let's Encrypt, or an IP certificate): a page on HTTPS can't reach a self-signed relay without the user first accepting it by hand, which mobile browsers make impractical. A relay on a private address (`192.168.x.x`) also triggers the browser's local-network permission prompt.
  * Frontend and relay can be on different versions, so the dashboard handshake carries a protocol version and the dashboard says so plainly when a relay is too old or too new.

**Trust:** whoever serves the dashboard serves the code that sees the password, holds the session and handles every frame and keystroke. Same-origin keeps that with the relay owner. A separately hosted dashboard moves it to whoever controls that host. Anyone can host their own copy, so no third party has to be trusted. Since the stream is end-to-end encrypted, a dashboard the relay doesn't serve is also the stronger setup: a compromised relay can't hand out modified code to read the stream it relays.
