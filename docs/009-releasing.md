# Releasing

`VERSION` is the one version for everything; `scripts/bump-version.py`
copies it where it can't be read directly.

`python scripts/bump-version.py 1.1.0`, commit, tag `v1.1.0`, push. CI (`.github/workflows/release.yml`) builds everything and leaves a draft release with the unsigned manifests. Then, on the machine holding the signing key, `python scripts/release/release-sign.py v1.1.0` signs the Android app, then the manifests, which list every file with its SHA-256, publishes the release, and moves the `feed` release to it. The signing key never touches CI: it ships code to every install. One-time setup: `minisign -G`, and put the public key (the second line of `minisign.pub`) in the repository variable `HAWK_UPDATE_PUBKEY`.

The Android app has a key of its own, because Android only takes an update
signed as the app that's there. CI signs it with a throwaway one, and
`release-sign.py` with the real one, with `apksigner` from the Android SDK's
build-tools. Make that key once, and keep a copy somewhere safe: without it,
everyone has to uninstall the app before they can have a newer one.

```sh
keytool -genkeypair -keystore ~/.android/hawk-release.jks -alias hawk \
    -keyalg RSA -keysize 4096 -validity 20000 -dname CN=Hawk
```

The first `release-sign.py` prints the key's fingerprint and how to put it in
the repository variable `HAWK_ANDROID_CERT`; from then on it refuses any other
key. `--without-android` makes a release without the app for Android.

The version code that Android goes by comes from the version
(`app/android/app/build.gradle.kts`), so a version is `1.2.3` or `1.2.3-rc.4`
and nothing else.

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
