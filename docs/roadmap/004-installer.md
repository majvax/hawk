# Installer

*Status: built, except the stamped download and code signing.*

`hawk-setup` (see [its README](../../installer/README.md)) is built: GUI and silent CLI,
preflight, live enrollment, update, uninstall with the TPM key. Still to
come: the dashboard handing out a copy already stamped with the relay URL,
pin and code, and Authenticode signing. The original plan:

`install-service.ps1` with a pasted enrollment code is a developer's
install. The replacement: a signed, single-file GUI installer the dashboard
hands out already stamped with the relay URL, its TLS pin and a one-time
enrollment code — so installing a machine is a double-click and a UAC
prompt, and a leaked installer is useless after the code's hour is up.

* Preflight with plain-language results, not error codes: Windows version,
  administrator rights, a usable TPM (and a clear "software key instead"
  note when there isn't one), whether the relay is reachable and whether its
  key matches the embedded pin — checked *before* anything is written.
* Installs the service, generates and trusts the `uiAccess` signing
  certificate (the machine-local root that the self-signed-certificate
  automation item covers), registers the service, starts it, and then shows
  enrollment happening live: connected → challenge signed → enrolled, with
  the machine appearing in the dashboard while the window is still open.
* Repair, update and a clean uninstall from the same binary, including
  removing the TPM key and the local root — an installer that can't fully
  undo itself has no business asking for SYSTEM.
* A silent mode (`/quiet` with the same parameters) so the scripted path
  keeps working for fleets, and the PowerShell scripts stay for people who
  prefer them.
