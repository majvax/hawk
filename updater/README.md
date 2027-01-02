# Updater

`hawk-update` is the library that finds, verifies and downloads Hawk
releases. `hawk-setup` uses it for every install and update, and the
[app](../app/README.md) and [`hawk`](../cli/README.md) for their own.

- **A feed** is a JSON manifest per channel (`hawk-stable.json`,
  `hawk-beta.json`) with a minisign signature beside it. The manifest lists
  every artifact with its SHA-256 and size, so one signature covers them all.
- **Trust:** an artifact is only accepted when its hash matches a manifest
  signed by the key this build trusts, or the one the machine's own config
  names.
- **Built in:** the feed URL and key come from `HAWK_UPDATE_URL` and
  `HAWK_UPDATE_PUBKEY` at build time. The release workflow sets them from
  the repository it runs in, so a fork's builds follow the fork.

The manifests are made by `scripts/release/make-manifest.py` and signed
offline: see [Releasing](../docs/009-releasing.md).

## Test

```sh
cargo test -p hawk-update
```
