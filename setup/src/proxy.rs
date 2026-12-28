//! A relay behind nginx or Caddy: finding out which one is there, what it
//! has to be told, and whether it passes requests on. Its own files are
//! left alone: other sites may depend on them.

use std::process::Command;

use crate::probe::RelayAddress;

/// The program listening on `port`, if `ss` can tell.
pub fn listener(port: u16) -> Option<String> {
    let output = Command::new("ss").args(["-Hltnp", &format!("sport = :{port}")]).output().ok()?;
    program(&String::from_utf8_lossy(&output.stdout))
}

/// `… users:(("nginx",pid=1,fd=6),…)`.
fn program(line: &str) -> Option<String> {
    let name = line.split_once("users:((\"")?.1.split('"').next()?;
    // Any program can call itself anything, and this goes on a terminal.
    let plain = |character: char| character.is_ascii_alphanumeric() || "-_.: /".contains(character);
    (!name.is_empty() && name.chars().all(plain)).then(|| name.to_owned())
}

/// Whether `program` is what a container's published port looks like from
/// outside. A proxy in there can't reach this server's 127.0.0.1.
pub fn in_a_container(program: &str) -> bool {
    ["docker-proxy", "rootlessport", "conmon", "pasta", "slirp4netns"].iter().any(|known| program.starts_with(known))
}

pub fn caddy(address: &RelayAddress, port: u16) -> String {
    let site = address.display();
    format!(
        "{site} {{
    tls {{
        reuse_private_keys
    }}
    reverse_proxy 127.0.0.1:{port}
}}"
    )
}

pub fn nginx(address: &RelayAddress, port: u16) -> String {
    let RelayAddress { host, port: public } = address;
    let name = if host.contains(':') { format!("[{host}]") } else { host.clone() };
    format!(
        "map $http_upgrade $connection_upgrade {{
    default upgrade;
    ''      close;
}}

server {{
    listen {public} ssl;
    server_name {name};
    ssl_certificate     /etc/letsencrypt/live/{host}/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/{host}/privkey.pem;

    location / {{
        proxy_pass http://127.0.0.1:{port};
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        # Live video: pass it on as it comes, and leave quiet connections open.
        proxy_buffering off;
        proxy_read_timeout 1h;
        proxy_send_timeout 1h;
    }}
}}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What's printed is what the docs say, which is what was tested.
    #[test]
    fn same_as_the_docs() {
        let docs = include_str!("../../dashboard/docs/02-relay.md").replace("\r\n", "\n");
        let address = RelayAddress::parse("relay.example.com").unwrap();
        for config in [caddy(&address, 8080), nginx(&address, 8080)] {
            assert!(docs.contains(&config), "not in the docs:\n{config}");
        }
    }

    #[test]
    fn follows_the_address() {
        let address = RelayAddress::parse("relay.example.com:8443").unwrap();
        assert!(caddy(&address, 9000).starts_with("relay.example.com:8443 {"));
        assert!(caddy(&address, 9000).contains("reverse_proxy 127.0.0.1:9000\n"));
        let nginx = nginx(&address, 9000);
        assert!(nginx.contains("listen 8443 ssl;") && nginx.contains("proxy_pass http://127.0.0.1:9000;"));
        assert!(caddy(&RelayAddress::parse("[2001:db8::1]").unwrap(), 1).starts_with("[2001:db8::1] {"));
    }

    #[test]
    fn reads_which_program_listens() {
        let line = "LISTEN 0 511 0.0.0.0:443 0.0.0.0:* users:((\"nginx\",pid=12,fd=6),(\"nginx\",pid=11,fd=6))\n";
        assert_eq!(program(line).as_deref(), Some("nginx"));
        assert_eq!(program("LISTEN 0 511 0.0.0.0:443 0.0.0.0:*\n"), None);
        assert_eq!(program("users:((\"\x1b[2J\",pid=1,fd=1))"), None);
        assert_eq!(program(""), None);
        assert!(in_a_container("docker-proxy") && !in_a_container("caddy"));
    }
}
