# Desktop app

The dashboard in a window of its own (Tauri), for Windows and Linux. The
code that holds your keys then comes from a signed install rather than from
whichever relay served the page. The reasoning is in
[the roadmap](../docs/roadmap.md#native-dashboard-app).

The page is the dashboard's standalone build (`dashboard/dist-app`): the user
enters their relay's address, and the relay has to list the app's origin in
`HAWK_ALLOWED_ORIGINS` (see
[Frontend Hosting](../docs/architecture.md#frontend-hosting)). The Rust side
(`src/main.rs`) is the window, opening links in the browser, and updates from
the signed release feed.

## Build

On Linux it needs WebKitGTK 4.1 and Tauri's other build dependencies (the
`apt-get` line in `.github/workflows/ci.yml`). From the repository's root:

```sh
cd dashboard && bun install && bun run build:app && cd ..
cargo run -p hawk-app
```

Installers are made by Tauri's CLI, from this folder:

```sh
bun x --bun @tauri-apps/cli@2 build --bundles nsis           # Windows
bun x --bun @tauri-apps/cli@2 build --bundles appimage,deb   # Linux
```

The Arch package is [packaging/arch](../packaging/arch), which repackages the
`.deb`.
