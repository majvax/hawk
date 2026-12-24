//! Providers that aren't built in: through acme.sh's scripts, which know
//! more than a hundred, or a program of the admin's own.
//!
//! They run as the relay's user, inside the service's own limits, and see
//! nothing of its environment, where the mail server's password may be.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Deserialize;
use tokio::process::Command;

type Env = BTreeMap<String, String>;

/// Loads acme.sh without running a command of it, then the provider's
/// script, and calls the function every such script has.
const CALL_ACME_SH: &str = r#"
. "$HAWK_ACME_SH" >/dev/null || exit 1
. "$HAWK_ACME_SH_SCRIPT" || exit 1
"$HAWK_ACME_SH_CALL" "$HAWK_ACME_SH_NAME" "$HAWK_ACME_SH_VALUE"
"#;

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcmeSh {
    /// Its name there, such as `dns_gandi_livedns`.
    api: String,
    /// The folder acme.sh is in.
    #[serde(default = "acme_sh_folder")]
    path: PathBuf,
    /// The provider's keys, named as acme.sh does.
    #[serde(default)]
    env: Env,
}

fn acme_sh_folder() -> PathBuf {
    "/opt/acme.sh".into()
}

impl AcmeSh {
    pub fn check(&self) -> Result<(), String> {
        let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
        if !self.api.starts_with("dns_") || !self.api.bytes().all(plain) {
            return Err("api is the name of one of acme.sh's DNS scripts, like dns_gandi_livedns".into());
        }
        check_path(&self.path)?;
        check_env(&self.env)
    }

    /// `rm` is what acme.sh calls removing.
    pub async fn run(&self, call: &str, name: &str, value: &str, scratch: &Path) -> Result<(), String> {
        let program = self.path.join("acme.sh");
        let script = self.path.join("dnsapi").join(format!("{}.sh", self.api));
        for needed in [&program, &script] {
            std::fs::File::open(needed).map_err(|error| format!("{}: {error}", needed.display()))?;
        }
        let mut command = Command::new("sh");
        command
            .args(["-c", CALL_ACME_SH])
            .env("HAWK_ACME_SH", &program)
            .env("HAWK_ACME_SH_SCRIPT", &script)
            .env("HAWK_ACME_SH_CALL", format!("{}_{call}", self.api))
            .env("HAWK_ACME_SH_NAME", name)
            .env("HAWK_ACME_SH_VALUE", value)
            .env("LE_WORKING_DIR", &self.path)
            // Where it notes the keys it was given: gone with the record.
            .env("LE_CONFIG_HOME", scratch)
            .env("NO_TIMESTAMP", "1");
        run(command, &self.env, scratch).await.map_err(|error| format!("acme.sh's {}: {error}", self.api))
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    path: PathBuf,
    #[serde(default)]
    env: Env,
}

impl Program {
    pub fn check(&self) -> Result<(), String> {
        check_path(&self.path)?;
        check_env(&self.env)
    }

    pub async fn run(&self, call: &str, name: &str, value: &str, scratch: &Path) -> Result<(), String> {
        let mut command = Command::new(&self.path);
        command.args([call, name, value]);
        run(command, &self.env, scratch).await.map_err(|error| format!("{} {call}: {error}", self.path.display()))
    }
}

fn check_path(path: &Path) -> Result<(), String> {
    if path.has_root() { Ok(()) } else { Err(format!("path has to be the whole path, not {}", path.display())) }
}

fn check_env(env: &Env) -> Result<(), String> {
    match env.iter().find(|(name, value)| name.is_empty() || name.contains(['=', '\0']) || value.contains('\0')) {
        Some((name, _)) => Err(format!("env: {name:?} can't be a variable")),
        None => Ok(()),
    }
}

async fn run(mut command: Command, env: &Env, scratch: &Path) -> Result<(), String> {
    // Set by the caller, for itself. The rest starts from nothing.
    let own: Vec<_> = command
        .as_std()
        .get_envs()
        .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
        .collect();
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    command
        .env_clear()
        .env("PATH", path)
        .env("HOME", scratch)
        .envs(env)
        .envs(own)
        .current_dir(scratch)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let program = command.as_std().get_program().to_string_lossy().into_owned();
    let child = command.spawn().map_err(|error| match error.kind() {
        // As in the Docker image.
        std::io::ErrorKind::NotFound if program == "sh" => "it needs a shell, and there's none here".to_owned(),
        _ => format!("{program} can't be run: {error}"),
    })?;
    let output = child.wait_with_output().await;
    let output = output.map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let said = last_words(&output.stderr, env).or_else(|| last_words(&output.stdout, env));
    Err(said.unwrap_or_else(|| format!("it failed without saying why ({})", output.status)))
}

/// The end of what it printed, without the keys: it's for the log.
fn last_words(printed: &[u8], env: &Env) -> Option<String> {
    let mut text = String::from_utf8_lossy(printed).into_owned();
    for secret in env.values().filter(|value| value.len() >= 4) {
        text = text.replace(secret.as_str(), "•••");
    }
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let end = lines[lines.len().saturating_sub(3)..].join("; ");
    let end: String = end.chars().filter(|character| !character.is_control()).take(300).collect();
    (!end.is_empty()).then_some(end)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("hawk-dns-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.join("dnsapi")).unwrap();
            Self(path)
        }
        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            path
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn env(token: &str) -> Env {
        [("TOKEN".to_owned(), token.to_owned())].into()
    }

    #[tokio::test]
    async fn a_program_gets_what_it_needs_and_no_more() {
        let folder = Folder::new("program");
        let path = folder.write("dns", "#!/bin/sh\necho \"$@ $TOKEN\" > said\nenv > env\n");
        let program = Program { path, env: env("hunter2") };
        program.run("add", "_acme-challenge.a.example", "-proof; $(x)", &folder.0).await.unwrap();
        let read = |name: &str| std::fs::read_to_string(folder.0.join(name)).unwrap();
        assert_eq!(read("said"), "add _acme-challenge.a.example -proof; $(x) hunter2\n");
        // cargo sets it for tests; a relay has HAWK_SMTP_URL and the like.
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some() && !read("env").contains("CARGO"), "{}", read("env"));
    }

    #[tokio::test]
    async fn a_failure_says_why_without_the_keys() {
        let folder = Folder::new("failure");
        let path = folder.write("dns", "#!/bin/sh\necho out\necho \"no zone for $TOKEN\" >&2\nexit 3\n");
        let program = Program { path: path.clone(), env: env("hunter2") };
        let error = program.run("add", "n", "v", &folder.0).await.unwrap_err();
        assert_eq!(error, format!("{} add: no zone for •••", path.display()));
        let missing = Program { path: "/nowhere/dns".into(), env: Env::new() };
        assert!(missing.run("add", "n", "v", &folder.0).await.unwrap_err().contains("No such file"));
    }

    /// What's relied on of acme.sh: loaded without arguments it only
    /// prints its help, and scripts are functions named after the file.
    #[tokio::test]
    async fn calls_the_functions_of_acme_sh() {
        let folder = Folder::new("acmesh");
        folder.write("acme.sh", "main() {\n  [ -z \"$1\" ] && echo help && return\n  exit 9\n}\n_err() { echo \"$1\" >&2; }\nmain \"$@\"\n");
        let script = "dns_x_add() { echo \"$1 $2 $TOKEN\" > \"$LE_CONFIG_HOME/record\"; }\n\
                      dns_x_rm() { rm \"$LE_CONFIG_HOME/record\" 2>/dev/null || { _err 'no record'; return 1; }; }\n";
        folder.write("dnsapi/dns_x.sh", script);
        let script = AcmeSh { api: "dns_x".into(), path: folder.0.clone(), env: env("t") };
        script.run("add", "name", "value", &folder.0).await.unwrap();
        assert_eq!(std::fs::read_to_string(folder.0.join("record")).unwrap(), "name value t\n");
        script.run("rm", "name", "value", &folder.0).await.unwrap();
        assert_eq!(script.run("rm", "name", "value", &folder.0).await.unwrap_err(), "acme.sh's dns_x: no record");
        let other = AcmeSh { api: "dns_y".into(), ..script };
        assert!(other.run("add", "n", "v", &folder.0).await.unwrap_err().contains("dns_y.sh: No such file"));
    }
}
