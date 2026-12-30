//! The permissions there are on a machine, by name, and the ready-made sets
//! of them. What each allows is in docs/roadmap/024-fleets-and-permissions.md.
//!
//! Those done as one of the computer's accounts end with it when they're
//! given ([`crate::fleet::Permissions`]); here is only what comes before.

use crate::fleet::Permissions;

pub const WATCH: &str = "screen.watch";
pub const SOUND: &str = "screen.sound";
pub const CONTROL: &str = "screen.control";
/// Ctrl+Alt+Del.
pub const SAS: &str = "screen.sas";
pub const CLIPBOARD_READ: &str = "clipboard.read";
pub const CLIPBOARD_PASTE: &str = "clipboard.paste";

/// As an account, as are the next two: in its drop folder.
pub const FILES_SEE: &str = "files.see";
pub const FILES_GET: &str = "files.get";
pub const FILES_SEND: &str = "files.send";
/// On the screen, where the pointer is.
pub const FILES_DROP: &str = "files.drop";

/// As an account.
pub const TERMINAL: &str = "terminal.open";
pub const TERMINAL_KEEP: &str = "terminal.keep";
/// As an account.
pub const SCRIPTS: &str = "scripts.run";
pub const SCRIPTS_WAIT: &str = "scripts.wait";
pub const SCRIPTS_SCHEDULE: &str = "scripts.schedule";

pub const NUMBERS: &str = "health.numbers";
pub const HISTORY: &str = "health.history";
pub const PROCESSES: &str = "health.processes";
/// As an account: those of it.
pub const END_PROCESSES: &str = "health.end";
pub const HARDWARE: &str = "health.hardware";
pub const PROGRAMS: &str = "health.programs";
pub const ALERTS_SEE: &str = "alerts.see";

pub const LOCK: &str = "power.lock";
pub const SIGN_OUT: &str = "power.sign-out";
pub const RESTART: &str = "power.restart";
pub const SLEEP: &str = "power.sleep";
pub const SHUT_DOWN: &str = "power.shut-down";

pub const CONFIG_SEE: &str = "config.see";
pub const CONFIG_CHANGE: &str = "config.change";
/// To let people do more: turn terminals on, or files.
pub const CONFIG_LOOSEN: &str = "config.loosen";
pub const ALERTS_CHANGE: &str = "alerts.change";
pub const UPDATE: &str = "machine.update";
pub const RENAME: &str = "machine.rename";

/// Of a fleet, for what's in it: who is connected, and to what.
pub const VIEWERS_SEE: &str = "viewers.see";
pub const ACTIVITY_SEE: &str = "activity.see";
/// The list of changes goes to everyone it's about, who need it to check it:
/// this is only whether the pages show it.
pub const ACCESS_SEE: &str = "access.see";
pub const SHARE: &str = "access.share";
/// Put people in groups, and take them out.
pub const PEOPLE: &str = "access.people";
pub const GROUPS: &str = "access.groups";
/// For what's inside: whether groups from above reach it.
pub const OWN: &str = "access.own";
pub const MACHINES_ADD: &str = "machines.add";
/// On both sides.
pub const MACHINES_MOVE: &str = "machines.move";
pub const MACHINES_REMOVE: &str = "machines.remove";
/// Inside, and rename them.
pub const FLEETS_CREATE: &str = "fleets.create";
pub const FLEETS_REMOVE: &str = "fleets.remove";

/// Each with whether it's as an account.
pub const ALL: [(&str, bool); 45] = [
    (WATCH, false),
    (SOUND, false),
    (CONTROL, false),
    (SAS, false),
    (CLIPBOARD_READ, false),
    (CLIPBOARD_PASTE, false),
    (FILES_SEE, true),
    (FILES_GET, true),
    (FILES_SEND, true),
    (FILES_DROP, false),
    (TERMINAL, true),
    (TERMINAL_KEEP, false),
    (SCRIPTS, true),
    (SCRIPTS_WAIT, false),
    (SCRIPTS_SCHEDULE, false),
    (NUMBERS, false),
    (HISTORY, false),
    (PROCESSES, false),
    (END_PROCESSES, true),
    (HARDWARE, false),
    (PROGRAMS, false),
    (ALERTS_SEE, false),
    (LOCK, false),
    (SIGN_OUT, false),
    (RESTART, false),
    (SLEEP, false),
    (SHUT_DOWN, false),
    (CONFIG_SEE, false),
    (CONFIG_CHANGE, false),
    (CONFIG_LOOSEN, false),
    (ALERTS_CHANGE, false),
    (UPDATE, false),
    (RENAME, false),
    (VIEWERS_SEE, false),
    (ACTIVITY_SEE, false),
    (ACCESS_SEE, false),
    (SHARE, false),
    (PEOPLE, false),
    (GROUPS, false),
    (OWN, false),
    (MACHINES_ADD, false),
    (MACHINES_MOVE, false),
    (MACHINES_REMOVE, false),
    (FLEETS_CREATE, false),
    (FLEETS_REMOVE, false),
];

impl Permissions {
    /// Whether they may as some account or other: which, the machine checks
    /// once it's asked.
    pub fn has_as_any(&self, name: &str) -> bool {
        self.iter().any(|permission| {
            permission.split_once('@').is_some_and(|(has, _)| has == name || has == "*")
        })
    }

    /// Whether there's anything on the channel of terminals and scripts for
    /// them.
    pub fn has_shells(&self) -> bool {
        self.has_as_any(TERMINAL) || self.has_as_any(SCRIPTS)
    }

    pub fn has_files(&self) -> bool {
        [FILES_SEE, FILES_GET, FILES_SEND].iter().any(|name| self.has_as_any(name)) || self.has(FILES_DROP)
    }

    /// Whose files are shown first: the signed-in user's, if they may do
    /// anything with those, or else one that was named.
    pub fn files_account(&self) -> &str {
        let theirs = |account: &str| [FILES_SEE, FILES_GET, FILES_SEND].iter().any(|name| self.has(&format!("{name}@{account}")));
        let mut named = self.iter().filter_map(|permission| permission.split_once('@')).map(|(_, account)| account);
        let named = named.find(|account| account.starts_with("account:") && theirs(account));
        if theirs("user") { "user" } else { named.unwrap_or("user") }
    }

    pub fn has_health(&self) -> bool {
        [NUMBERS, HISTORY, PROCESSES, HARDWARE, PROGRAMS, ALERTS_SEE].iter().any(|name| self.has(name))
    }

    pub fn has_power(&self) -> bool {
        [LOCK, SIGN_OUT, RESTART, SLEEP, SHUT_DOWN].iter().any(|name| self.has(name))
    }

    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_there_once_and_can_be_given() {
        let names: std::collections::BTreeSet<_> = ALL.iter().map(|(name, _)| name).collect();
        assert_eq!(names.len(), ALL.len());
        let given = |(name, account): &(&str, bool)| if *account { format!("{name}@user") } else { (*name).to_owned() };
        let text = ALL.iter().map(given).collect::<Vec<_>>().join(",");
        let all = Permissions::parse(&text).expect("each is well-formed");
        assert_eq!(all.iter().count(), ALL.len());
        assert!(all.has_shells() && all.has_files() && all.has_health() && all.has_power());
    }

    #[test]
    fn the_signed_in_users_files_come_first() {
        let first = |text: &str| Permissions::read(text).unwrap().files_account().to_owned();
        assert_eq!(first("files.see@account:web,terminal.open@account:kim"), "account:web");
        for text in ["files.see@any", "files.get@user,files.see@account:web", "terminal.open@account:kim", "*,*@*"] {
            assert_eq!(first(text), "user", "{text}");
        }
    }

    #[test]
    fn what_someone_has_is_read_back_as_it_was() {
        for permissions in ["", "screen.watch", "files.get,terminal.open@account:web"].map(Permissions::parse) {
            let permissions = permissions.unwrap();
            assert_eq!(Permissions::read(&permissions.to_string()), Some(permissions));
        }
        let owners = Permissions::everything();
        assert_eq!(Permissions::parse(&owners.to_string()), None, "a change can't give it");
        assert_eq!(Permissions::read(&owners.to_string()), Some(owners));
        assert_eq!(Permissions::read("Screen"), None);
    }

    #[test]
    fn as_some_account_or_other() {
        let has = |text: &str, name| Permissions::parse(text).unwrap().has_as_any(name);
        assert!(has("terminal.open@account:web", TERMINAL));
        assert!(has("*@any", TERMINAL));
        assert!(!has("terminal.open@user", SCRIPTS));
        // Everything, but as nobody.
        assert!(!has("*", TERMINAL));
        assert!(!has("terminal.open", TERMINAL));
        assert!(Permissions::everything().has_as_any(TERMINAL));
        assert!(Permissions::parse("").unwrap().is_empty());
    }
}
