//! The real `hawk` in a terminal of its own, with a real relay and the real
//! agent: signing in, the list, a terminal, leaving it and coming back.
//!
//!   cargo build -p hawk-relay -p hawk-agent
//!   HAWK_RELAY_BIN=target/debug/hawk-relay HAWK_AGENT_BIN=target/debug/hawk-agent cargo test -p hawk-cli -- --ignored
#![cfg(target_os = "linux")]

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hawk_client::account::Identity;
use hawk_client::api::{Api, LogIn, Method, RelayAddress, SignUp};
use hawk_client::crypto::to_base64;
use hawk_client::enrollment::Code;
use hawk_client::fleets;
use hawk_client::protocol::{Event, Machine};
use hawk_client::saved;
use hawk_client::socket::{self, Incoming};
use serde_json::{Value, json};

const EMAIL: &str = "me@example.com";
/// Somebody else there.
const SAM: &str = "sam@example.com";
const PASSWORD: &str = "a long enough password";
const F12: &str = "\x1b[24~";

fn now() -> i64 {
    std::time::UNIX_EPOCH.elapsed().unwrap().as_secs().cast_signed()
}

fn built(name: &str) -> PathBuf {
    PathBuf::from("..").join(std::env::var(name).unwrap_or_else(|_| panic!("set {name} to what was built")))
}

/// A relay, and an account on it with this computer, twice: `this-pc` and
/// `server`.
struct World {
    folder: PathBuf,
    address: String,
    port: u16,
    relay: Child,
    agents: Vec<Child>,
}

impl Drop for World {
    fn drop(&mut self) {
        for process in self.agents.iter_mut().chain([&mut self.relay]) {
            let _ = process.kill();
            let _ = process.wait();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl World {
    async fn start() -> Self {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let folder = std::env::temp_dir().join(format!("hawk-cli-{}-{port}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let address = format!("http://localhost:{port}");
        let mut relay = Self::relay(&folder, port);
        let mut lines = BufReader::new(relay.stdout.take().unwrap()).lines();
        let invite = lines
            .by_ref()
            .map_while(Result::ok)
            .find_map(|line| line.split_once("/invite/").map(|(_, token)| token.trim().to_owned()))
            .expect("the relay prints an invite for its first account");
        std::thread::spawn(move || lines.for_each(drop));
        let mut world = Self { folder, address, port, relay, agents: Vec::new() };
        world.answers();
        let api = Api::new(RelayAddress::parse(&world.address).unwrap(), None, None).unwrap();
        let SignUp::Done(me) = api.sign_up(Some(&invite), EMAIL, PASSWORD, None).await.unwrap() else { panic!("it waits") };
        let invite: Value = api.post("/api/admin/invites", &json!({})).await.unwrap();
        let sams = Api::new(RelayAddress::parse(&world.address).unwrap(), None, None).unwrap();
        assert!(matches!(sams.sign_up(invite["token"].as_str(), SAM, PASSWORD, None).await, Ok(SignUp::Done(_))));
        world.enroll(&api, &me.identity, "this-pc", "0123456789ABCDEFGHJKMNPQR").await;
        world.enroll(&api, &me.identity, "server", "RQPNMKJHGFEDCBA9876543210").await;
        world
    }

    async fn signed_in() -> Self {
        let world = Self::start().await;
        let signed_in = world.said(&["login", &world.address, "--email", EMAIL], &format!("{PASSWORD}\n"));
        assert!(signed_in.status.success(), "{signed_in:?}");
        world
    }

    fn relay(folder: &std::path::Path, port: u16) -> Child {
        Command::new(built("HAWK_RELAY_BIN"))
            .env_clear()
            .env("HOST", "127.0.0.1")
            .env("PORT", port.to_string())
            .env("PUBLIC_URL", format!("http://localhost:{port}"))
            .env("HAWK_SERVER_ROOT", folder)
            .env("HAWK_DB_PATH", folder.join("hawk.db"))
            .env("NO_COLOR", "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn answers(&self) {
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", self.port)).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the relay doesn't answer");
    }

    /// As after an update, or a crash.
    fn restart_relay(&mut self) {
        self.relay.kill().unwrap();
        self.relay.wait().unwrap();
        self.relay = Self::relay(&self.folder, self.port);
        let lines = BufReader::new(self.relay.stdout.take().unwrap()).lines();
        std::thread::spawn(move || lines.for_each(drop));
        self.answers();
    }

    /// As if the last one was entered an hour ago.
    fn forget_codes(&self) {
        let db = rusqlite::Connection::open(self.folder.join("hawk.db")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db.execute("UPDATE sessions SET step_up_at = step_up_at - 3600", []).unwrap();
    }

    fn agent(&self, name: &str, arguments: &[&str]) -> Command {
        let mut agent = Command::new(built("HAWK_AGENT_BIN"));
        // Never the desktop this runs on, nor its user's history.
        agent.env_remove("WAYLAND_DISPLAY").env_remove("XDG_RUNTIME_DIR").env("HISTFILE", "/dev/null").env("PS1", "$ ");
        agent.arg("--state").arg(self.folder.join(name)).args(arguments);
        agent
    }

    /// Installs the agent with a code, as if it was another computer.
    fn install(&mut self, name: &str, typed: &str) {
        let done = self.agent(name, &["enroll", "--relay", &self.address, "--code", typed, "--shell", "on", "--files", "on"]).output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        // Not the real user's downloads.
        let config = self.folder.join(name).join("config.toml");
        let written = std::fs::read_to_string(&config).unwrap();
        assert!(written.contains("drop_dir = \"\""));
        let drop = format!("drop_dir = \"{}\"", self.folder.join(name).join("drop").display());
        std::fs::write(&config, written.replace("drop_dir = \"\"", &drop)).unwrap();
        self.agents.push(self.agent(name, &["run", "--as-self"]).spawn().unwrap());
    }

    async fn enroll(&mut self, api: &Api, me: &Identity, name: &str, typed: &str) {
        let (code, mut list) = (Code::parse(typed), fleets::own(api, me, EMAIL, now()).await.unwrap());
        let _: Value = fleets::register(api, &list, &list.fleet.id, &code).await.unwrap();
        self.install(name, typed);
        let (_sender, mut receiver) = socket::connect(api).await.unwrap();
        let machine: Machine = loop {
            if let Incoming::Event(event) = receiver.next().await.unwrap()
                && let Event::Snapshot { machines, .. } = *event
            {
                break machines.into_iter().find(|machine| machine.fleet.is_none()).unwrap();
            }
        };
        let into = list.fleet.id.clone();
        fleets::add_machine(api, me, &mut list, now(), &machine, &code, &into).await.unwrap();
        let path = format!("/api/machines/{}", machine.id);
        let _ = api.submit(Method::PATCH, &path, &json!({ "name": name })).await;
    }

    fn hawk(&self, arguments: &[&str]) -> Command {
        let mut hawk = Command::new(env!("CARGO_BIN_EXE_hawk"));
        hawk.env("HAWK_KEEP_IN", self.folder.join("kept")).env("TERM", "xterm-256color").args(arguments);
        hawk
    }

    /// As the other account.
    fn sams(&self, arguments: &[&str]) -> Command {
        let mut hawk = self.hawk(arguments);
        hawk.env("HAWK_KEEP_IN", self.folder.join("sams"));
        hawk
    }

    fn signs_in_sam(&self) {
        let mut login = self.sams(&["login", &self.address, "--email", SAM]).stdin(Stdio::piped()).spawn().unwrap();
        login.stdin.take().unwrap().write_all(format!("{PASSWORD}\n").as_bytes()).unwrap();
        assert!(login.wait().unwrap().success());
    }

    /// Every machine, and whether it's in a fleet.
    fn added(&self) -> Vec<bool> {
        let all: Value = serde_json::from_slice(&self.said(&["machines", "--json"], "").stdout).unwrap();
        all.as_array().unwrap().iter().map(|machine| machine["added"].as_bool().unwrap()).collect()
    }

    fn said(&self, arguments: &[&str], typed: &str) -> Output {
        let mut hawk = self.hawk(arguments);
        let mut hawk = hawk.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        hawk.stdin.take().unwrap().write_all(typed.as_bytes()).unwrap();
        hawk.wait_with_output().unwrap()
    }
}

/// `hawk` in a terminal, as a person has it.
struct Person {
    hawk: Child,
    terminal: File,
    shown: Arc<Mutex<String>>,
}

impl Person {
    fn start(mut hawk: Command) -> Self {
        let (mut ours, mut theirs) = (0, 0);
        let size = libc::winsize { ws_row: 24, ws_col: 90, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: both are written before they're read, and owned once each below.
        let (terminal, side) = unsafe {
            assert_eq!(libc::openpty(&mut ours, &mut theirs, std::ptr::null_mut(), std::ptr::null(), &size), 0);
            libc::fcntl(ours, libc::F_SETFD, libc::FD_CLOEXEC);
            (File::from_raw_fd(ours), File::from_raw_fd(theirs))
        };
        hawk.stdin(side.try_clone().unwrap()).stdout(side.try_clone().unwrap()).stderr(side.try_clone().unwrap());
        // SAFETY: only system calls, which may be made there.
        unsafe {
            hawk.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let hawk = hawk.spawn().unwrap();
        drop(side);
        let shown = Arc::new(Mutex::new(String::new()));
        let (mut reading, into) = (terminal.try_clone().unwrap(), Arc::clone(&shown));
        std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(read @ 1..) = reading.read(&mut buffer) {
                into.lock().unwrap_or_else(PoisonError::into_inner).push_str(&String::from_utf8_lossy(&buffer[..read]));
            }
        });
        Self { hawk, terminal, shown }
    }

    fn types(&mut self, text: &str) {
        self.terminal.write_all(text.as_bytes()).unwrap();
    }

    /// The rest of the line after it.
    fn reads(&self, text: &str) -> String {
        self.sees(text);
        std::thread::sleep(Duration::from_millis(100));
        let shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        shown.split(['\r', ' ']).next().unwrap().to_owned()
    }

    /// Waits for it, and forgets all that came until then.
    fn sees(&self, text: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(at) = shown.find(text) {
                shown.drain(..at + text.len());
                return;
            }
            drop(shown);
            std::thread::sleep(Duration::from_millis(20));
        }
        let shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner).clone();
        panic!("never saw {text:?}, but {:?}", shown.chars().take(1500).collect::<String>());
    }

    fn resizes(&self, cols: u16, rows: u16) {
        let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
        // SAFETY: it only reads the size.
        assert_eq!(unsafe { libc::ioctl(self.terminal.as_raw_fd(), libc::TIOCSWINSZ, &size) }, 0);
    }

    fn ends_with(mut self, code: i32) {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Some(status) = self.hawk.try_wait().unwrap() {
                assert_eq!(status.code(), Some(code), "{:?}", self.shown.lock().unwrap_or_else(PoisonError::into_inner));
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.hawk.kill();
        panic!("it didn't end, but showed {:?}", self.shown.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

/// What an authenticator app shows for a base32 secret, at that time.
fn totp(secret: &str, at: i64) -> String {
    let (mut bits, mut buffer, mut key) = (0, 0u32, Vec::new());
    for symbol in secret.bytes().filter(u8::is_ascii_alphanumeric) {
        let value = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".iter().position(|known| *known == symbol).unwrap();
        buffer = (buffer << 5) | u32::try_from(value).unwrap();
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            key.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &key);
    let tag = ring::hmac::sign(&key, &(at / 30).to_be_bytes());
    let at = usize::from(tag.as_ref()[19] & 0xf);
    let number = u32::from_be_bytes(tag.as_ref()[at..at + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", number % 1_000_000)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn terminals_through_a_real_relay() {
    let mut world = World::start().await;

    // Not signed in, a wrong password, then the right one.
    let refused = world.said(&["machines"], "");
    assert!(!refused.status.success() && text(&refused.stderr).contains("hawk login"), "{refused:?}");
    let address = world.address.clone();
    let login = ["login", &address, "--email", EMAIL];
    let refused = world.said(&login, "another password\n");
    assert!(!refused.status.success(), "{refused:?}");
    let signed_in = world.said(&login, &format!("{PASSWORD}\n"));
    assert!(signed_in.status.success() && text(&signed_in.stderr).contains("as me@example.com"), "{signed_in:?}");

    let list = world.said(&["machines"], "");
    assert!(text(&list.stdout).contains("online"), "{list:?}");
    let list: Value = serde_json::from_slice(&world.said(&["machines", "--json"], "").stdout).unwrap();
    assert_eq!((&list[0]["online"], &list[0]["mine"]), (&Value::from(true), &Value::from(true)));
    assert_eq!(list.as_array().unwrap().len(), 2);
    let name = "this-pc";
    let refused = world.said(&["shell", "nowhere"], "");
    assert!(text(&refused.stderr).contains("no machine called nowhere"), "{refused:?}");

    // A terminal as big as this one, which grows with it.
    let mut person = Person::start(world.hawk(&["shell", name]));
    person.sees("F12 leaves it running");
    person.types("stty size; echo ma''rk-1\r");
    person.sees("24 90");
    person.sees("mark-1");
    person.resizes(100, 30);
    std::thread::sleep(Duration::from_millis(300));
    person.types("stty size\r");
    person.sees("30 100");
    // Ctrl+C is for the program there, not for hawk.
    person.types("sh -c 'echo run\"\"ning; exec sleep 100'\r");
    person.sees("running");
    person.types("\x03");
    person.types("kept=ye''s; echo ma''rk-2\r");
    person.sees("mark-2");
    person.types(F12);
    person.sees("goes on for");
    person.ends_with(0);

    // Back in the same one, with what was there, and through a restart of the relay.
    let mut person = Person::start(world.hawk(&["shell", name]));
    person.sees("Back in the");
    person.sees("mark-2");
    std::thread::sleep(Duration::from_millis(500));
    person.types("echo $kept-ma''rk-3\r");
    person.sees("yes-mark-3");
    world.restart_relay();
    person.sees("Waiting for it to come back");
    person.sees("mark-3");
    std::thread::sleep(Duration::from_millis(500));
    person.types("echo $kept-ma''rk-4\r");
    person.sees("yes-mark-4");
    person.types("exit 7\r");
    person.ends_with(7);

    // All of it on one screen.
    let mut person = Person::start(world.hawk(&[]));
    person.sees("online");
    person.types("/this\rt");
    person.sees("F12 leaves it running");
    person.types("echo ma''rk-5\r");
    person.sees("mark-5");
    person.types(F12);
    person.sees("without you");
    person.types("q");
    person.ends_with(0);

    // With a second factor: for signing in, and for a terminal once that was a while ago.
    let api = Api::new(RelayAddress::parse(&world.address).unwrap(), None, None).unwrap();
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("it asks for a code already") };
    let header = json!({ "name": "Backup", "language": "shell", "minutes": 5, "account": "user", "at": 0 });
    let sealed = to_base64(&saved::seal(&me.identity, "0123456789abcdef", &header.to_string(), "echo backed up"));
    let kept = json!({ "sealed": sealed, "replaces": null });
    api.text(Method::PUT, "/api/account/scripts/0123456789abcdef", Some(&kept)).await.unwrap();
    assert!(text(&world.said(&["scripts"], "").stdout).starts_with("Backup  shell"));
    assert_eq!(text(&world.said(&["run", name, "--saved", "backup"], "").stdout), "backed up\n");
    let setup: Value = api.post("/api/account/mfa/totp/setup", &json!({})).await.unwrap();
    let secret = setup["secret"].as_str().unwrap();
    let added = json!({
        "secret": secret, "code": totp(secret, now()), "label": "test",
        "password": api.auth_key(EMAIL, PASSWORD).await.unwrap().as_str(),
    });
    let added: Value = api.post("/api/account/mfa/totp", &added).await.unwrap();
    let recovery = |index: usize| added["recoveryCodes"][index].as_str().unwrap();
    let mut person = Person::start(world.hawk(&login));
    person.sees("Password: ");
    person.types(&format!("{PASSWORD}\r"));
    person.sees("recovery code: ");
    person.types(&format!("{}\r", recovery(0)));
    person.sees("as me@example.com");
    person.ends_with(0);

    world.forget_codes();
    let mut person = Person::start(world.hawk(&["shell", name]));
    person.sees("Code from your authenticator app: ");
    person.types("000000\r");
    person.sees("Code from your authenticator app: ");
    person.types(&format!("{}\r", recovery(1)));
    person.sees("Back in the");
    person.sees("mark-5");
    std::thread::sleep(Duration::from_millis(500));
    person.types("exit\r");
    person.ends_with(0);
    world.forget_codes();
    let mut person = Person::start(world.hawk(&["run", name, "server", "-c", "echo ma''rk-6"]));
    person.sees("Code from your authenticator app: ");
    person.types(&format!("{}\r", recovery(2)));
    person.sees("server, this-pc: Done");
    person.sees("mark-6");
    person.ends_with(0);

    // A setting, from the machine's page.
    world.forget_codes();
    let config = || std::fs::read_to_string(world.folder.join(name).join("config.toml")).unwrap();
    let files = |config: &str| config.split("[files]").nth(1).unwrap().lines().nth(1).unwrap().to_owned();
    assert!(files(&config()).starts_with("enabled = true"), "{}", config());
    let mut person = Person::start(world.hawk(&[]));
    person.sees("server");
    person.types("/this\r");
    person.sees("cores,");
    person.types("\t\t\t\t");
    person.sees("Screens");
    person.types("jj\r");
    person.sees("changed");
    person.types("w");
    person.sees("→ Off");
    assert!(files(&config()).starts_with("enabled = true"));
    person.types("y");
    person.sees("authenticator");
    person.types("000000\r");
    person.sees("Checking");
    person.sees("authenticator");
    person.types(&format!("{}\r", recovery(3)));
    person.sees("Saved.");
    assert!(files(&config()).starts_with("enabled = false"), "{}", config());
    // A way to be told, which the relay wants a code for.
    world.forget_codes();
    person.types("\t");
    person.sees("way…");
    person.types("jjjjjj\r\r");
    person.sees("address");
    person.types("https://ntfy.example.com/mine\r");
    person.sees("name");
    person.types("\r");
    person.sees("authenticator");
    person.types(&format!("{}\r", recovery(4)));
    person.sees("Added.");
    // And as a command, which says where to find its address.
    world.forget_codes();
    let mut other = Person::start(world.hawk(&["way", "add", "ntfy", "--name", "Second"]));
    other.sees("ntfy.sh/your-topic");
    other.types("https://ntfy.example.com/second\r");
    other.sees("Code from your authenticator app: ");
    // The next one: it can be the same as when it was set up, and each works once.
    other.types(&format!("{}\r", totp(secret, now() + 30)));
    other.sees("Added.");
    other.ends_with(0);
    person.types("\x03");
    person.ends_with(0);

    // So does access for someone.
    world.forget_codes();
    let mut person = Person::start(world.hawk(&["share", "this-pc", SAM, "--may", "health"]));
    person.sees("authenticator app: ");
    person.types(&format!("{}\r", recovery(6)));
    person.sees("has access until revoked");
    person.ends_with(0);

    // A code for a new machine takes one too.
    world.forget_codes();
    let mut person = Person::start(world.hawk(&["add"]));
    person.sees("authenticator app: ");
    person.types(&format!("{}\r", recovery(5)));
    person.sees("--code ");
    person.sees("Waiting for it");
    person.types("\x03");
    person.ends_with(0);

    // And one of its settings, as a command.
    world.forget_codes();
    let mut person = Person::start(world.hawk(&["set", "this-pc", "metrics.history_days=8", "--yes"]));
    person.sees("authenticator app: ");
    person.types(&format!("{}\r", recovery(9)));
    person.sees("Saved.");
    person.ends_with(0);

    // And changing something on the relay, as a command and on its pages.
    world.forget_codes();
    let mut person = Person::start(world.hawk(&["relay", "disable", SAM]));
    person.sees("authenticator app: ");
    person.types(&format!("{}\r", recovery(7)));
    person.sees("can't sign in");
    person.ends_with(0);
    world.forget_codes();
    let mut person = Person::start(world.hawk(&["relay"]));
    person.sees("Certificate");
    person.types("i");
    person.sees("Sure?");
    person.types("y");
    person.sees("authenticator");
    person.types("000000\r");
    person.sees("right");
    person.types(&format!("{}\r", recovery(8)));
    person.sees("/invite/");
    person.types("\rq");
    person.ends_with(0);

    let out = world.said(&["logout"], "");
    assert!(out.status.success(), "{out:?}");
    assert!(!std::fs::read_to_string(world.folder.join("kept")).unwrap().contains("privateKey"));
    assert!(!world.said(&["machines"], "").status.success());
}

/// On one machine, as if it ran here; on two, together.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn scripts_through_a_real_relay() {
    let mut world = World::signed_in().await;
    let name = "this-pc";
    let file = world.folder.join("try.sh");
    std::fs::write(&file, "echo \"$((40 + 2))\"; echo no >&2; exit 3\n").unwrap();
    let file = file.to_str().unwrap();
    let one = world.said(&["run", name, file], "");
    assert_eq!((one.status.code(), text(&one.stdout).as_str()), (Some(3), "42\nno\n"), "{one:?}");
    let typed = world.said(&["run", name, "-"], "#!/bin/sh\necho from stdin\n");
    assert_eq!((typed.status.code(), text(&typed.stdout).as_str()), (Some(0), "from stdin\n"), "{typed:?}");

    // Longer than one message, and more than is on its way at once.
    let long = format!("# {}\nseq 1 60000\n", "x".repeat(40_000));
    let long = world.said(&["run", name, "-"], &long);
    assert!(long.status.success() && text(&long.stdout).ends_with("\n59999\n60000\n"), "{:?}", long.status);
    assert_eq!(text(&long.stdout).lines().count(), 60_000);

    let both = world.said(&["run", "--all", "--yes", "-c", "echo same; echo $RANDOM"], "");
    let said = text(&both.stdout);
    assert!(both.status.success() && said.starts_with("== server, this-pc: Done\n(on server;"), "{both:?}");
    let both = world.said(&["run", name, "server", "--json", "-c", "exit 4"], "");
    let results: Value = serde_json::from_slice(&both.stdout).unwrap();
    assert_eq!(both.status.code(), Some(1));
    assert_eq!((&results[0]["code"], &results[1]["state"]), (&json!(4), &json!("done")));

    for (wrong, why) in [
        (&["run", name, "--language", "cmd", "-c", "dir"][..], "it doesn't run Command Prompt scripts"),
        (&["run", name, "--as", "system", "-c", "id"], "as root"),
        (&["run", "-c", "id"], "on which machines"),
        (&["run", name, "missing.sh"], "missing.sh can't be read"),
        (&["run", name, "--saved", "Backup"], "no saved script called Backup"),
    ] {
        let refused = world.said(wrong, "");
        assert!(!refused.status.success() && text(&refused.stderr).contains(why), "{refused:?}");
    }

    // Asked first, when it's for all of them. Ctrl+C stops it there.
    let mut person = Person::start(world.hawk(&["run", "--all", "-c", "echo on; sleep 100"]));
    person.sees("on 2 machines: server, this-pc? [y/N] ");
    person.types("y\r");
    person.sees("2 running");
    std::thread::sleep(Duration::from_millis(500));
    person.types("\x03");
    person.sees("server, this-pc: Stopped");
    person.sees("2 failed");
    person.ends_with(1);

    let sent = world.said(&["run", name, "--detach", "-c", "sleep 1"], "");
    assert!(sent.status.success() && text(&sent.stderr).contains("Sent to 1 machine"), "{sent:?}");

    let person = Person::start(world.hawk(&["run", name, "-c", "echo be''fore; sleep 3; echo af''ter"]));
    person.sees("before");
    world.restart_relay();
    person.sees("after");
    person.ends_with(0);
}

/// What ran before, and what waits for a machine that's off.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn earlier_runs_through_a_real_relay() {
    let mut world = World::signed_in().await;
    let prints = |world: &World, arguments: &[&str]| text(&world.said(arguments, "").stdout);
    let until = |world: &World, arguments: &[&str], says: &str| {
        for _ in 0..100 {
            if prints(world, arguments).contains(says) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("never {says}: {:?}", world.said(arguments, ""));
    };
    let both = world.said(&["run", "this-pc", "server", "-c", "echo up''dated"], "");
    assert!(both.status.success(), "{both:?}");
    until(&world, &["runs"], "2 done");
    let shown = prints(&world, &["runs", "show", "echo up''dated"]);
    assert!(shown.starts_with("== server, this-pc: Done\nupdated\n"), "{shown}");

    // Left running: the relay knows nothing of it until it's over.
    let sent = world.said(&["run", "this-pc", "--detach", "-c", "echo on; sleep 60; echo no"], "");
    let sent = text(&sent.stderr);
    let run = sent.split("`hawk runs show ").nth(1).and_then(|rest| rest.split('`').next()).unwrap_or_else(|| panic!("{sent}"));
    assert!(!prints(&world, &["runs"]).contains(run));
    until(&world, &["runs", "--ask"], "Running");
    let mut person = Person::start(world.hawk(&["runs", "show", run]));
    // What it printed, not its name.
    person.sees("on\r\n");
    person.types("\x03");
    person.ends_with(130);
    let stopped = world.said(&["runs", "stop", run], "");
    assert!(stopped.status.success() && text(&stopped.stderr).contains("this-pc: Stopped"), "{stopped:?}");
    assert!(!world.said(&["runs", "stop", run], "").status.success());
    until(&world, &["runs", "show", run, "--json"], "\"stopped\"");

    // The second agent goes off.
    let mut off = world.agents.pop().unwrap();
    off.kill().unwrap();
    off.wait().unwrap();
    for _ in 0..100 {
        if text(&world.said(&["run", "server", "-c", "true"], "").stderr).contains("it's offline") {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let refused = world.said(&["run", "server", "--wait", "8d", "-c", "true"], "");
    assert!(!refused.status.success() && text(&refused.stderr).contains("a week at most"), "{refused:?}");
    let left = world.said(&["run", "server", "this-pc", "--wait", "1d", "-c", "echo la''ter"], "");
    assert!(left.status.success() && text(&left.stderr).contains("1 waiting, 1 done"), "{left:?}");
    let back = world.said(&["run", "server", "--wait", "2h", "-c", "echo never"], "");
    assert!(back.status.success() && text(&back.stderr).contains("server: Waits for the machine until"), "{back:?}");
    let refused = world.said(&["runs", "remove", "echo never", "--yes"], "");
    assert!(!refused.status.success() && text(&refused.stderr).contains("still waits"), "{refused:?}");
    let taken = world.said(&["runs", "stop", "echo never"], "");
    assert!(taken.status.success() && text(&taken.stderr).contains("server won't run it"), "{taken:?}");

    // The same in the window, where one is left for it and taken back.
    let mut person = Person::start(world.hawk(&[]));
    person.sees("history");
    person.types("/server\r");
    std::thread::sleep(Duration::from_millis(300));
    person.types("s");
    person.sees("within");
    person.types("echo window\r");
    person.sees("go back.");
    person.types(" ");
    person.sees("Network");
    std::thread::sleep(Duration::from_millis(300));
    person.types("\x1b");
    std::thread::sleep(Duration::from_millis(300));
    person.types("h");
    person.sees("Waiting");
    person.types("\r");
    person.sees("server:");
    person.types("d");
    person.sees("yes");
    person.types("y");
    person.sees("Taken");
    person.types("\x03");
    person.ends_with(0);
    let listed = prints(&world, &["runs"]);
    assert!(!listed.contains("echo window") && listed.contains("1 waiting, 1 done"), "{listed}");

    let agent = world.agent("server", &["run", "--as-self"]).spawn().unwrap();
    world.agents.push(agent);
    until(&world, &["runs", "show", "echo la''ter"], "== server, this-pc: Done\nlater\n");
    let removed = world.said(&["runs", "remove", "echo la''ter", "--yes"], "");
    assert!(removed.status.success() && !prints(&world, &["runs"]).contains("la''ter"), "{removed:?}");
}

/// To a machine's folder and back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn schedules_through_a_real_relay() {
    let mut world = World::signed_in().await;
    let prints = |world: &World, arguments: &[&str]| text(&world.said(arguments, "").stdout);
    let shown = |world: &World, name: &str| -> Value { serde_json::from_str(&prints(world, &["schedule", "show", name, "--json"])).unwrap() };
    assert!(text(&world.said(&["schedules"], "").stderr).contains("None of the machines"));

    // One that comes within a bit more than a minute.
    let soon = jiff::Zoned::now() + Duration::from_secs(75);
    let script = world.folder.join("backup.sh");
    // More than goes in one part.
    std::fs::write(&script, format!("echo backed''up\n# {}\n", "x".repeat(40_000))).unwrap();
    let script = script.to_str().unwrap().to_owned();
    let at = format!(":{:02}", soon.minute());
    let made = world.said(&["schedule", "new", "this-pc", "server", &script, "--every", "hour", "--at", &at, "--name", "Hourly"], "");
    assert!(made.status.success() && text(&made.stderr).contains("server: next "), "{made:?}");

    let wrong = world.said(&["schedule", "new", "this-pc", "-c", "true", "--every", "5h"], "");
    assert!(!wrong.status.success() && text(&wrong.stderr).contains("isn't how often"), "{wrong:?}");
    let made = world.said(&["schedule", "new", "this-pc", "-c", "echo weekly", "--every", "mon,thu", "--at", "07:30", "--skip-missed"], "");
    assert!(made.status.success(), "{made:?}");
    let listed = prints(&world, &["schedules"]);
    for expected in ["Hourly", "server, this-pc", "echo weekly", "Mon, Thu at 07:30"] {
        assert!(listed.contains(expected), "{expected:?} in {listed}");
    }

    // Changed: its time, its script and its machines, and nothing else.
    let weekly = shown(&world, "echo weekly");
    assert_eq!((&weekly["script"], &weekly["missedRuns"]), (&json!("echo weekly"), &json!(false)));
    assert!(!world.said(&["schedule", "change", "echo weekly"], "").status.success());
    let changes = ["schedule", "change", "echo weekly", "--every", "month", "--day", "31", "--script", "-", "--name", "Monthly", "--add", "server", "--drop", "this-pc"];
    let changed = world.said(&changes, "echo monthly\n");
    assert!(changed.status.success() && text(&changed.stderr).contains("this-pc: removed"), "{changed:?}");
    let monthly = shown(&world, "monthly");
    assert_eq!((&monthly["schedule"], &monthly["script"], &monthly["missedRuns"]), (&weekly["schedule"], &json!("echo monthly\n"), &json!(false)));
    assert_eq!((&monthly["when"]["day"], &monthly["when"]["hour"], &monthly["when"]["minute"]), (&json!(31), &json!(7), &json!(30)));
    assert_eq!(monthly["machines"].as_array().unwrap().iter().map(|one| &one["machine"]).collect::<Vec<_>>(), ["server"]);

    let paused = world.said(&["schedule", "pause", "Monthly"], "");
    assert!(paused.status.success() && text(&paused.stderr).contains("server: paused"), "{paused:?}");
    assert!(shown(&world, "Monthly")["machines"][0]["next"].is_null());
    let resumed = world.said(&["schedule", "resume", "Monthly"], "");
    assert!(resumed.status.success() && text(&resumed.stderr).contains("server: next "), "{resumed:?}");

    // In the window: another is made, paused and removed.
    let mut person = Person::start(world.hawk(&[]));
    let pause = || std::thread::sleep(Duration::from_millis(300));
    person.sees("server");
    person.types("h");
    person.sees("machines too");
    person.types("s");
    person.sees("Monthly");
    person.types("n");
    person.sees("choose");
    person.types("\r");
    person.sees("command");
    person.types("\r");
    person.sees(">");
    person.types("echo window\r");
    person.sees("leave");
    person.types("w");
    person.sees("Saved.");
    // By name, it's before the others.
    pause();
    person.types("\r");
    person.sees("remove");
    person.types("p");
    person.sees("resume");
    let window = shown(&world, "echo window");
    assert_eq!((&window["machines"][0]["paused"], &window["when"]["hour"]), (&json!(true), &json!(3)));
    person.types("d");
    person.sees("yes");
    person.types("y");
    person.sees("Removed.");
    person.types("\x03");
    person.ends_with(0);
    assert!(!prints(&world, &["schedules"]).contains("echo window"));

    // Its turn came on both, as one run.
    let end = Instant::now() + Duration::from_secs(90);
    let ran = |hourly: &Value| hourly["machines"].as_array().unwrap().iter().all(|one| one["latest"]["state"] == "done");
    let hourly = loop {
        let hourly = shown(&world, "Hourly");
        if ran(&hourly) {
            break hourly;
        }
        assert!(Instant::now() < end, "its turn never came: {hourly}");
        std::thread::sleep(Duration::from_millis(500));
    };
    let run = hourly["machines"][0]["latest"]["run"].as_str().unwrap();
    assert_eq!(hourly["machines"][1]["latest"]["run"], run);
    let printed = prints(&world, &["runs", "show", run, "--ask"]);
    assert_eq!(printed.trim_end(), "== server, this-pc: Done\nbackedup");

    // One that's off can't be given any, and isn't asked.
    let mut off = world.agents.pop().unwrap();
    off.kill().unwrap();
    off.wait().unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !text(&world.said(&["schedules"], "").stderr).contains("Off now, so what they have isn't here: server.") {
        assert!(Instant::now() < end, "it never went off");
        std::thread::sleep(Duration::from_millis(100));
    }
    let refused = world.said(&["schedule", "new", "server", "-c", "true", "--every", "day", "--language", "shell"], "");
    assert!(!refused.status.success() && text(&refused.stderr).contains("server: it's offline"), "{refused:?}");
    let removed = world.said(&["schedule", "remove", "Hourly", "--yes"], "");
    assert!(removed.status.success() && text(&removed.stderr).contains("this-pc: removed"), "{removed:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn files_through_a_real_relay() {
    let mut world = World::signed_in().await;
    let name = "this-pc";
    let here = world.folder.join("here");
    let there = world.folder.join(name).join("drop");
    std::fs::create_dir_all(here.join("photos/2026/empty")).unwrap();
    std::fs::write(here.join("photos/2026/one.jpg"), "a picture").unwrap();
    let data: Vec<u8> = (0..3_000_000_u32).map(|at| (at * 31 % 251) as u8).collect();
    std::fs::write(here.join("report.pdf"), &data).unwrap();
    let path = |name: &str| here.join(name).to_str().unwrap().to_owned();

    let sent = world.said(&["send", name, &path("report.pdf"), &path("photos")], "");
    assert!(sent.status.success() && text(&sent.stderr).contains("report.pdf: sent, 2.9 MB"), "{sent:?}");
    assert_eq!(std::fs::read(there.join("report.pdf")).unwrap(), data);
    assert_eq!(std::fs::read(there.join("photos/2026/one.jpg")).unwrap(), b"a picture");
    assert!(there.join("photos/2026/empty").is_dir());
    let again = world.said(&["send", name, &path("report.pdf")], "");
    assert!(text(&again.stderr).contains("report.pdf: sent as report (1).pdf"), "{again:?}");

    let list: Value = serde_json::from_slice(&world.said(&["files", name, "--json"], "").stdout).unwrap();
    let mut names: Vec<_> = list.as_array().unwrap().iter().map(|file| file["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["report (1).pdf", "report.pdf"]);
    assert!(text(&world.said(&["files", name], "").stdout).contains("2.9 MB  just now"));

    let get = |names: &[&str], more: &[&str]| world.said(&[&["get", name], names, &["--to", &path("")], more].concat(), "");
    let refused = get(&["report.pdf"], &[]);
    assert!(text(&refused.stderr).contains("is here already"), "{refused:?}");
    std::fs::write(here.join("report.pdf"), "something else").unwrap();
    let got = get(&["report.pdf", "report (1).pdf"], &["--force"]);
    assert!(got.status.success(), "{got:?}");
    for name in ["report.pdf", "report (1).pdf"] {
        assert_eq!(std::fs::read(here.join(name)).unwrap(), data);
    }
    // One that's there, and one that isn't: nothing is left of it here.
    std::fs::remove_file(here.join("report.pdf")).unwrap();
    let some = get(&["missing", "report.pdf"], &[]);
    assert!(!some.status.success() && here.join("report.pdf").exists(), "{some:?}");
    assert_eq!(std::fs::read_dir(&here).unwrap().count(), 3);
    let missing = world.said(&["send", name, &path("missing")], "");
    assert!(!missing.status.success() && text(&missing.stderr).contains("No such file"), "{missing:?}");

    // A large one each way, while the relay restarts.
    let large: Vec<u8> = (0..60_000_000_u32).map(|at| (at * 31 % 241) as u8).collect();
    std::fs::write(here.join("large"), &large).unwrap();
    let person = Person::start(world.hawk(&["send", name, &path("large")]));
    person.sees("% of 57.2 MB");
    world.restart_relay();
    person.sees("Waiting for this-pc to come back");
    person.sees("large: sent, 57.2 MB");
    person.ends_with(0);
    assert!(std::fs::read(there.join("large")).unwrap() == large);
    std::fs::remove_file(here.join("large")).unwrap();
    let person = Person::start(world.hawk(&["get", name, "large", "--to", &path("back")]));
    person.sees("% of 57.2 MB");
    world.restart_relay();
    person.sees("large: here, 57.2 MB");
    person.ends_with(0);
    assert!(std::fs::read(here.join("back")).unwrap() == large);
    // Ctrl+C leaves nothing of it here.
    let mut person = Person::start(world.hawk(&["get", name, "large", "--to", &path("left")]));
    person.sees("% of 57.2 MB");
    person.types("\x03");
    person.ends_with(130);
    assert_eq!(std::fs::read_dir(&here).unwrap().count(), 4);
    // And what was sent stays there, to go on with.
    let other: Vec<u8> = large.iter().map(|byte| byte ^ 1).collect();
    std::fs::write(here.join("other"), &other).unwrap();
    let mut person = Person::start(world.hawk(&["send", name, &path("other")]));
    person.sees("% of 57.2 MB");
    std::thread::sleep(Duration::from_millis(300));
    person.types("\x03");
    person.ends_with(130);
    let parts = std::fs::read_dir(&there).unwrap().map(Result::unwrap);
    let parts = parts.filter(|file| file.file_name().to_string_lossy().starts_with(".hawk-"));
    let had: u64 = parts.map(|file| file.metadata().unwrap().len()).sum();
    assert!((1..60_000_000).contains(&had), "{had}");
    let sent = world.said(&["send", name, &path("other")], "");
    assert!(sent.status.success() && std::fs::read(there.join("other")).unwrap() == other, "{sent:?}");
}

/// New machines: waited for, later, without their code, and not wanted.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn adding_through_a_real_relay() {
    let mut world = World::signed_in().await;
    let refused = world.said(&["add", "--into", "nowhere"], "");
    assert!(text(&refused.stderr).contains("no such fleet"), "{refused:?}");

    let mut hawk = world.hawk(&["add", "--into", EMAIL, "--for", "server", "--setup-file"]);
    hawk.current_dir(&world.folder);
    let person = Person::start(hawk);
    assert_eq!(person.reads("hawk-setup install agent --relay localhost:"), world.port.to_string());
    let code = person.reads("--code ");
    person.sees("--profile server");
    person.sees("Waiting for it");
    let file = std::fs::read_to_string(world.folder.join(format!("hawk-setup-localhost-{}.json", world.port))).unwrap();
    let file: Value = serde_json::from_str(&file).unwrap();
    assert_eq!((&file["code"], &file["settings"]["shell.enabled"]), (&json!(code), &json!("true")), "{file}");
    world.install("first", &code);
    person.sees("key matches the code");
    person.sees("is in the fleet");
    person.ends_with(0);
    assert_eq!(world.added(), [true; 3]);

    // Installed once nobody waits any more: it's added the next time.
    let mut person = Person::start(world.hawk(&["add"]));
    let code = person.reads("--code ");
    person.sees("Waiting for it");
    person.types("\x03");
    person.sees("run `hawk`");
    person.ends_with(0);
    world.install("second", &code);
    let mut person = Person::start(world.hawk(&[]));
    person.sees("used.");
    person.types("q");
    person.ends_with(0);
    assert_eq!(world.added(), [true; 4]);

    // With a code that isn't known here, and a fingerprint to compare.
    let api = Api::new(RelayAddress::parse(&world.address).unwrap(), None, None).unwrap();
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("it asks for a code") };
    let list = fleets::own(&api, &me.identity, EMAIL, now()).await.unwrap();
    for (name, key, says) in [("third", "a", "used."), ("fourth", "x", "removed")] {
        let code = Code::generate();
        let _: Value = fleets::register(&api, &list, &list.fleet.id, &code).await.unwrap();
        world.install(name, &code.to_string());
        let at = world.added().iter().position(|added| !added).unwrap();
        let mut person = Person::start(world.hawk(&[]));
        person.sees("added");
        person.types(&format!("g{}\r", "j".repeat(at)));
        person.sees("remove");
        person.types(key);
        if key == "a" {
            let print = text(&world.agent(name, &["fingerprint"]).output().unwrap().stdout);
            person.sees(print.split_whitespace().next().unwrap());
            person.sees(print.split_whitespace().last().unwrap());
        } else {
            person.sees("installed");
        }
        person.types("y");
        person.sees(says);
        person.types("\x03");
        person.ends_with(0);
        assert_eq!(world.added(), [true; 5]);
    }

    // And all of it from the full window.
    let mut person = Person::start(world.hawk(&[]));
    person.sees("online");
    person.types("a");
    person.sees("Recommended");
    person.types("j\r");
    let code = person.reads("--code ");
    person.sees("Waiting for it");
    world.install("fifth", &code);
    person.sees("is in the fleet");
    person.sees("Press a key to go back.");
    person.types("x");
    person.sees("Version");
    person.types("q");
    person.ends_with(0);
    assert_eq!(world.added(), [true; 6]);
}

/// A machine given to someone, who uses it, and taken back.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn sharing_through_a_real_relay() {
    let world = World::signed_in().await;
    world.signs_in_sam();
    let sams = |arguments: &[&str]| world.sams(arguments);
    let has = || text(&sams(&["machines"]).output().unwrap().stdout);
    assert!(!has().contains("this-pc"));

    // The command: everything that's wrong is said before anything is sent.
    for (arguments, why) in [
        (&["share", "this-pc", "nobody@example.com", "--may", "health"][..], "no account"),
        (&["share", "this-pc", EMAIL, "--may", "health"], "owner"),
        (&["share", "this-pc", SAM, "--may", "all"], "one of watch"),
        (&["share", "this-pc", SAM, "--may", "health", "--until", "soon"], "isn't a time"),
        (&["share", "this-pc", SAM, "--may", "watch"], "nothing of"),
        (&["unshare", "this-pc", SAM], "isn't shared"),
    ] {
        let refused = world.said(arguments, "");
        assert!(!refused.status.success() && text(&refused.stderr).contains(why), "{refused:?}");
    }
    let shared = world.said(&["share", "this-pc", SAM, "--may", "terminal.open@user,power.lock", "--for", "2h"], "");
    let said = text(&shared.stderr);
    assert!(said.contains("never seen here before") && said.contains("has access until"), "{said}");
    assert!(has().contains("this-pc"));
    let listed = text(&world.said(&["access", "this-pc"], "").stdout);
    assert!(listed.contains("me@example.com (owner)") && listed.contains("Terminal and scripts, Power"), "{listed}");
    // Theirs is to use, not to share.
    let refused = sams(&["share", "this-pc", "a@example.com", "--may", "health"]).output().unwrap();
    assert!(text(&refused.stderr).contains("may not see who has"), "{refused:?}");
    let taken = world.said(&["unshare", "this-pc", SAM], "");
    assert!(text(&taken.stderr).contains("taken back"), "{taken:?}");
    assert!(!has().contains("this-pc"));

    // The same from its page.
    let mut person = Person::start(world.hawk(&[]));
    person.sees("online");
    person.types("/this\r");
    person.sees("Busiest");
    person.types("\t\t\t\t\t\t");
    person.sees("someone…");
    person.types("\r");
    person.sees("account's");
    person.types(&format!("{SAM}\r"));
    person.sees("visit");
    person.types("\r");
    person.sees("Custom…");
    person.types("G\r");
    person.sees("[ ]");
    person.types("G\r");
    person.sees("CORP");
    person.types("web\r ");
    std::thread::sleep(Duration::from_millis(300));
    person.types("\x1b");
    std::thread::sleep(Duration::from_millis(300));
    person.types("G\r");
    person.sees("revoked.");
    assert!(has().contains("this-pc"));
    let listed = text(&world.said(&["access", "this-pc"], "").stdout);
    assert!(listed.contains("(as web)"), "{listed}");

    // Another key of theirs is refused until they confirm it.
    let db = rusqlite::Connection::open(world.folder.join("hawk.db")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let other = Identity::generate();
    assert_eq!(db.execute("UPDATE users SET public_key = ?1 WHERE email = ?2", (other.public_key(), SAM)).unwrap(), 1);
    person.types("g\r");
    person.sees("Change");
    person.types("\r");
    person.sees("visit");
    person.types("G\r");
    person.sees("confirm");
    person.sees("First");
    person.types("y");
    person.sees("revoked.");
    person.types("g\rG\r");
    person.sees("once");
    person.types("y");
    person.sees("taken");
    person.types("\x03");
    person.ends_with(0);
    assert!(!text(&world.said(&["access", "this-pc"], "").stdout).contains(SAM));
}

/// Groups and who's in them, and what takes a second person.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn groups_through_a_real_relay() {
    let world = World::signed_in().await;
    world.signs_in_sam();
    let sams = |arguments: &[&str]| world.sams(arguments);
    let has = || text(&sams(&["machines"]).output().unwrap().stdout);
    let does = |arguments: &[&str], says: &str| {
        let done = world.said(arguments, "");
        assert!(done.status.success() && text(&done.stderr).contains(says), "{done:?}");
    };
    for (arguments, why) in [
        (&["group", "new", "Night", "--covers", "Nowhere", "--may", "health"][..], "no fleet or machine"),
        (&["group", "new", "Night", "--covers", "this-pc", "--may", "all"], "one of watch"),
        (&["group", "show", "Night"], "no group called"),
        (&["agree", "7"], "no proposal 7"),
    ] {
        let refused = world.said(arguments, "");
        assert!(!refused.status.success() && text(&refused.stderr).contains(why), "{refused:?}");
    }
    does(&["group", "new", "Night", "--covers", "this-pc", "--may", "health"], "Night is made");
    let twice = world.said(&["group", "new", "night", "--covers", "server", "--may", "health"], "");
    assert!(text(&twice.stderr).contains("already"), "{twice:?}");
    does(&["group", "put", "Night", SAM, "--for", "2h"], "is in Night, until");
    assert!(has().contains("this-pc") && !has().contains("server"));
    does(&["group", "change", "night", "--name", "Nights", "--covers", "server"], "Nights is changed");
    assert!(!has().contains("this-pc") && has().contains("server"));
    let shown = text(&world.said(&["group", "show", "Nights"], "").stdout);
    assert!(shown.contains("server (1 machine)") && shown.contains(SAM), "{shown}");
    // Theirs is to use, and not to look at who else is in it.
    assert!(!text(&sams(&["groups"]).output().unwrap().stdout).contains("Nights"));
    does(&["group", "take", "Nights", SAM], "is out of Nights");
    assert!(!has().contains("server"));

    // The same on the screen.
    let mut person = Person::start(world.hawk(&[]));
    person.sees("online");
    person.types("f");
    person.sees("group…");
    person.types("G\r");
    person.sees("covers");
    person.types("\r");
    person.sees("Paris");
    person.types("Admins\r");
    person.types("\x1b[B\r");
    person.sees("[ ]");
    person.types(" ");
    person.sees("[x]");
    std::thread::sleep(Duration::from_millis(300));
    person.types("\x1b");
    std::thread::sleep(Duration::from_millis(300));
    person.types("\x1b[B\r");
    person.sees("Custom…");
    person.types("G\x1b[A\r");
    person.sees("Everything");
    person.types("G\r");
    person.sees("made.");
    person.types("g\x1b[B\r");
    person.sees("yet.");
    person.types("\r");
    person.sees("account's");
    person.types(&format!("{SAM}\r"));
    person.sees("lets");
    person.types("G\r");
    person.sees("revoked.");
    assert!(has().contains("this-pc") && has().contains("server"));
    let listed = text(&world.said(&["groups"], "").stdout);
    assert!(listed.contains("Admins") && listed.contains("Everything"), "{listed}");

    // From now on, letting anybody in takes two.
    let api = Api::new(RelayAddress::parse(&world.address).unwrap(), None, None).unwrap();
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("it asks for a code") };
    let entry = fleets::all(&api).await.unwrap().remove(0);
    let mut list = fleets::read(&api, &entry.id, None, 0).await.unwrap();
    let rule = [("machines", "1"), ("hours", "24")];
    fleets::change(&api, &me.identity, &mut list, now(), "second-person", &rule).await.unwrap();
    let number = |line: &str| line.split_whitespace().next().unwrap().to_owned();
    does(&["group", "put", "Nights", SAM], "Proposed");
    let mine = text(&world.said(&["proposals"], "").stdout);
    assert!(mine.contains("Put sam@example.com in Nights.") && mine.contains("It's yours"), "{mine}");
    let alone = world.said(&["agree", &number(&mine), "--yes"], "");
    assert!(!alone.status.success() && text(&alone.stderr).contains("It's yours"), "{alone:?}");
    does(&["refuse", &number(&mine), "--yes"], "won't be done");
    assert!(!text(&world.said(&["group", "show", "Nights"], "").stdout).contains(SAM));
    does(&["group", "put", "Nights", SAM], "Proposed");
    let theirs = text(&sams(&["proposals"]).output().unwrap().stdout);
    assert!(theirs.contains("From me@example.com"), "{theirs}");
    let agreed = sams(&["agree", &number(&theirs), "--yes"]).output().unwrap();
    assert!(agreed.status.success() && text(&agreed.stderr).contains("counts now"), "{agreed:?}");
    assert!(text(&world.said(&["group", "show", "Nights"], "").stdout).contains(SAM));

    // And on the screen, where the other one turns it down.
    let proposed = world.said(&["group", "change", "Nights", "--covers", "this-pc", "--covers", "server"], "");
    assert!(text(&proposed.stderr).contains("Proposed"), "{proposed:?}");
    let mut other = Person::start(sams(&[]));
    other.sees("online");
    other.types("f");
    other.sees("proposed");
    other.types("g\r");
    other.sees("agree");
    other.types("d");
    other.sees("done.");
    assert!(text(&world.said(&["proposals"], "").stdout).is_empty());
    other.types("\x03");
    other.ends_with(0);
    person.types("\x03");
    person.ends_with(0);
    does(&["group", "remove", "Admins", "--yes"], "is removed");
    assert!(!has().contains("this-pc"));
}

/// Fleets, the machines in them, and what they say of their settings.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn fleets_through_a_real_relay() {
    let world = World::signed_in().await;
    let does = |arguments: &[&str], says: &str| {
        let done = world.said(arguments, "");
        assert!(done.status.success() && text(&done.stderr).contains(says), "{done:?}");
    };
    let refuses = |arguments: &[&str], why: &str| {
        let refused = world.said(arguments, "");
        assert!(!refused.status.success() && text(&refused.stderr).contains(why), "{refused:?}");
    };
    let prints = |arguments: &[&str]| text(&world.said(arguments, "").stdout);
    refuses(&["fleet", "new", "Paris", "--in", "Nowhere"], "no fleet called");
    refuses(&["move", "this-pc", "Nowhere"], "no fleet called");
    does(&["fleet", "new", "Pariss"], "Pariss is made");
    does(&["fleet", "rename", "pariss", "Paris"], "is called Paris now");
    does(&["move", "this-pc", "Paris"], "this-pc is in Paris now");
    refuses(&["move", "this-pc", "Paris"], "already");
    refuses(&["fleet", "remove", "Paris", "--yes"], "isn't empty");
    let shown = prints(&["fleet", "show", "Paris"]);
    assert!(shown.contains("me@example.com / Paris: 1 machine") && shown.contains("this-pc") && shown.contains("None"), "{shown}");
    assert!(prints(&["fleets"]).contains("  Paris"));
    // What opens something isn't done without a yes.
    refuses(&["fleet", "set", "Paris", "terminals=perhaps"], "on, off");
    refuses(&["fleet", "set", "Paris", "--for", "personal"], "--yes");
    does(&["fleet", "set", "Paris", "--for", "personal", "files=off", "--yes"], "Terminals on, for 1 machine.");
    let shown = prints(&["fleet", "show", "Paris"]);
    assert!(shown.contains("Terminals on") && shown.contains("Files off"), "{shown}");
    does(&["fleet", "set", "Paris", "terminals=", "--yes"], "each machine's own");
    assert!(!prints(&["fleet", "show", "Paris"]).contains("Terminals on"));
    does(&["rename", "server", "web"], "called web now");
    assert!(prints(&["machines"]).contains("web"));

    // A machine from its page, back to the top one.
    let mut person = Person::start(world.hawk(&[]));
    person.sees("online");
    person.types("/this\r");
    person.sees("Busiest");
    person.types("f");
    person.sees("another");
    person.types("\r");
    person.sees("same");
    person.types("\r");
    person.sees("now.");
    assert!(!prints(&["fleet", "show", "Paris"]).contains("this-pc"));
    std::thread::sleep(Duration::from_millis(300));
    person.types("\x1b");
    person.sees("Busiest");
    std::thread::sleep(Duration::from_millis(300));
    person.types("\x1b");
    std::thread::sleep(Duration::from_millis(300));
    // Then Paris: what its machines do with something new, and its end.
    person.types("f");
    person.sees("group…");
    person.types("g\x1b[B\r");
    person.sees("Settings…");
    person.types("g\r");
    person.sees("largest");
    person.types("G\r");
    person.sees("days");
    person.types("G\r");
    person.sees("changed");
    person.types("w");
    person.sees("decides");
    person.types("y");
    person.sees("saved.");
    assert!(prints(&["fleet", "show", "Paris"]).contains("The wait “A week”"));
    person.types("g\x1b[B\x1b[B\x1b[B\x1b[B\r");
    person.sees("empty:");
    person.types("y");
    person.sees("removed.");
    assert!(!prints(&["fleets"]).contains("Paris"));
    // The rule for large changes, which then holds for itself.
    does(&["fleet", "second-person", EMAIL, "--from", "10", "--alone-after", "3d"], "rule for large changes is saved");
    does(&["fleet", "second-person", EMAIL, "--off"], "Proposed");
    assert!(prints(&["proposals"]).contains("One person is enough"));
    person.types("\x03");
    person.ends_with(0);
    refuses(&["remove", "web"], "--yes");
    does(&["remove", "web", "--yes"], "web is removed");
    assert!(!prints(&["machines"]).contains("web"));
}

/// Each machine's page, and a script on those that are ticked.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn pages_through_a_real_relay() {
    let mut world = World::signed_in().await;
    let mut person = Person::start(world.hawk(&[]));
    person.sees("online");
    // Words come one by one: a space is only skipped over.
    person.types("/this\r");
    person.sees("Overview");
    person.sees("Processor");
    person.sees("cores,");
    person.sees("Busiest");
    let victim = world.folder.join("hawk-victim");
    std::fs::copy("/usr/bin/sleep", &victim).unwrap();
    let mut victim = Command::new(victim).arg("600").spawn().unwrap();
    person.types("\t/hawk-victim\r");
    person.sees("PID");
    person.sees("search");
    // Once it's in the list, and not only in what was typed.
    person.sees(&victim.id().to_string());
    person.types("x");
    person.sees("anything");
    assert!(victim.try_wait().unwrap().is_none());
    person.types("y");
    person.sees("ended.");
    assert!(!victim.wait().unwrap().success());
    person.types("\x1b");
    person.sees("back");
    person.types("\t");
    person.sees("Firmware");
    person.types("\t");
    person.sees("programs");
    person.types("\t");
    person.sees("Terminals");

    // What it tells: memory is always over 1%. It's only written down, so
    // that nothing is called from here.
    person.types("\t");
    person.sees("Temperature");
    person.sees("way…");
    person.types("jjjjjj\r\r");
    person.sees("address");
    person.types("https://ntfy.example.com/mine\r");
    person.sees("name");
    person.types("\r");
    person.sees("test,");
    person.types("g\r\rjjj\r");
    person.sees("Yes");
    person.types("\x1b");
    // By itself, or it's the start of another key.
    person.sees("drop");
    person.types("jj\r\rj\r\x7f\x7f1\rj\r\x7f\x7f1\r");
    person.sees("For");
    std::thread::sleep(Duration::from_millis(300));
    person.types("\x1b");
    person.sees("drop");
    person.types("w");
    person.sees("Saved.");
    let rules = std::fs::read_to_string(world.folder.join("this-pc").join("alerts.json")).unwrap();
    let memory = &serde_json::from_str::<Value>(&rules).unwrap()["rules"]["memory"];
    assert_eq!(memory, &json!({ "enabled": true, "limit": 1.0, "seconds": 1, "tell": [] }));
    let offline: String = rusqlite::Connection::open(world.folder.join("hawk.db"))
        .and_then(|db| db.query_row("SELECT offline_rule FROM machines WHERE offline_rule IS NOT NULL", [], |row| row.get(0)))
        .unwrap();
    let offline: Value = serde_json::from_str(&offline).unwrap();
    assert!(offline["enabled"] == true && offline["tell"].as_array().unwrap().len() == 1, "{offline}");
    person.sees("(now");
    person.types("\t");
    person.sees("someone…");
    person.types("\t");
    person.sees("enrolled");

    // A terminal takes the window, and the page is back after it.
    person.types("t");
    person.sees("F12 leaves it running");
    person.types("exit\r");
    person.sees("Activity");
    person.types(&"\x1b[D".repeat(7));
    person.sees("Busiest");
    world.restart_relay();
    person.sees("Trying");
    person.sees("cores,");

    // On both at once, and back again.
    std::thread::sleep(Duration::from_millis(100));
    person.types("\x1b");
    person.sees("Version");
    person.types("\x1b");
    person.sees("server");
    person.types("g ");
    person.sees("untick");
    person.types(" s");
    person.sees("machines:");
    person.types("echo to''gether\r");
    person.sees("server, this-pc");
    person.sees("together");
    person.sees("Press a key to go back.");
    person.types("x");
    person.sees("Version");
    // What's ticked is forgotten, and Ctrl+C ends it wherever it is.
    person.types("s");
    person.sees("saved");
    person.types("\x03");
    person.ends_with(0);
}

/// A setup file for many machines, permissions of its own only, and a new owner.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn a_fleet_for_many_through_a_real_relay() {
    let mut world = World::signed_in().await;
    world.signs_in_sam();
    let sams = |world: &World, arguments: &[&str]| world.sams(arguments).output().unwrap();
    let does = |world: &World, arguments: &[&str], says: &str| {
        let done = world.said(arguments, "");
        assert!(done.status.success() && text(&done.stderr).contains(says), "{done:?}");
    };
    let refuses = |world: &World, arguments: &[&str], why: &str| {
        let refused = world.said(arguments, "");
        assert!(!refused.status.success() && text(&refused.stderr).contains(why), "{refused:?}");
    };

    // One file, and a machine that joins with it by itself.
    does(&world, &["fleet", "new", "Paris"], "Paris is made");
    refuses(&world, &["setup-file", "new", "Paris", "--machines", "2"], "--later");
    refuses(&world, &["setup-file", "new", "Paris", "--machines", "0", "--later", "never"], "0");
    let new = ["setup-file", "new", "Paris", "--machines", "2", "--later", "never", "--name", "Laptops", "--for", "server"];
    let made = world.hawk(&new).current_dir(&world.folder).output().unwrap();
    assert!(made.status.success() && text(&made.stderr).contains("Laptops is ready"), "{made:?}");
    let file = world.folder.join(format!("hawk-setup-localhost-{}.json", world.port));
    let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);
    // It can't be made again, so it isn't written over, nor is another signed.
    let again = world.hawk(&new).current_dir(&world.folder).output().unwrap();
    assert!(!again.status.success() && text(&again.stderr).contains("already"), "{again:?}");
    assert_eq!(text(&world.said(&["setup-files"], "").stdout).matches("Laptops").count(), 1);
    // Without TLS, which a file never says: only a test has such a relay.
    let plain = std::fs::read_to_string(&file).unwrap().replace("\"localhost:", "\"http://localhost:");
    std::fs::write(&file, plain).unwrap();
    let enrolled = world.agent("third", &["enroll", "--setup-file", file.to_str().unwrap()]).output().unwrap();
    assert!(enrolled.status.success(), "{enrolled:?}");
    world.agents.push(world.agent("third", &["run", "--as-self"]).spawn().unwrap());
    let joined = || text(&world.said(&["setup-files"], "").stdout);
    for left in (0..100).rev() {
        if joined().contains("1 of 2 machines") {
            break;
        }
        assert!(left > 0, "it never joined: {}", joined());
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(text(&world.said(&["fleet", "show", "Paris"], "").stdout).contains("Paris: 1 machine"));
    does(&world, &["setup-file", "stop", "laptops", "--yes"], "is stopped");
    assert!(joined().is_empty());

    // Whoever reaches Paris from above, until it has only its own.
    let has = |world: &World| text(&sams(world, &["machines"]).stdout).lines().count().saturating_sub(1);
    does(&world, &["group", "new", "Night", "--covers", EMAIL, "--may", "health"], "Night is made");
    does(&world, &["group", "put", "Night", SAM], "is in Night");
    assert_eq!(has(&world), 3);
    refuses(&world, &["fleet", "own-only", "Paris"], "--yes");
    does(&world, &["fleet", "own-only", "Paris", "--yes"], "Night won't reach Paris any more");
    assert_eq!(has(&world), 2);
    assert!(text(&world.said(&["fleet", "show", "Paris"], "").stdout).contains("only its own"));
    does(&world, &["fleet", "own-only", "Paris", "--keep", "night", "--yes"], "Night will reach Paris");
    assert_eq!(has(&world), 3);
    does(&world, &["fleet", "own-only", "Paris", "--yes"], "any more");
    does(&world, &["fleet", "own-only", "Paris", "--off", "--yes"], "reached from above again");
    assert_eq!(has(&world), 3);

    // To Sam, who turns it down at first, then takes it.
    refuses(&world, &["fleet", "hand-over", "Paris", SAM, "--yes"], "goes with the whole");
    refuses(&world, &["fleet", "hand-over", EMAIL, EMAIL, "--yes"], "yours already");
    does(&world, &["fleet", "hand-over", EMAIL, SAM, "--yes"], "can take it over for 30 days");
    assert!(text(&sams(&world, &["fleets"]).stderr).contains("offers you the fleet"));
    let declined = sams(&world, &["fleet", "decline", EMAIL]);
    assert!(text(&declined.stderr).contains("The offer is over"), "{declined:?}");
    let refused = sams(&world, &["fleet", "take-over", EMAIL, "--yes"]);
    assert!(text(&refused.stderr).contains("isn't offered to you"), "{refused:?}");
    does(&world, &["fleet", "hand-over", EMAIL, SAM, "--yes"], "can take it over");
    does(&world, &["fleet", "hand-over", EMAIL, "--stop"], "The offer is over");
    does(&world, &["fleet", "hand-over", EMAIL, SAM, "--stay", "--yes"], "you stay as an administrator");
    let mut person = Person::start(world.sams(&[]));
    person.sees("server");
    person.types("f");
    person.sees("Offered");
    person.types("g\r");
    person.sees("thanks");
    person.types("t");
    person.sees("only");
    person.types("y");
    person.sees("yours");
    person.types("\x03");
    person.ends_with(0);
    assert!(text(&sams(&world, &["fleet", "show", EMAIL]).stdout).contains("Owner\n  you\n"));
    assert!(text(&world.said(&["fleet", "show", EMAIL], "").stdout).contains("Owner\n  sam@example.com\n"));
    // Still there for who had it, who can't take it back.
    assert_eq!(text(&world.said(&["machines"], "").stdout).lines().count(), 4);
    refuses(&world, &["fleet", "hand-over", EMAIL, SAM, "--yes"], "only its owner can");
}

/// Running the relay from afar: its commands and pages, for what each may.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn running_the_relay_from_afar() {
    let world = World::signed_in().await;
    world.signs_in_sam();
    let relay = |arguments: &[&str]| world.said(&[&["relay"], arguments].concat(), "");
    let prints = |arguments: &[&str]| {
        let done = relay(arguments);
        assert!(done.status.success(), "{done:?}");
        text(&done.stdout)
    };
    let refuses = |arguments: &[&str], why: &str| {
        let refused = relay(arguments);
        assert!(!refused.status.success() && text(&refused.stderr).contains(why), "{refused:?}");
    };
    assert!(prints(&["status"]).contains("2 online of 2"));
    let users = prints(&["users"]);
    assert!(users.contains(EMAIL) && users.contains(SAM) && users.contains("Administrators"), "{users}");
    let invite = prints(&["invite"]);
    assert!(invite.contains(&format!("{}/invite/", world.address)), "{invite}");
    let open: Value = serde_json::from_str(&prints(&["invites", "--json"])).unwrap();
    let id = open[0]["id"].to_string();
    assert!(prints(&["revoke", &id]).contains("doesn't work any more"));
    assert!(prints(&["invites"]).contains("No open invites"));
    assert!(prints(&["disable", SAM]).contains("can't sign in"));
    assert!(prints(&["users"]).contains("disabled"));
    assert!(prints(&["enable", SAM]).contains("can sign in again"));
    refuses(&["disable", "nobody@example.com"], "no account");
    refuses(&["disable", EMAIL], "your own account");
    refuses(&["approve", SAM], "isn't waiting");
    refuses(&["backup"], "backups are off");
    assert!(prints(&["limit", SAM, "limits.views", "5"]).contains("5 machines"));
    assert!(prints(&["limits", SAM]).contains("everyone's is"));
    assert!(prints(&["limit", SAM, "limits.views", "relay"]).contains("as everyone's"));
    assert!(prints(&["set", "keeping.activity", "365"]).contains("365 days"));
    assert!(prints(&["settings"]).contains("365 days"));
    prints(&["unset", "keeping.activity"]);
    refuses(&["set", "keeping.activity", "soon"], "isn't a number");
    assert!(prints(&["machines"]).contains("hawk relay set operators.machines on"));
    prints(&["set", "operators.machines", "on"]);
    assert!(prints(&["machines"]).contains("this-pc"));
    let happened = prints(&["activity"]);
    assert!(happened.contains("user disabled") && happened.contains(SAM), "{happened}");

    // Somebody with no part in it, who then gets one. Disabling signed them out.
    world.signs_in_sam();
    let refused = world.sams(&["relay", "users"]).output().unwrap();
    assert!(!refused.status.success() && text(&refused.stderr).contains("may not do that"), "{refused:?}");
    let mut person = Person::start(world.sams(&[]));
    person.sees("yet");
    person.types("m");
    person.sees("running");
    person.types("\x03");
    person.ends_with(0);
    refuses(&["add-to-group", SAM, "Nobody"], "no group");
    assert!(prints(&["add-to-group", SAM, "administrators"]).contains("is in administrators"));
    assert!(text(&world.sams(&["relay", "groups"]).output().unwrap().stdout).contains(SAM));
    assert!(prints(&["take-out", SAM, "Administrators"]).contains("no longer"));
    refuses(&["take-out", SAM, "Administrators"], "isn't in");

    // The pages, and back to the machines.
    let mut person = Person::start(world.hawk(&[]));
    person.sees("server");
    person.types("m");
    person.sees("Certificate");
    person.types("7");
    person.sees("open");
    person.types("i");
    person.sees("Sure?");
    person.types("y");
    person.sees("/invite/");
    person.types("\r");
    person.sees("revoke");
    person.types("x");
    person.sees("working.");
    person.types("y");
    person.sees("Done");
    person.types("\rq");
    person.sees("script");
    person.types("\x03");
    person.ends_with(0);
    assert!(prints(&["invites"]).contains("No open invites"));
}

/// What's on a machine's page, and every list, as plain commands for scripts.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HAWK_RELAY_BIN and HAWK_AGENT_BIN"]
async fn plain_commands_through_a_real_relay() {
    let world = World::signed_in().await;
    let prints = |arguments: &[&str]| {
        let done = world.said(arguments, "");
        assert!(done.status.success(), "{arguments:?}: {done:?}");
        text(&done.stdout)
    };
    let reads = |arguments: &[&str]| -> Value {
        let printed = prints(&[arguments, &["--json"]].concat());
        serde_json::from_str(&printed).unwrap_or_else(|why| panic!("{arguments:?}: {why} in {printed}"))
    };
    let refuses = |arguments: &[&str], why: &str| {
        let refused = world.said(arguments, "");
        assert!(!refused.status.success() && text(&refused.stderr).contains(why), "{arguments:?}: {refused:?}");
    };
    let pc = reads(&["show", "this-pc"]);
    assert!(pc["numbers"]["memoryTotal"].as_u64() > Some(0) && pc["hardware"]["processor"].is_array(), "{pc}");
    assert!(prints(&["show", "this-pc"]).contains("Memory"));
    refuses(&["show", "nowhere"], "no machine called");

    // One that's ours to end.
    let mut ours = Command::new("sleep").arg("600").spawn().unwrap();
    let all = reads(&["processes", "this-pc"]);
    let pid = ours.id().to_string();
    let found = all.as_array().unwrap().iter().find(|one| one["pid"] == ours.id()).unwrap_or_else(|| panic!("no {pid} in {all}"));
    assert!(found["name"] == "sleep" && found["startedAt"].as_i64().unwrap() > now() - 300, "{found}");
    assert!(prints(&["processes", "this-pc", "--by", "name"]).starts_with("PID"));
    refuses(&["end", "this-pc", &pid], "--yes");
    refuses(&["end", "this-pc", "4294967", "--yes"], "no process");
    let ended = world.said(&["end", "this-pc", &pid, "--yes"], "");
    assert!(ended.status.success() && text(&ended.stderr).contains("sleep was ended"), "{ended:?}");
    assert!(!ours.wait().unwrap().success());
    assert!(reads(&["programs", "this-pc"]).is_array());

    let setting = |all: Value, key: &str| all.as_array().unwrap().iter().find(|one| one["key"] == key).unwrap()["value"].clone();
    assert_eq!(setting(reads(&["settings", "this-pc"]), "files.enabled"), true);
    assert!(prints(&["settings", "this-pc"]).contains("files.enabled"));
    refuses(&["set", "this-pc", "files.enabled=off"], "--yes");
    refuses(&["set", "this-pc", "files.enabled=perhaps", "--yes"], "one of");
    let saved = world.said(&["set", "this-pc", "files.enabled=off", "--yes"], "");
    assert!(saved.status.success() && text(&saved.stderr).contains("Saved."), "{saved:?}");
    assert_eq!(setting(reads(&["settings", "this-pc"]), "files.enabled"), false);
    assert!(text(&world.said(&["set", "this-pc", "files.enabled=off", "--yes"], "").stderr).contains("already"));
    let happened = reads(&["activity", "this-pc", "--last", "2"]);
    assert!(happened.as_array().unwrap().len() == 2 && happened.to_string().contains("end_process"), "{happened}");
    assert!(prints(&["activity", "this-pc"]).contains("Changed the config"));
    // This computer has none of it to do from afar.
    refuses(&["power", "this-pc", "restart", "--yes"], "can't do that");
    assert!(text(&world.said(&["update", "this-pc"], "").stderr).contains("nothing newer"));

    // What it tells its owner. It's only written down, so that nothing is called from here.
    let does = |arguments: &[&str], input: &str, said: &str| {
        let done = world.said(arguments, input);
        assert!(done.status.success() && text(&done.stderr).contains(said), "{arguments:?}: {done:?}");
    };
    let alerts = reads(&["alerts", "this-pc"]);
    assert!(alerts["offline"]["on"] == false && alerts["cpu"]["on"] == false && alerts["happened"].is_array(), "{alerts}");
    does(&["ways"], "", "No ways to tell you yet");
    refuses(&["way", "add", "email"], "doesn't send any email");
    // Its address isn't for everyone to see, so it can come from elsewhere.
    does(&["way", "add", "ntfy", "--name", "Phone"], "https://ntfy.example.com/mine\n", "Added.");
    refuses(&["way", "add", "webhook", "http://192.168.1.2/"], "https://");
    let ways = reads(&["ways"]);
    assert!(ways[0]["name"] == "Phone" && ways[0]["to"] == "ntfy.example.com" && ways[0]["confirmed"] == true, "{ways}");
    assert!(!ways.to_string().contains("mine"), "{ways}");
    does(&["alert", "this-pc", "memory", "--over", "1", "--for", "1s"], "", "Nobody is told of it yet");
    does(&["alert", "this-pc", "disk", "--under", "1%", "--tell", "phone"], "", "Saved.");
    does(&["alert", "this-pc", "disk", "--under", "1%", "--tell", "phone"], "", "already");
    does(&["alert", "this-pc", "offline", "--for", "10m", "--tell", "phone", "--back", "off"], "", "Saved.");
    refuses(&["alert", "this-pc", "cpu", "--over", "500"], "from 1 to 100");
    let alerts = reads(&["alerts", "this-pc"]);
    assert_eq!(alerts["offline"], serde_json::json!({ "on": true, "seconds": 600, "tells": ["Phone"], "back": false }));
    assert_eq!(alerts["memory"], serde_json::json!({ "on": true, "limit": 1.0, "seconds": 1, "tells": [] }));
    assert_eq!(alerts["disk"]["tells"][0], "Phone");
    assert!(prints(&["alerts", "this-pc"]).contains("under 1%"));
    // Memory is always over 1%.
    let end = Instant::now() + Duration::from_secs(20);
    while !reads(&["alerts", "this-pc"])["happened"].to_string().contains("(now") {
        assert!(Instant::now() < end, "nothing happened");
        std::thread::sleep(Duration::from_millis(500));
    }
    refuses(&["way", "remove", "phone"], "nothing was changed");
    does(&["way", "remove", "phone", "--yes"], "", "Removed.");
    assert_eq!(reads(&["alerts", "this-pc"])["disk"]["tells"], serde_json::json!([]));

    // And those of fleets.
    let fleets = reads(&["fleets"]);
    let (name, count) = (fleets[0]["name"].as_str().unwrap(), fleets[0]["machines"].as_u64().unwrap());
    assert!(fleets[0]["mine"] == true && count == 2, "{fleets}");
    let fleet = reads(&["fleet", "show", name]);
    assert_eq!(fleet["machinesHere"].as_array().unwrap().len(), 2, "{fleet}");
    assert!(world.said(&["group", "new", "Help desk", "--covers", "this-pc", "--may", "watch"], "").status.success());
    let groups = reads(&["groups"]);
    assert!(groups[0]["name"] == "Help desk" && groups[0]["covers"][0]["name"] == "this-pc", "{groups}");
    assert_eq!(reads(&["group", "show", "Help desk"]), groups[0]);
    let access = reads(&["access", "this-pc"]);
    assert!(access["owner"] == EMAIL && access["shares"] == serde_json::json!([]), "{access}");
    assert_eq!((reads(&["proposals"]), reads(&["setup-files"])), (serde_json::json!([]), serde_json::json!([])));
}
