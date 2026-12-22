# Dashboard

The web UI (React, Vite, bun): where people sign in, add machines, watch and
control them. The browser holds the user's identity key and does its half of
the [end-to-end encryption](../docs/security.md#end-to-end-encryption).

The same source is built three ways:

| Command | Output | For |
|---|---|---|
| `bun run build` | `dist/` | The relay, which serves it. |
| `bun run build:app` | `dist-app/` | The [desktop app](../desktop-app/README.md), or any static host: the user enters the relay's address. |
| `bun run build:setup` | `dist-setup/` | [hawk-setup](../installer/README.md)'s window. |

## Layout

- `src/`: the dashboard. `src/pages/` has a file per page or panel,
  `src/setup/` is hawk-setup's window.
- `docs/`: the user documentation served at `/docs`, one Markdown file per
  page, turned into HTML at build time. Keep it in step when a feature or a
  setup step changes.
- `src/protocol.ts` and `src/e2e.ts` mirror `relay/src/protocol.rs` and
  `relay/src/e2e.rs`: change them together.

## Develop and test

```sh
bun install
bun run dev    # on :5173, proxies to a relay on :8080
bun test
```

To run that relay, see [relay/README.md](../relay/README.md#development).
