# Releasing

`VERSION` is the one version for everything; `scripts/bump-version.py`
copies it where it can't be read directly.

`python scripts/bump-version.py 1.1.0`, commit, tag `v1.1.0`, push. CI (`.github/workflows/release.yml`) builds everything and leaves a draft release with the unsigned manifests. Then, on the machine holding the signing key, `python scripts/release/release-sign.py v1.1.0` signs the manifests, which list every file with its SHA-256, publishes the release, and moves the `feed` release to it. The signing key never touches CI: it ships code to every install. One-time setup: `minisign -G`, and put the public key (the second line of `minisign.pub`) in the repository variable `HAWK_UPDATE_PUBKEY`.

The release notes are the version's section in
[CHANGELOG.md](../CHANGELOG.md). A version with a suffix (`1.1.0-rc.1`) is
drafted as a prerelease. `release.yml` only runs on tags, so a pull request
doesn't exercise it: try a change to it with a prerelease tag, which only
leaves a draft.

To try an install before there's a release, see
[Testing an install](011-testing-an-install.md).

The app is packaged by `app/linux/packaging/package.sh` (the AppImage, and
the archive the `PKGBUILD` takes) and `app/windows/package.ps1` (the
installer). CI makes the same ones for every change, starts them, and updates
the installed one; they aren't signed with a release key, so they never update
themselves.

How an install checks what it downloads is described in
[updater/](../updater/README.md).
