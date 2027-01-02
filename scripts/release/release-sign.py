#!/usr/bin/env python3
"""Signs a release CI built, publishes it, and points the update feed at it.

    python scripts/release/release-sign.py v1.1.0
    python scripts/release/release-sign.py v1.1.0 --key D:/keys/hawk.key

Run it on the machine that holds the signing key, never in CI: that key is
what every install trusts to ship it code. Needs `gh` (signed in, with write
access to the repository), `minisign`, and for the Android app `apksigner` (in
the Android SDK's build-tools) with its own key, which every phone knows the app
by: lose it, and nobody can update without uninstalling first. Make it once:

    keytool -genkeypair -keystore ~/.android/hawk-release.jks -alias hawk \\
        -keyalg RSA -keysize 4096 -validity 20000 -dname CN=Hawk

What it does, stopping at the first problem:

1. Downloads the draft release's manifests, and checks that they're for it.
2. Signs the Android app in place of CI's throwaway key (apksigner asks for the
   password), checks that it's with the key in the HAWK_ANDROID_CERT repository
   variable, and puts its new SHA-256 in the manifests and SHA256SUMS.
   --without-android leaves the app out of the release instead.
3. Signs each hawk-<channel>.json with minisign (it asks for the key's
   password). A manifest has the SHA-256 of every file, so that's all it takes.
4. Checks every signature against the public key the builds were made with
   (the HAWK_UPDATE_PUBKEY repository variable), so a wrong key is caught
   here and not by every install refusing the update.
5. Uploads what it signed, publishes the release, then copies the signed
   manifests to the `feed` release, which is where installs look.

Until step 5 nothing is public: a draft's files can't be downloaded by
installs, and the feed still names the previous release.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

FEED_TAG = "feed"
ANDROID = "app-android-arm64"  # as make-manifest.py has it


def run(*args: str, capture: bool = False) -> str:
    result = subprocess.run(args, check=False, text=True, capture_output=capture)
    if result.returncode != 0:
        detail = (result.stderr or "").strip() if capture else ""
        sys.exit(f"failed: {' '.join(args)}{': ' + detail if detail else ''}")
    return result.stdout if capture else ""


def find_apksigner() -> str:
    """In the PATH, or the newest in the Android SDK."""
    on_path = shutil.which("apksigner")
    if on_path:
        return on_path
    name = "apksigner.bat" if os.name == "nt" else "apksigner"
    homes = [os.environ.get("ANDROID_HOME", ""), str(Path.home() / "Android" / "Sdk"), str(Path(os.environ.get("LOCALAPPDATA", "")) / "Android" / "Sdk")]
    found = [path for home in homes if home for path in Path(home).glob(f"build-tools/*/{name}")]
    if not found:
        sys.exit("apksigner isn't installed: it's in the Android SDK's build-tools (or pass --without-android)")
    return str(max(found, key=lambda path: [int(part) for part in re.findall(r"\d+", path.parent.name)]))


def sign_android(apk: Path, key: str, certificate: str) -> None:
    """Signs the app over CI's signature, which this takes away."""
    apksigner = find_apksigner()
    print("Signing the Android app (apksigner asks for the keystore's password)")
    run(apksigner, "sign", "--ks", key, "--v4-signing-enabled", "false", str(apk))
    said = run(apksigner, "verify", "--print-certs", str(apk), capture=True)
    signers = re.findall(r"^Signer #\d+ certificate SHA-256 digest: ([0-9a-f]{64})$", said, re.M)
    if len(signers) != 1:
        sys.exit(f"{apk.name} has {len(signers)} signers, not one")
    if not certificate:
        sys.exit(f"nothing says which key the app is known by. If this is the one, for good:\n  gh variable set HAWK_ANDROID_CERT --body {signers[0]}")
    if signers[0] != certificate.replace(":", "").strip().lower():
        sys.exit(f"signed with another key than HAWK_ANDROID_CERT: {signers[0]}. No phone would take it as an update")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("tag", help="the release's tag, e.g. v1.1.0")
    parser.add_argument("--key", default=str(Path.home() / ".minisign" / "minisign.key"), help="minisign secret key")
    parser.add_argument("--android-key", default=str(Path.home() / ".android" / "hawk-release.jks"), help="the Android app's keystore")
    parser.add_argument("--without-android", action="store_true", help="leave the Android app out of this release")
    parser.add_argument("--repo", help="owner/name; defaults to this checkout's GitHub repository")
    args = parser.parse_args()

    for tool in ("gh", "minisign"):
        if shutil.which(tool) is None:
            sys.exit(f"{tool} isn't installed")
    repo = args.repo or run("gh", "repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner", capture=True).strip()
    tag = args.tag if args.tag.startswith("v") else f"v{args.tag}"
    version = tag[1:]
    beta = "-" in version
    channels = ["beta"] if beta else ["stable", "beta"]

    public_key = run("gh", "variable", "get", "HAWK_UPDATE_PUBKEY", "--repo", repo, capture=True).strip()
    if not public_key:
        sys.exit("the HAWK_UPDATE_PUBKEY repository variable is empty: the builds trust no key")
    if not args.without_android and not Path(args.android_key).is_file():
        sys.exit(f"no {args.android_key} to sign the Android app with (see --help): make it, or pass --without-android")

    with tempfile.TemporaryDirectory() as temporary:
        work = Path(temporary)
        print(f"Downloading {tag} from {repo}")
        manifests = [work / f"hawk-{channel}.json" for channel in channels]
        download = ["gh", "release", "download", tag, "--repo", repo, "--dir", str(work)]
        apk = work / f"hawk-app-{version}-android-arm64.apk"
        sums = work / "SHA256SUMS"
        for path in [*manifests, sums, *([] if args.without_android else [apk])]:
            download += ["--pattern", path.name]
        run(*download)
        contents = {path: json.loads(path.read_text()) for path in manifests}
        for path, manifest in contents.items():
            if manifest["version"] != version:
                sys.exit(f"{path.name} says {manifest['version']}, not {version}")

        lines = [line for line in sums.read_text().splitlines() if not line.endswith(f"  {apk.name}")]
        signed = [*manifests, sums]
        if args.without_android:
            for manifest in contents.values():
                manifest["artifacts"].pop(ANDROID, None)
        else:
            certificate = subprocess.run(
                ["gh", "variable", "get", "HAWK_ANDROID_CERT", "--repo", repo], capture_output=True, text=True
            ).stdout.strip()
            sign_android(apk, args.android_key, certificate)
            data = apk.read_bytes()
            digest = hashlib.sha256(data).hexdigest()
            for manifest in contents.values():
                manifest["artifacts"][ANDROID] |= {"sha256": digest, "size": len(data)}
            lines.append(f"{digest}  {apk.name}")
            signed.append(apk)
        for path, manifest in contents.items():
            path.write_text(json.dumps(manifest, indent=2) + "\n", newline="\n")
        sums.write_text("\n".join(lines) + "\n", newline="\n")

        public_key_file = work / "release.pub"
        public_key_file.write_text(f"untrusted comment: minisign public key\n{public_key}\n")

        def sign(path: Path, comment: str) -> Path:
            run("minisign", "-S", "-s", args.key, "-m", str(path), "-t", comment)
            run("minisign", "-V", "-q", "-p", str(public_key_file), "-m", str(path))
            return path.with_name(path.name + ".minisig")

        print("Signing (minisign asks for the key's password)")
        signatures = [sign(path, f"hawk {version} {channel}") for path, channel in zip(manifests, channels)]

        print(f"Publishing {tag}")
        run("gh", "release", "upload", tag, "--repo", repo, "--clobber", *map(str, signed + signatures))
        if args.without_android:
            assets = run("gh", "release", "view", tag, "--repo", repo, "--json", "assets", "-q", ".assets[].name", capture=True)
            if apk.name in assets.splitlines():
                run("gh", "release", "delete-asset", tag, apk.name, "--repo", repo, "--yes")
        edit = ["gh", "release", "edit", tag, "--repo", repo, "--draft=false"]
        edit += ["--prerelease"] if beta else ["--latest"]
        run(*edit)

        print(f"Pointing the {FEED_TAG} release at {tag}")
        exists = subprocess.run(["gh", "release", "view", FEED_TAG, "--repo", repo], capture_output=True).returncode == 0
        if not exists:
            run(
                "gh", "release", "create", FEED_TAG, "--repo", repo, "--prerelease", "--title", "Update feed",
                "--notes", "Signed manifests of the newest release on each channel, read by hawk-setup, the app and hawk. "
                "Not a release itself: download releases from the list.",
            )
        run("gh", "release", "upload", FEED_TAG, "--repo", repo, "--clobber", *map(str, manifests + signatures))

    print(f"Done: {tag} is out on {' and '.join(channels)}.")


if __name__ == "__main__":
    main()
