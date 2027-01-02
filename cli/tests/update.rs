//! `hawk update`, from a release in a folder, signed for the test.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use minisign::KeyPair;
use serde_json::json;

const HAWK: &str = if cfg!(windows) { "hawk.exe" } else { "hawk" };

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hawk-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        // One that isn't the tests' own, to be replaced.
        std::fs::copy(env!("CARGO_BIN_EXE_hawk"), folder.join(HAWK)).unwrap();
        Self(folder)
    }

    /// A release whose `hawk` only says that it's `says`.
    fn release(&self, keys: &KeyPair, version: &str, says: &str) {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let (os, kind) = if cfg!(windows) { ("windows", ".exe") } else { ("linux", "") };
        let file = format!("hawk-{version}-{os}-{arch}{kind}");
        program(&self.0.join(&file), says);
        let size = std::fs::metadata(self.0.join(&file)).unwrap().len();
        let sha256 = hawk_update::sha256_file(&self.0.join(&file)).unwrap();
        let artifact = json!({ "url": format!("https://example.com/v{version}/{file}"), "sha256": sha256, "size": size });
        let manifest = json!({ "version": version, "channel": "beta", "protocol": 1, "released_at": "2027-01-02T00:00:00Z",
            "artifacts": { format!("hawk-{os}-{arch}"): artifact } });
        let body = manifest.to_string();
        let signature = minisign::sign(Some(&keys.pk), &keys.sk, Cursor::new(&body), None, None).unwrap();
        std::fs::write(self.0.join("hawk-beta.json"), body).unwrap();
        std::fs::write(self.0.join("hawk-beta.json.minisig"), signature.to_string()).unwrap();
    }

    fn update(&self, keys: &KeyPair, more: &[&str]) -> Output {
        let mut hawk = Command::new(self.0.join(HAWK));
        hawk.args(["update", "--channel", "beta", "--public-key", &keys.pk.to_base64(), "--from"]).arg(&self.0).args(more);
        hawk.output().unwrap()
    }

    fn version(&self) -> String {
        let said = Command::new(self.0.join(HAWK)).arg("--version").output().unwrap();
        String::from_utf8(said.stdout).unwrap().trim().to_owned()
    }
}

/// Windows runs no scripts under such a name.
fn program(path: &Path, says: &str) {
    if !cfg!(windows) {
        return std::fs::write(path, format!("#!/bin/sh\necho hawk {says}\n")).unwrap();
    }
    let source = path.with_extension("rs");
    std::fs::write(&source, format!("fn main() {{ println!(\"hawk {says}\") }}")).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    assert!(Command::new(rustc).args(["--crate-name", "other", "-o"]).arg(path).arg(&source).status().unwrap().success());
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn says(output: &Output, text: &str) -> bool {
    String::from_utf8_lossy(&output.stderr).contains(text)
}

fn left(folder: &Path) -> bool {
    [".hawk.new", ".hawk.new.partial", "hawk.new.exe", "hawk.new.exe.partial"].iter().any(|name| folder.join(name).exists())
}

#[test]
fn it_takes_the_place_of_the_one_that_runs() {
    let (folder, keys) = (Folder::new("new"), KeyPair::generate_unencrypted_keypair().unwrap());
    let before = folder.version();
    folder.release(&keys, "99.1.0", "99.1.0");
    let looked = folder.update(&keys, &["--check"]);
    assert!(looked.status.success() && says(&looked, "hawk 99.1.0 is out"), "{looked:?}");
    assert_eq!(folder.version(), before);
    let updated = folder.update(&keys, &[]);
    assert!(updated.status.success() && says(&updated, "hawk 99.1.0 is installed"), "{updated:?}");
    assert_eq!(folder.version(), "hawk 99.1.0");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(folder.0.join(HAWK)).unwrap().permissions().mode() & 0o777, 0o755);
    }
    assert!(!left(&folder.0));
}

#[test]
fn nothing_else_does() {
    let (folder, keys) = (Folder::new("no"), KeyPair::generate_unencrypted_keypair().unwrap());
    let before = folder.version();
    let refuses = |keys: &KeyPair, why: &str| {
        let refused = folder.update(keys, &[]);
        assert!(!refused.status.success() && says(&refused, why), "{refused:?}");
        assert_eq!(folder.version(), before);
        assert!(!left(&folder.0));
    };
    // One that isn't what it should be, or doesn't start.
    folder.release(&keys, "99.1.0", "1.0.0");
    refuses(&keys, "this one stays");
    // Somebody else's.
    folder.release(&keys, "99.1.0", "99.1.0");
    refuses(&KeyPair::generate_unencrypted_keypair().unwrap(), "signature");
    // Changed after it was signed.
    for file in std::fs::read_dir(&folder.0).unwrap().flatten().filter(|file| file.file_name().to_string_lossy().starts_with("hawk-99")) {
        let mut changed = std::fs::read(file.path()).unwrap();
        *changed.last_mut().unwrap() ^= 1;
        std::fs::write(file.path(), changed).unwrap();
    }
    refuses(&keys, "SHA-256");
    // And nothing older, signed or not.
    folder.release(&keys, "0.9.0", "0.9.0");
    let older = folder.update(&keys, &[]);
    assert!(older.status.success() && says(&older, "You have the newest"), "{older:?}");
    assert_eq!(folder.version(), before);
}
