# Architecture

How the parts fit together. Each part's own README says how to build and test it.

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
