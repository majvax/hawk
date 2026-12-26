# Machine

What runs on the Windows PC being controlled. Two programs that build and
ship together:

- `service/`: **`hawk-service.exe`**, a Windows service (LocalSystem,
  Session 0). It keeps the connection to the relay, holds the machine's TPM
  key, checks every viewer's grant, seals the stream, and runs shells, file
  transfers, metrics and power actions.
- `capture/`: **`hawk-capture.exe`**, launched by the service into the
  interactive session while someone watches. It captures the screen and
  sound, replays input and handles the clipboard.
- `common/`: the formats of the named pipes between them.

Why it's split this way (Session 0, the secure desktop, input injection) is
in [Windows design choices](../docs/007-windows-design.md); the encryption is in
[End-to-end encryption](../docs/003-encryption.md).

`service/main.cpp` and `service/e2e.cpp` mirror `relay/src/protocol.rs` and
`dashboard/src/security/e2e.ts`: change them together.

## Build

With MSYS2 UCRT64 (GCC 15, CMake, Ninja), from the repository's root:

```sh
cmake -S machine -B build -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build build
```

Or cross-compile from Linux with mingw-w64 (CMake looks for the toolchain
file relative to `machine/`):

```sh
cmake -S machine -B build -G Ninja -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_TOOLCHAIN_FILE=cmake/toolchains/x86_64-w64-mingw32.cmake
cmake --build build
```

Both programs land in the root's `bin/`, with MinGW's runtime linked in.
`.clangd` looks for the compilation database in the root's `build/`.

CI builds it, runs `hawk-service.exe --version`, drops files on a real desktop
(`scripts/test-drop.ps1`), and unpacks good and bad folders
(`tests/folder.cpp`). That last one also runs under Wine:
`cmake --build build --target hawk-folder-test`, then `hawk-folder-test.exe`.

## Run a build

`scripts/install-service.ps1` installs what's in `bin/` as the service: see
[scripts/README.md](../scripts/README.md).
