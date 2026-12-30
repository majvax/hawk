# Design documentation

For people working on Hawk, one topic per file. The guide for people using it
is in [dashboard/docs](../dashboard/docs), and each component has a README of
its own.

| | |
|---|---|
| [000-architecture.md](000-architecture.md) | How the parts fit together |
| [001-authentication.md](001-authentication.md) | Accounts, sign-in, two-factor, passkeys, email |
| [002-machines-and-sharing.md](002-machines-and-sharing.md) | Enrolling machines, sharing them, input |
| [003-encryption.md](003-encryption.md) | What the relay can't read, and how |
| [004-security.md](004-security.md) | The other mitigations |
| [005-tls-and-pinning.md](005-tls-and-pinning.md) | Certificates, and the key machines pin |
| [006-audit-log.md](006-audit-log.md) | What the relay records |
| [007-windows-design.md](007-windows-design.md) | Session 0, the secure desktop, input injection |
| [008-dashboard-hosting.md](008-dashboard-hosting.md) | Served by the relay, or hosted elsewhere |
| [009-releasing.md](009-releasing.md) | Versions, signing, publishing |
| [010-roadmap.md](010-roadmap.md) | What's built, planned and being considered, with a page per feature |
| [011-testing-an-install.md](011-testing-an-install.md) | Installing what isn't released yet on a real server, and what to check |
