//! The machines, in words.

use hawk_client::may;
use hawk_client::protocol::Machine;
use serde_json::{Value, json};

/// Without what would move the cursor or worse: names are other people's.
pub fn clean(text: &str) -> String {
    text.chars().map(|one| if one.is_control() { ' ' } else { one }).collect()
}

/// By name, or the start of one if no other has it.
pub fn find<'a>(machines: &'a [Machine], name: &str) -> Result<&'a Machine, String> {
    let wanted = name.to_lowercase();
    let named = |test: &dyn Fn(&str) -> bool| -> Vec<&Machine> {
        machines.iter().filter(|machine| test(&machine.name.to_lowercase())).collect()
    };
    let exact = machines.iter().filter(|machine| machine.id == name).chain(named(&|name| name == wanted)).collect::<Vec<_>>();
    let found = if exact.is_empty() { named(&|name| name.starts_with(&wanted)) } else { exact };
    match found[..] {
        [one] => Ok(one),
        [] => Err(format!("there's no machine called {name}: `hawk machines` lists them")),
        _ => {
            let list = found.iter().map(|machine| format!("\n  {}  {}  {}", machine.id, clean(&machine.name), whose(machine)));
            Err(format!("{} machines are called that. Say which by its id:{}", found.len(), list.collect::<String>()))
        }
    }
}

/// Why no terminal can be opened there now, if so.
pub fn no_terminal(machine: &Machine) -> Option<String> {
    let name = clean(&machine.name);
    if machine.fleet.is_none() {
        Some(format!("{name} hasn't been added to a fleet yet: add it in the dashboard or the app"))
    } else if !machine.has_shell() || !machine.permissions.has_as_any(may::TERMINAL) {
        Some(format!("you may not open terminals on {name}"))
    } else if !machine.online {
        Some(format!("{name} is offline"))
    } else {
        None
    }
}

fn whose(machine: &Machine) -> String {
    if machine.owner { "yours".into() } else { clean(&machine.owner_email) }
}

/// How long ago, roughly.
pub fn ago(seconds: i64) -> String {
    match seconds.max(0) {
        0..60 => "just now".into(),
        minutes @ 60..3600 => format!("{} min ago", minutes / 60),
        hours @ 3600..172_800 => format!("{} h ago", hours / 3600),
        days => format!("{} days ago", days / 86_400),
    }
}

/// As the dashboard has it: "15.9 GB".
pub fn size(bytes: u64) -> String {
    let (mut of, mut unit) = (1, "B");
    for name in ["KB", "MB", "GB", "TB"] {
        if bytes / of >= 1024 {
            (of, unit) = (of * 1024, name);
        }
    }
    let tenths = bytes / of * 10 + (bytes % of * 10 + of / 2) / of;
    if of == 1 || tenths >= 1000 { format!("{} {unit}", (tenths + 5) / 10) } else { format!("{}.{} {unit}", tenths / 10, tenths % 10) }
}

pub fn state(machine: &Machine, now: i64) -> String {
    match machine.last_seen_at {
        _ if machine.fleet.is_none() => "not added".into(),
        _ if machine.online => "online".into(),
        _ if machine.restarting => "restarting".into(),
        Some(seen) => format!("offline, {}", ago(now - seen)),
        None => "offline".into(),
    }
}

pub const HEADER: [&str; 5] = ["Machine", "State", "Whose", "Tags", "Version"];

pub fn cells(machine: &Machine, now: i64) -> [String; 5] {
    let version = clean(machine.version.as_deref().unwrap_or_default());
    [
        clean(&machine.name),
        state(machine, now),
        whose(machine),
        clean(&machine.tags.as_deref().unwrap_or_default().join(", ")),
        if machine.update_available.is_some() { format!("{version} (update waiting)") } else { version },
    ]
}

/// As wide as what's in it.
pub fn table(machines: &[Machine], now: i64) -> String {
    let rows: Vec<[String; 5]> =
        std::iter::once(HEADER.map(str::to_owned)).chain(machines.iter().map(|machine| cells(machine, now))).collect();
    let widths: [usize; 5] = std::array::from_fn(|at| rows.iter().map(|row| row[at].chars().count()).max().unwrap_or(0));
    let line = |row: &[String; 5]| {
        let cells = row.iter().zip(widths).map(|(cell, width)| format!("{cell:width$}  "));
        cells.collect::<String>().trim_end().to_owned() + "\n"
    };
    rows.iter().map(line).collect()
}

pub fn to_json(machines: &[Machine]) -> Value {
    let one = |machine: &Machine| {
        json!({
            "id": machine.id,
            "name": machine.name,
            "hostname": machine.hostname,
            "owner": machine.owner_email,
            "mine": machine.owner,
            "added": machine.fleet.is_some(),
            "online": machine.online,
            "lastSeenAt": machine.last_seen_at,
            "tags": machine.tags.as_deref().unwrap_or_default(),
            "version": machine.version,
            "updateAvailable": machine.update_available,
            "permissions": machine.permissions.iter().collect::<Vec<_>>(),
        })
    };
    machines.iter().map(one).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn machine(name: &str, online: bool) -> Machine {
        serde_json::from_value(json!({
            "id": format!("id-{name}"), "name": name, "hostname": name, "ownerEmail": "me@example.com", "owner": true,
            "fleet": "f", "permissions": ["terminal.open@user"], "online": online, "lastSeenAt": 1_000, "version": "1.0.0",
            "tags": ["home"],
        }))
        .unwrap()
    }

    #[test]
    fn a_machine_is_found_by_its_name_or_the_start_of_it() {
        let machines = [machine("Living room", true), machine("Office", true), machine("Office 2", true)];
        let found = |name| find(&machines, name).map(|machine| machine.name.as_str());
        assert_eq!(found("living ROOM"), Ok("Living room"));
        assert_eq!(found("liv"), Ok("Living room"));
        assert_eq!(found("office"), Ok("Office"));
        assert_eq!(found("id-Office 2"), Ok("Office 2"));
        assert!(found("off").unwrap_err().contains("id-Office 2  Office 2  yours"));
        assert!(found("garage").unwrap_err().contains("no machine called garage"));
    }

    #[test]
    fn a_list_lines_up_and_nobody_moves_the_cursor() {
        let mut shared = machine("Evil\x1b[2J", false);
        (shared.owner, shared.owner_email) = (false, "sam@example.com".into());
        let shown = table(&[machine("PC", true), shared], 1_000 + 7_200);
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines[0], "Machine   State             Whose            Tags  Version");
        assert_eq!(lines[1], "PC        online            yours            home  1.0.0");
        assert_eq!(lines[2], "Evil [2J  offline, 2 h ago  sam@example.com  home  1.0.0");
    }

    #[test]
    fn sizes_are_short() {
        let all = [(0, "0 B"), (1_023, "1023 B"), (1_536, "1.5 KB"), (150 << 20, "150 MB"), (17_072_495_001, "15.9 GB"), (3 << 50, "3072 TB")];
        for (bytes, shown) in all {
            assert_eq!(size(bytes), shown);
        }
    }

    #[test]
    fn why_there_is_no_terminal() {
        assert_eq!(no_terminal(&machine("PC", true)), None);
        assert_eq!(no_terminal(&machine("PC", false)).unwrap(), "PC is offline");
        let mut watched = machine("PC", true);
        watched.permissions = hawk_client::fleet::Permissions::read("screen.watch").unwrap();
        assert_eq!(no_terminal(&watched).unwrap(), "you may not open terminals on PC");
    }
}
