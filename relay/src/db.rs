//! SQLite persistence: accounts, sessions and invites. Live connection state
//! stays in the registry; only what must survive a restart lives here.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hawk_client::fleet::Permissions;
use hawk_client::may;
use rusqlite::{Connection, OptionalExtension, params};

use crate::joining::{MAX_ASKING, Waits};
use crate::account_networks::AccountNetworks;
use crate::client_ip::Network;
use crate::fleets::{Access, Fleets};
use crate::relay_groups::{self, POWERS_SQL, Powers, powers_from};
use crate::saved_scripts::{self, Saved};
use crate::script_results;
use crate::waiting_scripts;
use crate::sign_in_alerts::{self, AlertView, News, Place};
use crate::trusted_devices::{self, DeviceView};

/// Schema migrations, applied in order. `PRAGMA user_version` records how
/// many have run. Append new ones; never edit a released one.
const MIGRATIONS: &[&str] = &["
    CREATE TABLE users (
        id            INTEGER PRIMARY KEY,
        email         TEXT    NOT NULL UNIQUE,   -- stored lowercased
        password_hash TEXT    NOT NULL,          -- argon2id PHC string
        is_admin      INTEGER NOT NULL DEFAULT 0,
        disabled      INTEGER NOT NULL DEFAULT 0,
        created_at    INTEGER NOT NULL           -- unix seconds
    );
    CREATE TABLE sessions (
        id         INTEGER PRIMARY KEY,
        token_hash BLOB    NOT NULL UNIQUE,      -- SHA-256 of the cookie value
        user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    );
    CREATE TABLE invites (
        id           INTEGER PRIMARY KEY,
        token_hash   BLOB    NOT NULL UNIQUE,    -- SHA-256 of the invite token
        created_by   INTEGER REFERENCES users(id) ON DELETE SET NULL,
        grants_admin INTEGER NOT NULL DEFAULT 0,
        created_at   INTEGER NOT NULL,
        expires_at   INTEGER NOT NULL,
        used_by      INTEGER REFERENCES users(id) ON DELETE SET NULL,
        used_at      INTEGER
    );
", "
    CREATE TABLE machines (
        id              INTEGER PRIMARY KEY,
        public_id       TEXT    NOT NULL UNIQUE,   -- what dashboards and the API use
        owner_id        INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        name            TEXT    NOT NULL,          -- set by the owner; defaults to hostname
        hostname        TEXT    NOT NULL,          -- as last reported by the machine
        credential_hash BLOB    NOT NULL UNIQUE,   -- SHA-256 of the machine's credential
        created_at      INTEGER NOT NULL,
        last_seen_at    INTEGER
    );
    CREATE TABLE enrollment_codes (
        id         INTEGER PRIMARY KEY,
        code_hash  BLOB    NOT NULL UNIQUE,
        owner_id   INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    );
    CREATE TABLE machine_shares (
        machine_id INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
        user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        role       TEXT    NOT NULL CHECK (role IN ('view', 'control')),
        created_at INTEGER NOT NULL,
        PRIMARY KEY (machine_id, user_id)
    );
", "
    -- Machines authenticate with a key pair instead of a bearer credential.
    -- key_fingerprint is SHA-256(public_key); rows enrolled before this
    -- migration keep their old credential hash there, have no public_key,
    -- and can't connect until they're enrolled again.
    ALTER TABLE machines RENAME COLUMN credential_hash TO key_fingerprint;
    ALTER TABLE machines ADD COLUMN public_key BLOB;   -- uncompressed P-256 point, 65 bytes
    ALTER TABLE machines ADD COLUMN key_storage TEXT;  -- 'tpm' or 'software', as reported by the machine
", "
    -- Where a session signed in from, so its owner can tell them apart.
    -- NULL for sessions created before this migration.
    ALTER TABLE sessions ADD COLUMN user_agent TEXT;
    ALTER TABLE sessions ADD COLUMN ip TEXT;
", "
    -- Temporary shares. A share grants access only while
    -- starts_at <= now < expires_at (NULL: no bound); the relay deletes it
    -- once it expires. A single_view share is used up by one viewing.
    ALTER TABLE machine_shares ADD COLUMN starts_at INTEGER;
    ALTER TABLE machine_shares ADD COLUMN expires_at INTEGER;
    ALTER TABLE machine_shares ADD COLUMN single_view INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX machine_shares_expires_at ON machine_shares (expires_at) WHERE expires_at IS NOT NULL;
    CREATE INDEX machine_shares_starts_at ON machine_shares (starts_at) WHERE starts_at IS NOT NULL;
", "
    -- End-to-end encryption. Passwords never reach the relay any more: the
    -- browser derives an auth key from the password (that's what
    -- password_hash now hashes) and a wrapping key, under which it stores
    -- the user's identity key here. 'legacy' accounts still hash the
    -- password itself until their next login upgrades them.
    ALTER TABLE users ADD COLUMN kdf TEXT NOT NULL DEFAULT 'legacy';  -- 'legacy' or 'pbkdf2-sha256'
    ALTER TABLE users ADD COLUMN kdf_iterations INTEGER;
    ALTER TABLE users ADD COLUMN public_key BLOB;   -- identity key, uncompressed P-256 point
    ALTER TABLE users ADD COLUMN wrapped_key BLOB;  -- its private half, encrypted in the browser

    -- The owner's key, MACed with the enrollment code, which the relay never
    -- sees: the machine checks it to pin its owner. The machine answers with
    -- its own MACed key, which the owner's browser checks before endorsing it.
    ALTER TABLE enrollment_codes ADD COLUMN owner_binding BLOB;
    ALTER TABLE machines ADD COLUMN enroll_code_hash BLOB;
    ALTER TABLE machines ADD COLUMN enroll_binding BLOB;
    ALTER TABLE machines ADD COLUMN endorsement BLOB;  -- owner's signature over the machine's key

    -- What the owner signed for each share, which the machine checks itself.
    ALTER TABLE machine_shares ADD COLUMN grant_statement TEXT;
    ALTER TABLE machine_shares ADD COLUMN grant_signature BLOB;

    -- Signed by the owner when access is taken away; the machine is sent
    -- every one for it each time it connects.
    CREATE TABLE machine_revocations (
        id         INTEGER PRIMARY KEY,
        machine_id INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
        statement  TEXT    NOT NULL,
        signature  BLOB    NOT NULL,
        created_at INTEGER NOT NULL
    );
", "
    -- A third share role, dev: a shell (and files), no video. SQLite can't
    -- change a CHECK in place, so the table is rebuilt with the same rows.
    CREATE TABLE machine_shares_new (
        machine_id      INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
        user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        role            TEXT    NOT NULL CHECK (role IN ('view', 'control', 'dev')),
        created_at      INTEGER NOT NULL,
        starts_at       INTEGER,
        expires_at      INTEGER,
        single_view     INTEGER NOT NULL DEFAULT 0,
        grant_statement TEXT,
        grant_signature BLOB,
        PRIMARY KEY (machine_id, user_id)
    );
    INSERT INTO machine_shares_new
        (machine_id, user_id, role, created_at, starts_at, expires_at, single_view, grant_statement, grant_signature)
        SELECT machine_id, user_id, role, created_at, starts_at, expires_at, single_view, grant_statement,
               grant_signature
        FROM machine_shares;
    DROP TABLE machine_shares;
    ALTER TABLE machine_shares_new RENAME TO machine_shares;
    CREATE INDEX machine_shares_expires_at ON machine_shares (expires_at) WHERE expires_at IS NOT NULL;
    CREATE INDEX machine_shares_starts_at ON machine_shares (starts_at) WHERE starts_at IS NOT NULL;
", "
    -- Second factors. A TOTP seed has to be readable to check a code, so
    -- it's encrypted under the relay's secret key rather than hashed.
    CREATE TABLE mfa_factors (
        id           INTEGER PRIMARY KEY,
        user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        kind         TEXT    NOT NULL CHECK (kind IN ('totp')),
        label        TEXT    NOT NULL,
        secret       BLOB    NOT NULL,             -- sealed with auth::SecretKey
        last_counter INTEGER NOT NULL DEFAULT -1,  -- last time step accepted: no replays
        created_at   INTEGER NOT NULL,
        last_used_at INTEGER
    );
    CREATE INDEX mfa_factors_user_id ON mfa_factors (user_id);
    -- Single-use codes for when every factor is lost. Only their SHA-256.
    CREATE TABLE recovery_codes (
        id        INTEGER PRIMARY KEY,
        user_id   INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        code_hash BLOB    NOT NULL,
        used_at   INTEGER
    );
    CREATE INDEX recovery_codes_user_id ON recovery_codes (user_id);
    -- When the session last proved a second factor; step-up actions need
    -- it to be recent.
    ALTER TABLE sessions ADD COLUMN step_up_at INTEGER;

    -- Email ownership. Accounts from before this are taken as verified.
    ALTER TABLE users ADD COLUMN email_verified_at INTEGER;
    UPDATE users SET email_verified_at = created_at;
    CREATE TABLE email_verifications (
        id         INTEGER PRIMARY KEY,
        token_hash BLOB    NOT NULL UNIQUE,
        user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    );

    -- Instance-wide policy the admin sets, as key/value.
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
", "
    -- Analytics: whether the owner let this share read the machine's
    -- health and processes. Part of the signed grant; the machine checks it.
    ALTER TABLE machine_shares ADD COLUMN analytics INTEGER NOT NULL DEFAULT 0;
", "
    -- The audit log: what was done, by whom, on which machine, from where.
    -- Metadata only: the relay never sees what a view, a shell or a file
    -- carried. No foreign keys, so a row outlives the machine it's about;
    -- the machine's name is kept as it was. Pruned past the retention.
    CREATE TABLE audit_events (
        id           INTEGER PRIMARY KEY,
        at           INTEGER NOT NULL,   -- unix seconds
        kind         TEXT    NOT NULL,   -- audit::Kind
        user_id      INTEGER,            -- who did it; NULL for an unknown account
        subject_id   INTEGER,            -- the account it was done to, if another
        machine_id   TEXT,               -- the machine's public id
        machine_name TEXT,
        owner_id     INTEGER,            -- the machine's owner, who sees every row about it
        role         TEXT,               -- the role it was done with
        ip           TEXT,
        user_agent   TEXT,
        details      TEXT                -- JSON object, audit::Details
    );
    CREATE INDEX audit_events_at ON audit_events (at);
    CREATE INDEX audit_events_user ON audit_events (user_id, id) WHERE user_id IS NOT NULL;
    CREATE INDEX audit_events_subject ON audit_events (subject_id, id) WHERE subject_id IS NOT NULL;
    CREATE INDEX audit_events_owner ON audit_events (owner_id, id) WHERE owner_id IS NOT NULL;
    CREATE INDEX audit_events_machine ON audit_events (machine_id, id) WHERE machine_id IS NOT NULL;
", "
    -- Passkeys (WebAuthn) as a second factor beside TOTP. SQLite can't
    -- change a CHECK in place, so mfa_factors is rebuilt with the same rows.
    -- A passkey is a public key: nothing to seal, only its integrity matters.
    CREATE TABLE mfa_factors_new (
        id            INTEGER PRIMARY KEY,
        user_id       INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        kind          TEXT    NOT NULL CHECK (kind IN ('totp', 'passkey')),
        label         TEXT    NOT NULL,
        secret        BLOB,                          -- totp: the seed, sealed with auth::SecretKey
        last_counter  INTEGER NOT NULL DEFAULT -1,   -- totp: last time step accepted; passkey: sign counter
        created_at    INTEGER NOT NULL,
        last_used_at  INTEGER,
        credential_id BLOB    UNIQUE,                -- passkey: as the authenticator named it
        credential    TEXT,                          -- passkey: COSE public key, algorithm and flags, JSON
        transports    TEXT,                          -- passkey: how the browser reached it, JSON array
        CHECK ((kind = 'totp') = (secret IS NOT NULL)),
        CHECK ((kind = 'passkey') = (credential_id IS NOT NULL AND credential IS NOT NULL))
    );
    INSERT INTO mfa_factors_new (id, user_id, kind, label, secret, last_counter, created_at, last_used_at)
        SELECT id, user_id, kind, label, secret, last_counter, created_at, last_used_at FROM mfa_factors;
    DROP TABLE mfa_factors;
    ALTER TABLE mfa_factors_new RENAME TO mfa_factors;
    CREATE INDEX mfa_factors_user_id ON mfa_factors (user_id);
    -- The account's WebAuthn user handle: random, so it says nothing about
    -- the account. Made with its first passkey.
    ALTER TABLE users ADD COLUMN webauthn_handle BLOB;
", "
    -- Where the account may be used from: comma-separated networks, NULL for
    -- no limit (see account_networks.rs).
    ALTER TABLE users ADD COLUMN allowed_networks TEXT;
    ALTER TABLE users ADD COLUMN denied_networks TEXT;
", "
    -- Alerts about sign-ins from somewhere new (see sign_in_alerts.rs): what
    -- each account has signed in from, and the alerts nobody answered yet.
    ALTER TABLE users ADD COLUMN sign_in_alerts INTEGER NOT NULL DEFAULT 1;
    CREATE TABLE known_places (
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        kind    TEXT    NOT NULL CHECK (kind IN ('network', 'browser')),
        value   TEXT    NOT NULL,
        PRIMARY KEY (user_id, kind, value)
    ) WITHOUT ROWID;
    CREATE TABLE sign_in_alerts (
        id          INTEGER PRIMARY KEY,
        user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        session_id  INTEGER REFERENCES sessions(id) ON DELETE SET NULL,  -- the new one, while it lasts
        at          INTEGER NOT NULL,
        ip          TEXT    NOT NULL,
        user_agent  TEXT,
        new_network TEXT,   -- as in known_places; NULL when it was known
        new_browser TEXT
    );
    CREATE INDEX sign_in_alerts_user_id ON sign_in_alerts (user_id);
    CREATE INDEX sign_in_alerts_session_id ON sign_in_alerts (session_id);
", "
    -- Browsers that skip the second factor when signing in (see
    -- trusted_devices.rs). Only the SHA-256 of what they hold.
    CREATE TABLE trusted_devices (
        id           INTEGER PRIMARY KEY,
        user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        token_hash   BLOB    NOT NULL UNIQUE,
        user_agent   TEXT,               -- as last seen, like the address
        ip           TEXT    NOT NULL,
        created_at   INTEGER NOT NULL,
        last_used_at INTEGER NOT NULL,
        expires_at   INTEGER NOT NULL
    );
    CREATE INDEX trusted_devices_user_id ON trusted_devices (user_id);
    -- The trusted browser a session was started from.
    ALTER TABLE sessions ADD COLUMN device_id INTEGER REFERENCES trusted_devices(id) ON DELETE SET NULL;
    CREATE INDEX sessions_device_id ON sessions (device_id) WHERE device_id IS NOT NULL;
", "
    -- What the machine has, space-separated ('screen', 'shell', ...); NULL for all of it.
    ALTER TABLE machines ADD COLUMN features TEXT;
", "
    -- What each account calls its machines, also those shared with it: a JSON
    -- array of names. Nobody else sees them.
    CREATE TABLE machine_tags (
        user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        machine_id INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
        tags       TEXT NOT NULL,
        PRIMARY KEY (user_id, machine_id)
    ) WITHOUT ROWID;
    CREATE INDEX machine_tags_machine_id ON machine_tags (machine_id);
", "
    -- How an account is told that something is up with a machine of its own
    -- (see machine_alerts.rs). The address is sealed; its host is to show.
    CREATE TABLE alert_ways (
        id         TEXT PRIMARY KEY,
        user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        kind       TEXT NOT NULL,
        name       TEXT NOT NULL,
        host       TEXT,
        address    BLOB NOT NULL,
        created_at INTEGER NOT NULL,
        last_at    INTEGER,
        last_error TEXT
    );
    CREATE INDEX alert_ways_user_id ON alert_ways (user_id);
    -- When its owner wants to know that a machine is offline, as JSON, and
    -- whether they've been told.
    ALTER TABLE machines ADD COLUMN offline_rule TEXT;
    ALTER TABLE machines ADD COLUMN offline_told INTEGER NOT NULL DEFAULT 0;
", "
    -- The code sent to a phone number, sealed, until it's been typed in.
    ALTER TABLE alert_ways ADD COLUMN code BLOB;
    ALTER TABLE alert_ways ADD COLUMN code_until INTEGER;
    ALTER TABLE alert_ways ADD COLUMN code_tries INTEGER NOT NULL DEFAULT 0;
", "
    -- What a phone listens with (phone_alerts.rs), and what waits for it,
    -- sealed.
    ALTER TABLE alert_ways ADD COLUMN token_hash BLOB;
    CREATE UNIQUE INDEX alert_ways_token_hash ON alert_ways (token_hash);
    CREATE TABLE alert_inbox (
        id     INTEGER PRIMARY KEY AUTOINCREMENT,
        way_id TEXT NOT NULL REFERENCES alert_ways(id) ON DELETE CASCADE,
        sealed BLOB NOT NULL,
        at     INTEGER NOT NULL
    );
    CREATE INDEX alert_inbox_way_id ON alert_inbox (way_id, id);
", "
    -- Scripts an account keeps for itself, sealed so that only it can read
    -- them (saved_scripts.rs).
    CREATE TABLE saved_scripts (
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        id      TEXT    NOT NULL,
        version INTEGER NOT NULL,
        sealed  BLOB    NOT NULL,
        at      INTEGER NOT NULL,
        PRIMARY KEY (user_id, id)
    );
", "
    -- Copies of how scripts went, sealed by the machine for the account that
    -- sent them (script_results.rs).
    CREATE TABLE script_results (
        seq        INTEGER PRIMARY KEY,
        user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        machine_id INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
        run        TEXT    NOT NULL,
        key        BLOB    NOT NULL,
        about      BLOB    NOT NULL,
        output     BLOB    NOT NULL,
        UNIQUE (user_id, machine_id, run)
    );
    CREATE INDEX script_results_machine_id ON script_results (machine_id);
", "
    -- Scripts for machines that are off, sealed for the machine and signed by
    -- whoever left them (waiting_scripts.rs), and the key each is sealed for,
    -- signed by the machine.
    ALTER TABLE machines ADD COLUMN mailbox_statement TEXT;
    ALTER TABLE machines ADD COLUMN mailbox_signature BLOB;
    CREATE TABLE waiting_scripts (
        seq        INTEGER PRIMARY KEY,
        user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        machine_id INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
        run        TEXT    NOT NULL,
        statement  TEXT    NOT NULL,
        signature  BLOB    NOT NULL,
        sealed     BLOB    NOT NULL,
        key        BLOB    NOT NULL,
        about      BLOB    NOT NULL,
        until      INTEGER NOT NULL,
        problem    TEXT,
        UNIQUE (user_id, machine_id, run)
    );
    CREATE INDEX waiting_scripts_machine_id ON waiting_scripts (machine_id);
", "
    -- Top fleets, and the changes that made each what it is, signed by those
    -- who made them (fleets.rs).
    CREATE TABLE fleets (
        id        TEXT PRIMARY KEY,
        owner_key TEXT NOT NULL UNIQUE   -- base64
    );
    CREATE TABLE fleet_changes (
        fleet_id  TEXT    NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
        number    INTEGER NOT NULL,
        statement TEXT    NOT NULL,
        signature TEXT    NOT NULL,      -- base64
        PRIMARY KEY (fleet_id, number)
    ) WITHOUT ROWID;
    -- Whom each is about, by key: what follows from its changes, to look up.
    CREATE TABLE fleet_people (
        person   TEXT NOT NULL,
        fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
        PRIMARY KEY (person, fleet_id)
    ) WITHOUT ROWID;
    CREATE INDEX fleet_people_fleet_id ON fleet_people (fleet_id);
    -- Shares for one visit that had it: the change that gave it.
    CREATE TABLE fleet_used (
        fleet_id TEXT    NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
        share    TEXT    NOT NULL,
        once     INTEGER NOT NULL,
        PRIMARY KEY (fleet_id, share, once)
    ) WITHOUT ROWID;
    -- Every machine is in a top fleet, which says who may do what on it. Those
    -- from before have none, and are enrolled again.
    DROP TABLE machine_shares;
    DROP TABLE machine_revocations;
    DELETE FROM machines;
    DELETE FROM enrollment_codes;
    ALTER TABLE machines DROP COLUMN endorsement;
    ALTER TABLE machines ADD COLUMN fleet_id TEXT REFERENCES fleets(id) ON DELETE CASCADE;
    CREATE INDEX machines_fleet_id ON machines (fleet_id);
    ALTER TABLE enrollment_codes DROP COLUMN owner_binding;
    ALTER TABLE enrollment_codes ADD COLUMN fleet_id TEXT REFERENCES fleets(id) ON DELETE CASCADE;
    -- The first change of the fleet, MACed with the code (fleets.rs).
    ALTER TABLE enrollment_codes ADD COLUMN fleet_binding BLOB;
    -- As what someone did it: the owner, by a share, or in which groups.
    ALTER TABLE audit_events RENAME COLUMN role TO through;
", "
    -- Whether those who could stop it heard of a change (fleet_notices.rs).
    ALTER TABLE fleet_changes ADD COLUMN told INTEGER NOT NULL DEFAULT 0;
", "
    -- Who may run the relay, and which part of it (relay_groups.rs). There
    -- were only admins.
    CREATE TABLE relay_groups (
        id          INTEGER PRIMARY KEY,
        name        TEXT NOT NULL UNIQUE COLLATE NOCASE,
        permissions TEXT NOT NULL   -- by commas, or * for everything
    );
    CREATE TABLE relay_group_members (
        group_id INTEGER NOT NULL REFERENCES relay_groups(id) ON DELETE CASCADE,
        user_id  INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        PRIMARY KEY (group_id, user_id)
    ) WITHOUT ROWID;
    CREATE INDEX relay_group_members_user_id ON relay_group_members (user_id);
    INSERT INTO relay_groups (id, name, permissions) VALUES (1, 'Administrators', '*');
    INSERT INTO relay_group_members (group_id, user_id) SELECT 1, id FROM users WHERE is_admin;
    ALTER TABLE users DROP COLUMN is_admin;
",
    "
    -- Every setting goes by its id (settings.rs).
    INSERT INTO settings (key, value)
        SELECT 'recommended.' || said.key, said.value FROM settings s, json_each(s.value) said WHERE s.key = 'recommended';
    DELETE FROM settings WHERE key = 'recommended';
    UPDATE settings SET key = 'security.two-factor', value = iif(value = '1', 'on', 'off') WHERE key = 'require_mfa';
    UPDATE settings SET key = 'security.trusted-browsers' WHERE key = 'trusted_device_days';
    UPDATE audit_events SET kind = 'relay_setting_changed' WHERE kind IN ('mfa_policy_changed', 'recommendation_changed');
", "
    -- Accounts made without an invite (joining.rs): 'ask' until somebody
    -- approves them, 'confirm' until the first sign-in after opening the link
    -- sent to their address. NULL once in.
    ALTER TABLE users ADD COLUMN joining TEXT;
    -- What they say about themselves, until they're answered.
    ALTER TABLE users ADD COLUMN joining_note TEXT;
", "
    -- What an account may take up when it isn't what everyone may (limits.rs),
    -- by the setting's id.
    CREATE TABLE account_limits (
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        setting TEXT    NOT NULL,
        value   TEXT    NOT NULL,
        PRIMARY KEY (user_id, setting)
    ) WITHOUT ROWID;
", FLEETS_OWNED, "
    -- The first account's (company.rs): whom it's for, if that's said, whether
    -- they were sent it, and the company they've still to make the fleet of.
    ALTER TABLE invites ADD COLUMN email TEXT;
    ALTER TABLE invites ADD COLUMN mailed INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE invites ADD COLUMN company TEXT;             -- JSON
"];

/// Somebody may own more than one top fleet, once another is handed over to
/// them. SQLite can only drop that rule with the table, which would take all
/// that's in a fleet along: see [`migrate`].
const FLEETS_OWNED: &str = "
    CREATE TABLE fleets_owned (
        id        TEXT PRIMARY KEY,
        owner_key TEXT NOT NULL          -- base64
    );
    INSERT INTO fleets_owned (id, owner_key) SELECT id, owner_key FROM fleets;
    DROP TABLE fleets;
    ALTER TABLE fleets_owned RENAME TO fleets;
    CREATE INDEX fleets_owner_key ON fleets (owner_key);
";

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("creating {}: {error}", parent.display()))?;
        }
        let conn = Connection::open(path).map_err(|error| format!("opening {}: {error}", path.display()))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")
            .map_err(|error| error.to_string())?;
        check_not_newer(&conn).map_err(|error| format!("{}: {error}", path.display()))?;
        migrate(&conn).map_err(|error| format!("migrating {}: {error}", path.display()))?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    /// A fresh, migrated database that lives as long as this handle.
    #[cfg(test)]
    pub fn open_in_memory() -> Self {
        let conn = Connection::open_in_memory().expect("in-memory database");
        migrate(&conn).expect("migrating");
        Self { conn: Arc::new(Mutex::new(conn)) }
    }

    /// Runs `f` against the connection on the blocking pool, so queries never
    /// stall the async runtime.
    pub async fn call<F, R>(&self, f: F) -> rusqlite::Result<R>
    where
        F: FnOnce(&Connection) -> rusqlite::Result<R> + Send + 'static,
        R: Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let conn = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            f(&conn)
        })
        .await
        .expect("database task panicked")
    }
}

/// Refuses a database a newer relay has migrated: this one doesn't know the
/// schema, and writing into it could corrupt what the newer one expects.
/// That's the case after an update is rolled back without its backup.
fn check_not_newer(conn: &Connection) -> Result<(), String> {
    let applied: i64 =
        conn.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(|error| error.to_string())?;
    let known = i64::try_from(MIGRATIONS.len()).unwrap_or(i64::MAX);
    if applied > known {
        return Err(format!(
            "the database is at schema {applied}, newer than this relay knows ({known}). \
             Run the newer relay, or restore the backup taken before the update"
        ));
    }
    Ok(())
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let applied: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    for (version, migration) in (1_i64..).zip(MIGRATIONS).skip(usize::try_from(applied).unwrap_or(0)) {
        let replaces = *migration == FLEETS_OWNED;
        let enforced: bool = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
        // It can't be changed within one.
        if replaces {
            conn.pragma_update(None, "foreign_keys", false)?;
        }
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(migration)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
        if replaces {
            conn.pragma_update(None, "foreign_keys", enforced)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct User {
    pub id: i64,
    pub email: String,
    /// What the account may do on the relay itself.
    pub powers: Powers,
}

pub struct UserWithPassword {
    pub user: User,
    pub password_hash: String,
    pub disabled: bool,
}

/// How the browser turns this account's password into its auth and
/// wrapping keys.
pub struct LoginParams {
    pub kdf: String,
    pub iterations: Option<i64>,
}

/// The account's identity key, as the browser stored it.
pub struct UserKey {
    pub public_key: Vec<u8>,
    pub wrapped_key: Vec<u8>,
}

/// An account's derived credentials: the hash of its auth key, and its
/// identity key.
pub struct NewCredentials<'a> {
    pub password_hash: &'a str,
    pub iterations: i64,
    pub public_key: &'a [u8],
    pub wrapped_key: &'a [u8],
}

pub struct UserRow {
    pub user: User,
    pub disabled: bool,
    pub created_at: i64,
    pub mfa: bool,
    pub email_verified: bool,
    /// Limits where it can be used from.
    pub networks: bool,
}

pub struct InviteRow {
    pub id: i64,
    pub grants_admin: bool,
    pub created_at: i64,
    pub expires_at: i64,
    /// The only address it works for, if it's not for any.
    pub email: Option<String>,
}

pub enum SignupError {
    InvalidInvite,
    /// The invite is for another address.
    NotTheirs,
    EmailTaken,
    /// Too many wait for an answer.
    Full,
    Db(rusqlite::Error),
}

impl From<rusqlite::Error> for SignupError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Db(error)
    }
}

pub fn user_count(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))
}

pub fn find_user_by_email(conn: &Connection, email: &str) -> rusqlite::Result<Option<UserWithPassword>> {
    conn.query_row(
        &format!("SELECT u.id, u.email, {POWERS_SQL}, u.password_hash, u.disabled FROM users u WHERE u.email = ?1"),
        [email],
        |row| {
            Ok(UserWithPassword {
                user: User { id: row.get(0)?, email: row.get(1)?, powers: powers_from(row, 2)? },
                password_hash: row.get(3)?,
                disabled: row.get(4)?,
            })
        },
    )
    .optional()
}

pub fn login_params(conn: &Connection, email: &str) -> rusqlite::Result<Option<LoginParams>> {
    conn.query_row("SELECT kdf, kdf_iterations FROM users WHERE email = ?1", [email], |row| {
        Ok(LoginParams { kdf: row.get(0)?, iterations: row.get(1)? })
    })
    .optional()
}

pub fn user_key(conn: &Connection, user_id: i64) -> rusqlite::Result<Option<UserKey>> {
    conn.query_row(
        "SELECT public_key, wrapped_key FROM users
          WHERE id = ?1 AND public_key IS NOT NULL AND wrapped_key IS NOT NULL",
        [user_id],
        |row| Ok(UserKey { public_key: row.get(0)?, wrapped_key: row.get(1)? }),
    )
    .optional()
}

/// The identity key of the account with `email`: (user id, public key).
/// The key is None for an account that hasn't set one up yet.
/// With `require_verified`, accounts that haven't proved they own their
/// email are left out, so no one is handed a machine under an address they
/// typed but don't own.
pub fn public_key_by_email(
    conn: &Connection,
    email: &str,
    require_verified: bool,
) -> rusqlite::Result<Option<(i64, Option<Vec<u8>>)>> {
    conn.query_row(
        "SELECT id, public_key FROM users
          WHERE email = ?1 AND (email_verified_at IS NOT NULL OR NOT ?2) AND joining IS NOT 'ask'",
        params![email, require_verified],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

/// The account, unless it's disabled or gone.
pub fn active_user(conn: &Connection, user_id: i64) -> rusqlite::Result<Option<User>> {
    let sql = format!("SELECT u.id, u.email, {POWERS_SQL} FROM users u WHERE u.id = ?1 AND u.disabled = 0");
    conn.query_row(&sql, [user_id], |row| {
        Ok(User { id: row.get(0)?, email: row.get(1)?, powers: powers_from(row, 2)? })
    })
    .optional()
}

/// Moves a legacy account to derived credentials and gives it its identity
/// key. Only replaces `old_hash` on a legacy account: returns false if it
/// changed or was upgraded since it was read.
pub fn upgrade_account(
    conn: &Connection,
    user_id: i64,
    old_hash: &str,
    credentials: &NewCredentials<'_>,
) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        "UPDATE users SET password_hash = ?1, kdf = 'pbkdf2-sha256', kdf_iterations = ?2,
                          public_key = ?3, wrapped_key = ?4
          WHERE id = ?5 AND password_hash = ?6 AND kdf = 'legacy'",
        params![
            credentials.password_hash,
            credentials.iterations,
            credentials.public_key,
            credentials.wrapped_key,
            user_id,
            old_hash
        ],
    )?;
    Ok(changed > 0)
}

/// Without those who wait to be approved ([`list_asking`]).
pub fn list_users(conn: &Connection) -> rusqlite::Result<Vec<UserRow>> {
    let mut statement = conn.prepare(&format!(
        "SELECT u.id, u.email, {POWERS_SQL}, u.disabled, u.created_at,
                EXISTS (SELECT 1 FROM mfa_factors f WHERE f.user_id = u.id), u.email_verified_at IS NOT NULL,
                u.allowed_networks IS NOT NULL OR u.denied_networks IS NOT NULL
           FROM users u WHERE u.joining IS NOT 'ask' ORDER BY u.created_at, u.id",
    ))?;
    statement
        .query_map([], |row| {
            Ok(UserRow {
                user: User { id: row.get(0)?, email: row.get(1)?, powers: powers_from(row, 2)? },
                disabled: row.get(3)?,
                created_at: row.get(4)?,
                mfa: row.get(5)?,
                email_verified: row.get(6)?,
                networks: row.get(7)?,
            })
        })?
        .collect()
}

/// How many machines each account has, for those that have any.
pub fn machine_counts(conn: &Connection) -> rusqlite::Result<Vec<(i64, usize)>> {
    conn.prepare("SELECT owner_id, COUNT(*) FROM machines GROUP BY owner_id")?
        .query_map([], |row| Ok((row.get(0)?, row.get::<_, u32>(1)? as usize)))?
        .collect()
}

/// Every machine, for whoever runs the relay.
pub struct ListedMachine {
    pub public_id: String,
    pub name: String,
    pub owner: String,
    pub last_seen_at: Option<i64>,
}

pub fn list_machines(conn: &Connection) -> rusqlite::Result<Vec<ListedMachine>> {
    conn.prepare(
        "SELECT m.public_id, m.name, u.email, m.last_seen_at
           FROM machines m JOIN users u ON u.id = m.owner_id ORDER BY u.email, m.name, m.id",
    )?
    .query_map([], |row| {
        Ok(ListedMachine { public_id: row.get(0)?, name: row.get(1)?, owner: row.get(2)?, last_seen_at: row.get(3)? })
    })?
    .collect()
}

/// The database's size, without what waits in its write-ahead log.
pub fn size(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()", [], |row| row.get(0))
}

/// Disabling also ends every session the user has. For within a transaction
/// (crate::relay_groups::change).
pub fn set_user_disabled(conn: &Connection, user_id: i64, disabled: bool) -> rusqlite::Result<()> {
    conn.execute("UPDATE users SET disabled = ?1 WHERE id = ?2", params![disabled, user_id])?;
    if disabled {
        conn.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?;
        forget_devices(conn, user_id)?;
    }
    Ok(())
}

/// Where a session was signed in from.
#[derive(Debug, Clone)]
pub struct SessionOrigin {
    pub user_agent: Option<String>,
    pub ip: String,
}

pub fn create_session(
    conn: &Connection,
    token_hash: &[u8],
    user_id: i64,
    origin: &SessionOrigin,
    now: i64,
    expires_at: i64,
    step_up_at: Option<i64>,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO sessions (token_hash, user_id, user_agent, ip, created_at, expires_at, step_up_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![token_hash, user_id, origin.user_agent, origin.ip, now, expires_at, step_up_at],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Starts a session for someone who just signed in, and learns where from.
/// What was new about it, and whether the account is alerted: not on its
/// first sign-in, nor with alerts off.
pub fn sign_in(
    conn: &Connection,
    token_hash: &[u8],
    user_id: i64,
    origin: &SessionOrigin,
    now: i64,
    expires_at: i64,
    step_up_at: Option<i64>,
) -> rusqlite::Result<(News, bool)> {
    let tx = conn.unchecked_transaction()?;
    in_for_good(&tx, user_id)?;
    // Sessions from before places were remembered count too.
    for row in list_sessions(&tx, user_id, now)? {
        if let Some(ip) = row.ip {
            learn_place(&tx, user_id, &Place::from(&SessionOrigin { user_agent: row.user_agent, ip }))?;
        }
    }
    let first: bool =
        tx.query_row("SELECT NOT EXISTS (SELECT 1 FROM known_places WHERE user_id = ?1)", [user_id], |row| row.get(0))?;
    let place = Place::from(origin);
    let learned = learn_place(&tx, user_id, &place)?;
    let news = if first { News::default() } else { learned };
    let session_id = create_session(&tx, token_hash, user_id, origin, now, expires_at, step_up_at)?;
    let alert = news.any() && sign_in_alerts_enabled(&tx, user_id)?;
    if alert {
        tx.execute(
            "INSERT INTO sign_in_alerts (user_id, session_id, at, ip, user_agent, new_network, new_browser)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                user_id,
                session_id,
                now,
                origin.ip,
                origin.user_agent,
                news.address.then_some(place.network),
                news.browser.then_some(place.browser)
            ],
        )?;
    }
    tx.commit()?;
    Ok((news, alert))
}

/// Remembers a place, and says what about it wasn't known.
fn learn_place(conn: &Connection, user_id: i64, place: &Place) -> rusqlite::Result<News> {
    let mut statement =
        conn.prepare_cached("INSERT OR IGNORE INTO known_places (user_id, kind, value) VALUES (?1, ?2, ?3)")?;
    let mut learn =
        |kind: &str, value: &str| statement.execute(params![user_id, kind, value]).map(|learned| learned > 0);
    Ok(News { address: learn("network", &place.network)?, browser: learn("browser", &place.browser)? })
}

pub fn sign_in_alerts_enabled(conn: &Connection, user_id: i64) -> rusqlite::Result<bool> {
    conn.query_row("SELECT sign_in_alerts FROM users WHERE id = ?1", [user_id], |row| row.get(0))
}

/// Returns false when it already was.
pub fn set_sign_in_alerts(conn: &Connection, user_id: i64, enabled: bool) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        "UPDATE users SET sign_in_alerts = ?1 WHERE id = ?2 AND sign_in_alerts <> ?1",
        params![enabled, user_id],
    )?;
    Ok(changed > 0)
}

/// The account's unanswered alerts, newest first, but not one about
/// `session_id` itself.
pub fn list_sign_in_alerts(conn: &Connection, user_id: i64, session_id: i64) -> rusqlite::Result<Vec<AlertView>> {
    let mut statement = conn.prepare(
        "SELECT id, at, ip, user_agent, new_network IS NOT NULL, new_browser IS NOT NULL FROM sign_in_alerts
          WHERE user_id = ?1 AND session_id IS NOT ?2 ORDER BY id DESC",
    )?;
    statement
        .query_map([user_id, session_id], |row| {
            Ok(AlertView {
                id: row.get(0)?,
                at: row.get(1)?,
                ip: row.get(2)?,
                user_agent: row.get(3)?,
                new_address: row.get(4)?,
                new_browser: row.get(5)?,
            })
        })?
        .collect()
}

/// Settles an alert from the session `by`. Not theirs: ends every other
/// session and forgets what was new. Returns false if `by` has no such alert
/// to answer.
pub fn answer_sign_in_alert(
    conn: &Connection,
    user_id: i64,
    by: i64,
    alert_id: i64,
    mine: bool,
) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let place: Option<(Option<String>, Option<String>)> = tx
        .query_row(
            "DELETE FROM sign_in_alerts WHERE id = ?1 AND user_id = ?2 AND session_id IS NOT ?3
             RETURNING new_network, new_browser",
            [alert_id, user_id, by],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((network, browser)) = place else { return Ok(false) };
    if !mine {
        forget_other_devices(&tx, user_id, by)?;
        delete_other_sessions(&tx, user_id, by)?;
        tx.execute(
            "DELETE FROM known_places
              WHERE user_id = ?1 AND ((kind = 'network' AND value = ?2) OR (kind = 'browser' AND value = ?3))",
            params![user_id, network, browser],
        )?;
    }
    tx.commit()?;
    Ok(true)
}

/// A live session and where its account stands on second factors and
/// email.
pub struct SessionInfo {
    pub id: i64,
    pub user: User,
    pub step_up_at: Option<i64>,
    pub account: AccountFlags,
    pub networks: AccountNetworks,
}

/// What every request needs to know about the account besides who it is.
#[derive(Debug, Clone, Copy)]
pub struct AccountFlags {
    /// At least one second factor registered.
    pub mfa: bool,
    pub email_verified: bool,
    /// At least one of the second factors is a passkey.
    pub passkeys: bool,
}

const ACCOUNT_FLAGS_SQL: &str = "
    EXISTS (SELECT 1 FROM mfa_factors f WHERE f.user_id = u.id),
    u.email_verified_at IS NOT NULL,
    EXISTS (SELECT 1 FROM mfa_factors f WHERE f.user_id = u.id AND f.kind = 'passkey')";

fn account_flags_from(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<AccountFlags> {
    Ok(AccountFlags {
        mfa: row.get(first)?,
        email_verified: row.get(first + 1)?,
        passkeys: row.get(first + 2)?,
    })
}

/// The live session for this token: not expired, user not disabled.
pub fn find_session(conn: &Connection, token_hash: &[u8], now: i64) -> rusqlite::Result<Option<SessionInfo>> {
    conn.query_row(
        &format!(
            "SELECT s.id, u.id, u.email, {POWERS_SQL}, s.step_up_at, u.allowed_networks, u.denied_networks,
                    {ACCOUNT_FLAGS_SQL}
               FROM sessions s JOIN users u ON u.id = s.user_id
              WHERE s.token_hash = ?1 AND s.expires_at > ?2 AND u.disabled = 0"
        ),
        params![token_hash, now],
        |row| {
            Ok(SessionInfo {
                id: row.get(0)?,
                user: User { id: row.get(1)?, email: row.get(2)?, powers: powers_from(row, 3)? },
                step_up_at: row.get(4)?,
                networks: networks_from(row, 5)?,
                account: account_flags_from(row, 7)?,
            })
        },
    )
    .optional()
}

/// Lists that don't parse are an error, never an account without any.
fn networks_from(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<AccountNetworks> {
    let list = |column: usize| {
        let text: Option<String> = row.get(column)?;
        Network::parse_list(text.as_deref())
            .map_err(|error| rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, error.into()))
    };
    Ok(AccountNetworks { allow: list(first)?, deny: list(first + 1)? })
}

pub fn account_networks(conn: &Connection, user_id: i64) -> rusqlite::Result<AccountNetworks> {
    conn.query_row("SELECT allowed_networks, denied_networks FROM users WHERE id = ?1", [user_id], |row| {
        networks_from(row, 0)
    })
}

pub fn set_account_networks(conn: &Connection, user_id: i64, networks: &AccountNetworks) -> rusqlite::Result<()> {
    let text = |networks: &[Network]| {
        let entries: Vec<String> = networks.iter().map(Network::to_string).collect();
        (!entries.is_empty()).then(|| entries.join(","))
    };
    conn.execute(
        "UPDATE users SET allowed_networks = ?1, denied_networks = ?2 WHERE id = ?3",
        params![text(&networks.allow), text(&networks.deny), user_id],
    )?;
    Ok(())
}

pub fn account_flags(conn: &Connection, user_id: i64) -> rusqlite::Result<AccountFlags> {
    conn.query_row(&format!("SELECT {ACCOUNT_FLAGS_SQL} FROM users u WHERE u.id = ?1"), [user_id], |row| {
        account_flags_from(row, 0)
    })
}

/// Records that the session just proved a second factor.
pub fn set_step_up(conn: &Connection, session_id: i64, now: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE sessions SET step_up_at = ?1 WHERE id = ?2", params![now, session_id])?;
    Ok(())
}

pub fn delete_session(conn: &Connection, session_id: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM sessions WHERE id = ?1", [session_id])?;
    Ok(())
}

pub struct SessionRow {
    pub id: i64,
    pub user_agent: Option<String>,
    pub ip: Option<String>,
    pub created_at: i64,
    pub expires_at: i64,
}

/// The user's unexpired sessions, newest first.
pub fn list_sessions(conn: &Connection, user_id: i64, now: i64) -> rusqlite::Result<Vec<SessionRow>> {
    let mut statement = conn.prepare(
        "SELECT id, user_agent, ip, created_at, expires_at FROM sessions
          WHERE user_id = ?1 AND expires_at > ?2 ORDER BY created_at DESC, id DESC",
    )?;
    statement
        .query_map(params![user_id, now], |row| {
            Ok(SessionRow {
                id: row.get(0)?,
                user_agent: row.get(1)?,
                ip: row.get(2)?,
                created_at: row.get(3)?,
                expires_at: row.get(4)?,
            })
        })?
        .collect()
}

/// Ends the session and stops trusting the browser it was on. Returns false
/// if `user_id` has no such session.
pub fn delete_user_session(conn: &Connection, user_id: i64, session_id: i64) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM trusted_devices
          WHERE user_id = ?2 AND id = (SELECT device_id FROM sessions WHERE id = ?1 AND user_id = ?2)",
        params![session_id, user_id],
    )?;
    let deleted = tx.execute("DELETE FROM sessions WHERE id = ?1 AND user_id = ?2", params![session_id, user_id])?;
    tx.commit()?;
    Ok(deleted > 0)
}

/// Ends every other session and stops trusting every other browser.
pub fn sign_out_elsewhere(conn: &Connection, user_id: i64, keep: i64) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    forget_other_devices(&tx, user_id, keep)?;
    delete_other_sessions(&tx, user_id, keep)?;
    tx.commit()
}

/// Ends every session the user has except `keep`.
pub fn delete_other_sessions(conn: &Connection, user_id: i64, keep: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM sessions WHERE user_id = ?1 AND id <> ?2", params![user_id, keep])?;
    Ok(())
}

pub fn password_hash(conn: &Connection, user_id: i64) -> rusqlite::Result<String> {
    conn.query_row("SELECT password_hash FROM users WHERE id = ?1", [user_id], |row| row.get(0))
}

/// Replaces the password hash, ends every other session and forgets every
/// trusted browser, in one transaction. Only replaces `old_hash`: returns false if the password
/// changed since it was read, so a concurrent change isn't silently undone.
pub fn change_password(
    conn: &Connection,
    user_id: i64,
    old_hash: &str,
    new_hash: &str,
    wrapped_key: &[u8],
    keep_session: i64,
) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    // The identity key is re-wrapped under the new password in the same
    // step, so the two never disagree.
    let changed = tx.execute(
        "UPDATE users SET password_hash = ?1, wrapped_key = ?2
          WHERE id = ?3 AND password_hash = ?4 AND kdf <> 'legacy' AND public_key IS NOT NULL",
        params![new_hash, wrapped_key, user_id, old_hash],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    delete_other_sessions(&tx, user_id, keep_session)?;
    forget_devices(&tx, user_id)?;
    tx.commit()?;
    Ok(true)
}

pub fn create_invite(
    conn: &Connection,
    token_hash: &[u8],
    created_by: Option<i64>,
    grants_admin: bool,
    now: i64,
    expires_at: i64,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO invites (token_hash, created_by, grants_admin, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![token_hash, created_by, grants_admin, now, expires_at],
    )?;
    Ok(conn.last_insert_rowid())
}

/// An unused, unexpired invite.
pub fn find_invite(conn: &Connection, token_hash: &[u8], now: i64) -> rusqlite::Result<Option<InviteRow>> {
    conn.query_row(
        "SELECT id, grants_admin, created_at, expires_at, email FROM invites
          WHERE token_hash = ?1 AND used_by IS NULL AND expires_at > ?2",
        params![token_hash, now],
        invite_from_row,
    )
    .optional()
}

pub fn list_pending_invites(conn: &Connection, now: i64) -> rusqlite::Result<Vec<InviteRow>> {
    let mut statement = conn.prepare(
        "SELECT id, grants_admin, created_at, expires_at, email FROM invites
          WHERE used_by IS NULL AND expires_at > ?1 ORDER BY created_at DESC",
    )?;
    statement.query_map([now], invite_from_row)?.collect()
}

pub fn delete_pending_invite(conn: &Connection, invite_id: i64) -> rusqlite::Result<bool> {
    Ok(conn.execute("DELETE FROM invites WHERE id = ?1 AND used_by IS NULL", [invite_id])? > 0)
}

/// The others for the first account, once there is one.
pub fn delete_pending_admin_invites(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM invites WHERE grants_admin = 1 AND used_by IS NULL", [])?;
    Ok(())
}

fn invite_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<InviteRow> {
    Ok(InviteRow {
        id: row.get(0)?,
        grants_admin: row.get(1)?,
        created_at: row.get(2)?,
        expires_at: row.get(3)?,
        email: row.get(4)?,
    })
}

fn insert_user(
    conn: &Connection,
    email: &str,
    credentials: &NewCredentials<'_>,
    email_verified: bool,
    now: i64,
) -> Result<i64, SignupError> {
    let inserted = conn.execute(
        "INSERT INTO users (email, password_hash, created_at, kdf, kdf_iterations, public_key, wrapped_key,
                            email_verified_at)
         VALUES (?1, ?2, ?3, 'pbkdf2-sha256', ?4, ?5, ?6, ?7)",
        params![
            email,
            credentials.password_hash,
            now,
            credentials.iterations,
            credentials.public_key,
            credentials.wrapped_key,
            email_verified.then_some(now)
        ],
    );
    match inserted {
        Err(rusqlite::Error::SqliteFailure(failure, _))
            if failure.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Err(SignupError::EmailTaken)
        }
        other => {
            other?;
            Ok(conn.last_insert_rowid())
        }
    }
}

/// An account without an invite, which waits for what `waits` says.
pub fn join(
    conn: &Connection,
    email: &str,
    credentials: &NewCredentials<'_>,
    email_verified: bool,
    waits: Waits,
    note: Option<&str>,
    now: i64,
) -> Result<User, SignupError> {
    let tx = conn.unchecked_transaction()?;
    // First, or the answer would say whether the address has an account.
    if waits.approval {
        let asking: u32 = tx.query_row("SELECT COUNT(*) FROM users WHERE joining = 'ask'", [], |row| row.get(0))?;
        if asking >= MAX_ASKING {
            return Err(SignupError::Full);
        }
    }
    let id = insert_user(&tx, email, credentials, email_verified, now)?;
    let joining = match waits {
        Waits { approval: true, .. } => Some("ask"),
        Waits { confirm: true, .. } => Some("confirm"),
        _ => None,
    };
    tx.execute("UPDATE users SET joining = ?1, joining_note = ?2 WHERE id = ?3", params![joining, note, id])?;
    tx.commit()?;
    Ok(User { id, email: email.to_owned(), powers: Powers::default() })
}

/// From here on it's an account like any other: [`drop_unconfirmed`] must
/// never delete one that was used, whatever the settings say later.
fn in_for_good(conn: &Connection, user_id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE users SET joining = NULL WHERE id = ?1 AND joining = 'confirm'", [user_id])?;
    Ok(())
}

/// Whether somebody still has to approve the account, and whether its address
/// is confirmed.
pub fn joining(conn: &Connection, user_id: i64) -> rusqlite::Result<(bool, bool)> {
    let sql = "SELECT joining IS 'ask', email_verified_at IS NOT NULL FROM users WHERE id = ?1";
    conn.query_row(sql, [user_id], |row| Ok((row.get(0)?, row.get(1)?)))
}

pub struct AskingRow {
    pub id: i64,
    pub email: String,
    pub note: Option<String>,
    pub asked_at: i64,
    pub verified: bool,
}

/// Those who wait to be approved, the longest waiting first.
pub fn list_asking(conn: &Connection) -> rusqlite::Result<Vec<AskingRow>> {
    conn.prepare(
        "SELECT id, email, joining_note, created_at, email_verified_at IS NOT NULL
           FROM users WHERE joining = 'ask' ORDER BY created_at, id",
    )?
    .query_map([], |row| {
        Ok(AskingRow {
            id: row.get(0)?,
            email: row.get(1)?,
            note: row.get(2)?,
            asked_at: row.get(3)?,
            verified: row.get(4)?,
        })
    })?
    .collect()
}

/// Lets in someone who asked, or deletes the account. Their address, and
/// whether it was confirmed; None if they don't wait (any more).
pub fn answer_asking(conn: &Connection, user_id: i64, approve: bool) -> rusqlite::Result<Option<(String, bool)>> {
    let sql = if approve {
        "UPDATE users SET joining = NULL, joining_note = NULL WHERE id = ?1 AND joining = 'ask'
         RETURNING email, email_verified_at IS NOT NULL"
    } else {
        "DELETE FROM users WHERE id = ?1 AND joining = 'ask' RETURNING email, email_verified_at IS NOT NULL"
    };
    // To the end: a statement that isn't may not have changed anything yet.
    let rows: Vec<_> =
        conn.prepare(sql)?.query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(rows.into_iter().next())
}

/// Deletes the accounts asked for without an invite whose link ran out before
/// it was opened, so nobody keeps an address that isn't theirs.
pub fn drop_unconfirmed(conn: &Connection, now: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM users WHERE joining IS NOT NULL AND email_verified_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM email_verifications v WHERE v.user_id = users.id AND v.expires_at > ?1)",
        [now],
    )
}

/// Consumes an invite and creates its account in one transaction, so an
/// invite can never produce two accounts.
pub fn redeem_invite(
    conn: &Connection,
    token_hash: &[u8],
    email: &str,
    credentials: &NewCredentials<'_>,
    email_verified: bool,
    now: i64,
) -> Result<User, SignupError> {
    let tx = conn.unchecked_transaction()?;
    let invite = find_invite(&tx, token_hash, now)?.ok_or(SignupError::InvalidInvite)?;
    if invite.email.as_ref().is_some_and(|theirs| theirs != email) {
        return Err(SignupError::NotTheirs);
    }
    let user_id = insert_user(&tx, email, credentials, email_verified, now)?;
    if invite.grants_admin {
        relay_groups::give_everything(&tx, user_id)?;
    }
    tx.execute("UPDATE invites SET used_by = ?1, used_at = ?2 WHERE id = ?3", params![user_id, now, invite.id])?;
    if invite.grants_admin {
        delete_pending_admin_invites(&tx)?;
    }
    tx.commit()?;
    let powers = if invite.grants_admin { Powers::EVERYTHING } else { Powers::default() };
    Ok(User { id: user_id, email: email.to_owned(), powers })
}

pub fn purge_expired(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
    conn.execute("DELETE FROM invites WHERE used_by IS NULL AND expires_at <= ?1", [now])?;
    conn.execute("DELETE FROM enrollment_codes WHERE expires_at <= ?1", [now])?;
    conn.execute("DELETE FROM email_verifications WHERE expires_at <= ?1", [now])?;
    conn.execute("DELETE FROM trusted_devices WHERE expires_at <= ?1", [now])?;
    conn.execute("DELETE FROM sign_in_alerts WHERE at <= ?1", [now - sign_in_alerts::KEPT_SECONDS])?;
    conn.execute("UPDATE waiting_scripts SET sealed = x'' WHERE until <= ?1", [now])?;
    conn.execute("DELETE FROM waiting_scripts WHERE until <= ?1", [now - waiting_scripts::LISTED_AFTER])?;
    Ok(())
}

// ---- second factors, email verification, settings -------------------------

/// What a second factor is: an authenticator app or a passkey. Stored, and
/// sent to the dashboard and the audit log, as its snake_case name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactorKind {
    Totp,
    Passkey,
}

impl FactorKind {
    fn from_sql(text: &str) -> Self {
        if text == "passkey" { Self::Passkey } else { Self::Totp }
    }
}

pub struct FactorRow {
    pub id: i64,
    pub kind: FactorKind,
    pub label: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

/// A TOTP factor as needed to check a code against it.
pub struct TotpFactor {
    pub id: i64,
    pub secret: Vec<u8>,
}

pub fn list_factors(conn: &Connection, user_id: i64) -> rusqlite::Result<Vec<FactorRow>> {
    let mut statement = conn.prepare(
        "SELECT id, kind, label, created_at, last_used_at FROM mfa_factors
          WHERE user_id = ?1 ORDER BY created_at, id",
    )?;
    statement
        .query_map([user_id], |row| {
            Ok(FactorRow {
                id: row.get(0)?,
                kind: FactorKind::from_sql(&row.get::<_, String>(1)?),
                label: row.get(2)?,
                created_at: row.get(3)?,
                last_used_at: row.get(4)?,
            })
        })?
        .collect()
}

pub fn totp_factors(conn: &Connection, user_id: i64) -> rusqlite::Result<Vec<TotpFactor>> {
    let mut statement =
        conn.prepare("SELECT id, secret FROM mfa_factors WHERE user_id = ?1 AND kind = 'totp'")?;
    statement
        .query_map([user_id], |row| Ok(TotpFactor { id: row.get(0)?, secret: row.get(1)? }))?
        .collect()
}

/// Moves the factor's counter up to `counter`, only if that's past the last
/// one accepted: false means the code was already used.
pub fn use_totp_counter(conn: &Connection, factor_id: i64, counter: i64, now: i64) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        "UPDATE mfa_factors SET last_counter = ?1, last_used_at = ?2 WHERE id = ?3 AND last_counter < ?1",
        params![counter, now, factor_id],
    )?;
    Ok(changed > 0)
}

/// A TOTP factor to add, its seed already sealed.
pub struct NewTotp<'a> {
    pub label: &'a str,
    pub secret: &'a [u8],
    /// The time step of the code that confirmed it, so that code can't be
    /// used again.
    pub counter: i64,
}

/// Adds a factor and ends every other session the user has, in one step.
/// With `recovery_hashes`, the account also gets that fresh set of codes.
pub fn add_totp_factor(
    conn: &Connection,
    user_id: i64,
    factor: &NewTotp<'_>,
    recovery_hashes: &[Vec<u8>],
    keep_session: i64,
    now: i64,
) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO mfa_factors (user_id, kind, label, secret, last_counter, created_at, last_used_at)
         VALUES (?1, 'totp', ?2, ?3, ?4, ?5, ?5)",
        params![user_id, factor.label, factor.secret, factor.counter, now],
    )?;
    if !recovery_hashes.is_empty() {
        replace_recovery_codes(&tx, user_id, recovery_hashes)?;
    }
    delete_other_sessions(&tx, user_id, keep_session)?;
    forget_devices(&tx, user_id)?;
    tx.commit()
}

/// A passkey as stored.
pub struct StoredPasskey {
    pub id: i64,
    pub credential_id: Vec<u8>,
    /// Its public key and flags, JSON (crate::passkeys).
    pub credential: String,
    /// The last sign counter seen.
    pub counter: i64,
    /// JSON array.
    pub transports: Option<String>,
}

const PASSKEY_COLUMNS: &str = "id, credential_id, credential, last_counter, transports";

fn passkey_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredPasskey> {
    Ok(StoredPasskey {
        id: row.get(0)?,
        credential_id: row.get(1)?,
        credential: row.get(2)?,
        counter: row.get(3)?,
        transports: row.get(4)?,
    })
}

/// Every passkey of the account, to ask for any of them.
pub fn passkeys(conn: &Connection, user_id: i64) -> rusqlite::Result<Vec<StoredPasskey>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {PASSKEY_COLUMNS} FROM mfa_factors WHERE user_id = ?1 AND kind = 'passkey' ORDER BY id"
    ))?;
    statement.query_map([user_id], passkey_from)?.collect()
}

/// The account's passkey with this credential id; None if it's another
/// account's, or no one's.
pub fn passkey(conn: &Connection, user_id: i64, credential_id: &[u8]) -> rusqlite::Result<Option<StoredPasskey>> {
    conn.query_row(
        &format!(
            "SELECT {PASSKEY_COLUMNS} FROM mfa_factors
              WHERE user_id = ?1 AND kind = 'passkey' AND credential_id = ?2"
        ),
        params![user_id, credential_id],
        passkey_from,
    )
    .optional()
}

/// How many passkeys are registered, across every account.
pub fn count_passkeys(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM mfa_factors WHERE kind = 'passkey'", [], |row| row.get(0))
}

/// Records a passkey's use: the sign counter it gave, and when.
pub fn use_passkey(conn: &Connection, factor_id: i64, counter: i64, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE mfa_factors SET last_counter = MAX(last_counter, ?1), last_used_at = ?2 WHERE id = ?3",
        params![counter, now, factor_id],
    )?;
    Ok(())
}

/// A passkey to add, as the registration produced it.
pub struct NewPasskey<'a> {
    pub label: &'a str,
    pub credential_id: &'a [u8],
    pub credential: &'a str,
    pub counter: i64,
    /// JSON array.
    pub transports: Option<&'a str>,
}

/// Adds a passkey and ends every other session the user has, in one step,
/// like [`add_totp_factor`]. False when the credential is already
/// registered, to this account or another.
pub fn add_passkey_factor(
    conn: &Connection,
    user_id: i64,
    passkey: &NewPasskey<'_>,
    recovery_hashes: &[Vec<u8>],
    keep_session: i64,
    now: i64,
) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let inserted = tx.execute(
        "INSERT INTO mfa_factors
                (user_id, kind, label, credential_id, credential, last_counter, transports, created_at, last_used_at)
         VALUES (?1, 'passkey', ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        params![
            user_id,
            passkey.label,
            passkey.credential_id,
            passkey.credential,
            passkey.counter,
            passkey.transports,
            now
        ],
    );
    match inserted {
        Err(rusqlite::Error::SqliteFailure(failure, _))
            if failure.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            return Ok(false);
        }
        other => {
            other?;
        }
    }
    if !recovery_hashes.is_empty() {
        replace_recovery_codes(&tx, user_id, recovery_hashes)?;
    }
    delete_other_sessions(&tx, user_id, keep_session)?;
    forget_devices(&tx, user_id)?;
    tx.commit()?;
    Ok(true)
}

/// The account's WebAuthn user handle; `fresh` becomes it the first time.
pub fn webauthn_handle(conn: &Connection, user_id: i64, fresh: [u8; 16]) -> rusqlite::Result<[u8; 16]> {
    conn.execute(
        "UPDATE users SET webauthn_handle = ?1 WHERE id = ?2 AND webauthn_handle IS NULL",
        params![fresh.as_slice(), user_id],
    )?;
    let handle: Vec<u8> =
        conn.query_row("SELECT webauthn_handle FROM users WHERE id = ?1", [user_id], |row| row.get(0))?;
    handle.try_into().map_err(|_| {
        rusqlite::Error::InvalidColumnType(0, "webauthn_handle".into(), rusqlite::types::Type::Blob)
    })
}

/// Removes one of the user's factors and ends their other sessions. The
/// last factor takes the recovery codes with it. Returns false if there's
/// no such factor.
pub fn delete_factor(conn: &Connection, user_id: i64, factor_id: i64, keep_session: i64) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let deleted = tx.execute("DELETE FROM mfa_factors WHERE id = ?1 AND user_id = ?2", params![factor_id, user_id])?;
    if deleted == 0 {
        return Ok(false);
    }
    let remaining: i64 =
        tx.query_row("SELECT COUNT(*) FROM mfa_factors WHERE user_id = ?1", [user_id], |row| row.get(0))?;
    if remaining == 0 {
        tx.execute("DELETE FROM recovery_codes WHERE user_id = ?1", [user_id])?;
    }
    delete_other_sessions(&tx, user_id, keep_session)?;
    forget_devices(&tx, user_id)?;
    tx.commit()?;
    Ok(true)
}

/// The admin's rescue for a lost phone: every factor and recovery code
/// gone, and every session ended.
pub fn reset_mfa(conn: &Connection, user_id: i64) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM mfa_factors WHERE user_id = ?1", [user_id])?;
    tx.execute("DELETE FROM recovery_codes WHERE user_id = ?1", [user_id])?;
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?;
    forget_devices(&tx, user_id)?;
    tx.commit()
}

pub fn user_email(conn: &Connection, user_id: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT email FROM users WHERE id = ?1", [user_id], |row| row.get(0)).optional()
}

pub fn replace_recovery_codes(conn: &Connection, user_id: i64, hashes: &[Vec<u8>]) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM recovery_codes WHERE user_id = ?1", [user_id])?;
    let mut insert = conn.prepare("INSERT INTO recovery_codes (user_id, code_hash) VALUES (?1, ?2)")?;
    for hash in hashes {
        insert.execute(params![user_id, hash])?;
    }
    Ok(())
}

/// Spends an unused recovery code: false if it isn't one, or was used.
pub fn use_recovery_code(conn: &Connection, user_id: i64, code_hash: &[u8], now: i64) -> rusqlite::Result<bool> {
    let changed = conn.execute(
        "UPDATE recovery_codes SET used_at = ?1
          WHERE id = (SELECT id FROM recovery_codes
                       WHERE user_id = ?2 AND code_hash = ?3 AND used_at IS NULL LIMIT 1)",
        params![now, user_id, code_hash],
    )?;
    Ok(changed > 0)
}

pub fn unused_recovery_codes(conn: &Connection, user_id: i64) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM recovery_codes WHERE user_id = ?1 AND used_at IS NULL", [user_id], |row| {
        row.get(0)
    })
}

/// Replaces any verification link the user had with this one.
pub fn create_email_verification(
    conn: &Connection,
    user_id: i64,
    token_hash: &[u8],
    now: i64,
    expires_at: i64,
) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM email_verifications WHERE user_id = ?1", [user_id])?;
    tx.execute(
        "INSERT INTO email_verifications (token_hash, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![token_hash, user_id, now, expires_at],
    )?;
    tx.commit()
}

/// Marks the link's account verified and spends the link. Returns the
/// account, or None for an unknown or expired link.
pub fn redeem_email_verification(conn: &Connection, token_hash: &[u8], now: i64) -> rusqlite::Result<Option<i64>> {
    let tx = conn.unchecked_transaction()?;
    let user_id: Option<i64> = tx
        .query_row(
            "SELECT user_id FROM email_verifications WHERE token_hash = ?1 AND expires_at > ?2",
            params![token_hash, now],
            |row| row.get(0),
        )
        .optional()?;
    let Some(user_id) = user_id else { return Ok(None) };
    tx.execute(
        "UPDATE users SET email_verified_at = ?1 WHERE id = ?2 AND email_verified_at IS NULL",
        params![now, user_id],
    )?;
    in_for_good(&tx, user_id)?;
    tx.execute("DELETE FROM email_verifications WHERE user_id = ?1", [user_id])?;
    tx.commit()?;
    Ok(Some(user_id))
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

// ---- trusted devices ------------------------------------------------------

/// Shortens browsers already trusted to match; a longer time is only for
/// new ones.
pub fn shorten_trusted_devices(tx: &Connection, days: i64, now: i64) -> rusqlite::Result<()> {
    tx.execute("UPDATE trusted_devices SET expires_at = MIN(expires_at, created_at + ?1)", [days * 24 * 3600])?;
    tx.execute("DELETE FROM trusted_devices WHERE expires_at <= ?1", [now])?;
    Ok(())
}

/// Trusts a browser from now on, in place of what it held before
/// (`replaces`), for that many days. Its id and when that ends, or None when
/// that's turned off.
/// Past the limit, the one used longest ago is forgotten.
pub fn trust_device(
    conn: &Connection,
    user_id: i64,
    token_hash: &[u8],
    replaces: Option<&[u8]>,
    origin: &SessionOrigin,
    days: i64,
    now: i64,
) -> rusqlite::Result<Option<(i64, i64)>> {
    if days == 0 {
        return Ok(None);
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM trusted_devices WHERE token_hash = ?1", [replaces])?;
    let expires_at = now + days * 24 * 3600;
    tx.execute(
        "INSERT INTO trusted_devices (user_id, token_hash, user_agent, ip, created_at, last_used_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
        params![user_id, token_hash, origin.user_agent, origin.ip, now, expires_at],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "DELETE FROM trusted_devices WHERE id IN (
             SELECT id FROM trusted_devices WHERE user_id = ?1
              ORDER BY last_used_at DESC, id DESC LIMIT -1 OFFSET ?2)",
        params![user_id, trusted_devices::MAX_DEVICES],
    )?;
    tx.commit()?;
    Ok(Some((id, expires_at)))
}

/// The browser holding this token, if `user_id` still trusts it, noting
/// where it's used from.
pub fn use_trusted_device(
    conn: &Connection,
    user_id: i64,
    token_hash: &[u8],
    origin: &SessionOrigin,
    now: i64,
) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "UPDATE trusted_devices SET last_used_at = ?1, user_agent = ?2, ip = ?3
          WHERE token_hash = ?4 AND user_id = ?5 AND expires_at > ?1 RETURNING id",
        params![now, origin.user_agent, origin.ip, token_hash, user_id],
        |row| row.get(0),
    )
    .optional()
}

/// Notes the trusted browser a session was started from.
pub fn set_session_device(conn: &Connection, token_hash: &[u8], device_id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE sessions SET device_id = ?1 WHERE token_hash = ?2", params![device_id, token_hash])?;
    Ok(())
}

/// The account's trusted browsers, last used first, as seen by a session.
pub fn list_trusted_devices(
    conn: &Connection,
    user_id: i64,
    session_id: i64,
    now: i64,
) -> rusqlite::Result<Vec<DeviceView>> {
    let mut statement = conn.prepare(
        "SELECT id, user_agent, ip, created_at, last_used_at, expires_at,
                id IS (SELECT device_id FROM sessions WHERE id = ?2)
           FROM trusted_devices WHERE user_id = ?1 AND expires_at > ?3
          ORDER BY last_used_at DESC, id DESC",
    )?;
    statement
        .query_map(params![user_id, session_id, now], |row| {
            Ok(DeviceView {
                id: row.get(0)?,
                user_agent: row.get(1)?,
                ip: row.get(2)?,
                created_at: row.get(3)?,
                last_used_at: row.get(4)?,
                expires_at: row.get(5)?,
                current: row.get(6)?,
            })
        })?
        .collect()
}

/// Stops trusting one browser: where it was last used from, or None if
/// `user_id` has no such one.
pub fn forget_device(conn: &Connection, user_id: i64, device_id: i64) -> rusqlite::Result<Option<SessionOrigin>> {
    conn.query_row(
        "DELETE FROM trusted_devices WHERE id = ?1 AND user_id = ?2 RETURNING user_agent, ip",
        [device_id, user_id],
        |row| Ok(SessionOrigin { user_agent: row.get(0)?, ip: row.get(1)? }),
    )
    .optional()
}

/// Stops trusting every browser of the account; how many there were.
pub fn forget_devices(conn: &Connection, user_id: i64) -> rusqlite::Result<usize> {
    conn.execute("DELETE FROM trusted_devices WHERE user_id = ?1", [user_id])
}

/// Stops trusting every browser but the one `session_id` is on.
fn forget_other_devices(conn: &Connection, user_id: i64, session_id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM trusted_devices
          WHERE user_id = ?1 AND id IS NOT (SELECT device_id FROM sessions WHERE id = ?2)",
        [user_id, session_id],
    )?;
    Ok(())
}

// ---- machines -------------------------------------------------------------

/// What a user may do with a machine. Not a ladder: dev can do things view
/// can't (a shell, files) without control's video and input, so access is
/// A statement and someone's signature over it (see crate::e2e).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub statement: String,
    pub signature: Vec<u8>,
}

fn signed_from(statement: Option<String>, signature: Option<Vec<u8>>) -> Option<Signed> {
    Some(Signed { statement: statement?, signature: signature? })
}

/// A machine as one particular user sees it.
#[derive(Debug, Clone)]
pub struct MachineRow {
    pub public_id: String,
    pub owner_id: i64,
    pub owner_email: String,
    pub name: String,
    pub hostname: String,
    pub last_seen_at: Option<i64>,
    /// "tpm" or "software"; None for a machine that must be re-enrolled.
    pub key_storage: Option<String>,
    /// What they may do. None for whoever enrolled it, until they've put it in
    /// their fleet.
    pub access: Option<Access>,
    /// The machine's key; None for a machine that must be re-enrolled.
    pub public_key: Option<Vec<u8>>,
    /// Until it's in the fleet, for whoever enrolled it: which code the machine
    /// used and the key binding it answered with, for their device to check.
    pub enroll_code_hash: Option<Vec<u8>>,
    pub enroll_binding: Option<Vec<u8>>,
    /// The top fleet that code was for.
    pub enroll_fleet: Option<String>,
    /// What the machine has, as it said when it last connected
    /// ([`crate::protocol::feature`]), space-separated; None for everything.
    pub features: Option<String>,
    /// This user's own, in their order.
    pub tags: Vec<String>,
}

impl MachineRow {
    pub fn has(&self, feature: &str) -> bool {
        self.features.as_ref().is_none_or(|features| features.split(' ').any(|had| had == feature))
    }

    pub fn is_owner(&self) -> bool {
        self.access.as_ref().is_some_and(|access| access.owner)
    }

    /// Whether they may, by any of what `asks` looks at.
    pub fn may(&self, asks: impl Fn(&Permissions) -> bool) -> bool {
        self.access.as_ref().is_some_and(|access| asks(&access.permissions))
    }

    pub fn has_permission(&self, name: &str) -> bool {
        self.may(|permissions| permissions.has(name))
    }

    /// Its screen, which it has.
    pub fn may_watch(&self) -> bool {
        self.has_permission(may::WATCH) && self.has(crate::protocol::feature::SCREEN)
    }

    /// One visit, and it's over.
    pub fn is_once(&self) -> bool {
        self.access.as_ref().is_some_and(|access| access.once)
    }

    /// Scripts can wait for it: that takes access that lasts.
    pub fn may_leave_scripts(&self) -> bool {
        !self.is_once() && self.may(|may| may.has(may::SCRIPTS_WAIT) && may.has_as_any(may::SCRIPTS))
    }
}

/// The machine behind an authenticated device connection.
#[derive(Debug, Clone)]
pub struct MachineAuth {
    pub public_id: String,
    pub owner_id: i64,
}

/// What a connecting machine must prove it holds the private half of.
pub struct MachineKey {
    pub owner_id: i64,
    pub public_key: Vec<u8>,
}

pub fn create_enrollment_code(
    conn: &Connection,
    code_hash: &[u8],
    owner_id: i64,
    (fleet, fleet_binding): (&str, &[u8]),
    now: i64,
    expires_at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO enrollment_codes (code_hash, owner_id, fleet_id, fleet_binding, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![code_hash, owner_id, fleet, fleet_binding, now, expires_at],
    )?;
    Ok(())
}

/// Who a usable enrollment code enrolls a machine for, and what the machine
/// needs to pin them.
#[derive(Debug, Clone)]
pub struct EnrollmentOwner {
    pub owner_id: i64,
    pub fleet: String,
    /// None for one that came with an enrolment key.
    pub fleet_binding: Option<Vec<u8>>,
}

/// The owner of a usable enrollment code: unknown, used, expired codes and
/// disabled owners give None. Doesn't consume it.
pub fn enrollment_code_owner(
    conn: &Connection,
    code_hash: &[u8],
    now: i64,
) -> rusqlite::Result<Option<EnrollmentOwner>> {
    conn.query_row(
        "SELECT c.owner_id, c.fleet_id, c.fleet_binding FROM enrollment_codes c JOIN users u ON u.id = c.owner_id
          WHERE c.code_hash = ?1 AND c.expires_at > ?2 AND u.disabled = 0",
        params![code_hash, now],
        |row| Ok(EnrollmentOwner { owner_id: row.get(0)?, fleet: row.get(1)?, fleet_binding: row.get(2)? }),
    )
    .optional()
}

/// How many machines are in the fleets of whoever has this key (base64), and
/// in `with` as if it were theirs: also those that no list has yet.
pub fn machines_owned(conn: &Connection, key: &str, with: &str) -> rusqlite::Result<u32> {
    let sql = "SELECT COUNT(*) FROM machines m JOIN fleets f ON f.id = m.fleet_id WHERE f.owner_key = ?1 OR f.id = ?2";
    conn.query_row(sql, [key, with], |row| row.get(0))
}

/// Whose fleet it is, and how many machines are in all of theirs.
pub fn fleet_size(conn: &Connection, fleet: &str) -> rusqlite::Result<Option<(i64, u32)>> {
    let find = "SELECT owner_key FROM fleets WHERE id = ?1";
    let Some(key) = conn.query_row(find, [fleet], |row| row.get::<_, String>(0)).optional()? else { return Ok(None) };
    let machines = machines_owned(conn, &key, fleet)?;
    let owner = conn
        .query_row("SELECT id FROM users WHERE public_key = ?1", [BASE64.decode(key).unwrap_or_default()], |row| row.get(0))
        .optional()?;
    Ok(owner.map(|owner| (owner, machines)))
}

/// All that's in a fleet is this account's (their key, base64) from now on, and
/// nobody adds machines with codes from before.
pub fn hand_over(conn: &Connection, fleet: &str, owner: &str) -> rusqlite::Result<()> {
    let owner = BASE64.decode(owner).unwrap_or_default();
    conn.execute(
        "UPDATE machines SET owner_id = COALESCE((SELECT id FROM users WHERE public_key = ?2), owner_id) WHERE fleet_id = ?1",
        params![fleet, owner],
    )?;
    conn.execute("DELETE FROM enrollment_codes WHERE fleet_id = ?1", [fleet])?;
    Ok(())
}

pub struct NewMachine<'a> {
    /// The code it came with, and its key MACed with that. None if it's in its
    /// fleet's list by itself.
    pub code_hash: Option<&'a [u8]>,
    pub binding: Option<&'a [u8]>,
    pub public_id: &'a str,
    pub hostname: &'a str,
    pub public_key: &'a [u8],
    pub key_storage: &'a str,
    pub features: Option<&'a str>,
}

/// Consumes an enrollment code and registers the machine under the code's
/// owner, in one transaction, so a code can only ever enroll one machine.
/// None if the code is no longer usable.
pub fn enroll_machine(
    conn: &Connection,
    machine: &NewMachine<'_>,
    now: i64,
) -> rusqlite::Result<Option<(MachineAuth, EnrollmentOwner)>> {
    let tx = conn.unchecked_transaction()?;
    let Some(code_hash) = machine.code_hash else { return Ok(None) };
    let Some(owner) = enrollment_code_owner(&tx, code_hash, now)? else { return Ok(None) };
    tx.execute("DELETE FROM enrollment_codes WHERE code_hash = ?1", [code_hash])?;
    insert_machine(&tx, machine, owner.owner_id, &owner.fleet, now)?;
    tx.commit()?;
    Ok(Some((MachineAuth { public_id: machine.public_id.to_owned(), owner_id: owner.owner_id }, owner)))
}

/// Of this account, in this top fleet.
pub fn insert_machine(
    conn: &Connection,
    machine: &NewMachine<'_>,
    owner_id: i64,
    fleet: &str,
    now: i64,
) -> rusqlite::Result<()> {
    let fingerprint = crate::auth::token_hash_bytes(machine.public_key);
    conn.execute(
        "INSERT INTO machines
             (public_id, owner_id, name, hostname, key_fingerprint, public_key, key_storage, created_at, last_seen_at,
              enroll_code_hash, enroll_binding, features, fleet_id)
         VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9, ?10, ?11)",
        params![
            machine.public_id,
            owner_id,
            machine.hostname,
            fingerprint,
            machine.public_key,
            machine.key_storage,
            now,
            machine.code_hash,
            machine.binding,
            machine.features,
            fleet
        ],
    )?;
    Ok(())
}

/// The machines of a fleet that its list now has, or hasn't any more: what
/// they were checked with isn't needed again, or they're gone. Gives back
/// those that are, with their names. From here on they're the fleet's owner's
/// (their key, base64), whoever enrolled them.
pub fn follow_fleet(
    conn: &Connection,
    fleet: &str,
    owner: &str,
    listed: impl Fn(&str) -> bool,
) -> rusqlite::Result<Vec<(String, String)>> {
    let tx = conn.unchecked_transaction()?;
    let owner = BASE64.decode(owner).unwrap_or_default();
    let machines: Vec<(String, String, bool)> = tx
        .prepare("SELECT public_id, name, enroll_code_hash IS NULL FROM machines WHERE fleet_id = ?1")?
        .query_map([fleet], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut gone = Vec::new();
    for (id, name, was_listed) in machines {
        if listed(&id) && !was_listed {
            tx.execute(
                "UPDATE machines SET enroll_code_hash = NULL, enroll_binding = NULL,
                        owner_id = COALESCE((SELECT id FROM users WHERE public_key = ?2), owner_id)
                  WHERE public_id = ?1",
                params![id, owner],
            )?;
        } else if was_listed && !listed(&id) {
            tx.execute("DELETE FROM machines WHERE public_id = ?1", [&id])?;
            gone.push((id, name));
        }
    }
    tx.commit()?;
    Ok(gone)
}

/// The accounts with these keys (base64) that aren't disabled.
pub fn users_with_keys<'a>(
    conn: &Connection,
    keys: impl IntoIterator<Item = &'a str>,
) -> rusqlite::Result<HashMap<String, i64>> {
    let mut find = conn.prepare_cached("SELECT id FROM users WHERE public_key = ?1 AND disabled = 0")?;
    let mut users = HashMap::new();
    for key in keys {
        let Ok(bytes) = BASE64.decode(key) else { continue };
        if let Some(id) = find.query_row([bytes], |row| row.get(0)).optional()? {
            users.insert(key.to_owned(), id);
        }
    }
    Ok(users)
}

/// The public key a machine must prove it holds. None if the machine is
/// unknown, its owner is disabled, or it was enrolled before keys existed.
pub fn machine_key(conn: &Connection, public_id: &str) -> rusqlite::Result<Option<MachineKey>> {
    conn.query_row(
        "SELECT m.owner_id, m.public_key FROM machines m JOIN users u ON u.id = m.owner_id
          WHERE m.public_id = ?1 AND u.disabled = 0 AND m.public_key IS NOT NULL",
        [public_id],
        |row| Ok(MachineKey { owner_id: row.get(0)?, public_key: row.get(1)? }),
    )
    .optional()
}

/// Records a successful connection: current hostname and features, and seen
/// now.
pub fn record_connect(
    conn: &Connection,
    public_id: &str,
    hostname: &str,
    features: Option<&str>,
    now: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE machines SET hostname = ?1, features = ?2, last_seen_at = ?3 WHERE public_id = ?4",
        params![hostname, features, now, public_id],
    )?;
    Ok(())
}

pub fn touch_machine(conn: &Connection, public_id: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE machines SET last_seen_at = ?1 WHERE public_id = ?2", params![now, public_id])?;
    Ok(())
}

/// Every machine the user has any access to at `now`, by name, and those they
/// enrolled that aren't in their fleet yet. Machines of a disabled owner are
/// left out.
pub fn accessible_machines(
    conn: &Connection,
    fleets: &Fleets,
    user_id: i64,
    now: i64,
) -> rusqlite::Result<Vec<MachineRow>> {
    let key: Option<Vec<u8>> = conn
        .query_row("SELECT public_key FROM users WHERE id = ?1", [user_id], |row| row.get(0))
        .optional()?
        .flatten();
    let Some(key) = key else { return Ok(Vec::new()) };
    let mut machines = Vec::new();
    for fleet in fleets.of(conn, &BASE64.encode(key))? {
        // Only those enrolled in that fleet, with the key it says they have:
        // anyone can put anything in a list of their own.
        let mut find = conn.prepare_cached(
            "SELECT m.public_id, m.owner_id, o.email, m.name, m.hostname, m.last_seen_at, m.key_storage, m.public_key,
                    m.enroll_code_hash, m.enroll_binding, m.features, t.tags
               FROM machines m JOIN users o ON o.id = m.owner_id
               LEFT JOIN machine_tags t ON t.machine_id = m.id AND t.user_id = ?2
              WHERE m.fleet_id = ?1 AND (o.disabled = 0 OR o.id = ?2)",
        )?;
        let mut rows = find.query(params![fleet.id(), user_id])?;
        while let Some(row) = rows.next()? {
            let (public_id, owner_id): (String, i64) = (row.get(0)?, row.get(1)?);
            let public_key: Option<Vec<u8>> = row.get(7)?;
            let access = public_key.as_ref().and_then(|key| fleet.access(&public_id, &BASE64.encode(key), now));
            let is_new = access.is_none() && owner_id == user_id && !fleet.has(&public_id);
            if access.is_none() && !is_new {
                continue;
            }
            machines.push(MachineRow {
                public_id,
                owner_id,
                owner_email: row.get(2)?,
                name: row.get(3)?,
                hostname: row.get(4)?,
                last_seen_at: row.get(5)?,
                key_storage: row.get(6)?,
                access,
                public_key,
                enroll_code_hash: if is_new { row.get(8)? } else { None },
                enroll_binding: if is_new { row.get(9)? } else { None },
                enroll_fleet: is_new.then(|| fleet.id().to_owned()),
                features: row.get(10)?,
                tags: row
                    .get::<_, Option<String>>(11)?
                    .and_then(|tags| serde_json::from_str(&tags).ok())
                    .unwrap_or_default(),
            });
        }
    }
    machines.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(machines)
}

/// One machine as `user_id` sees it at `now`, if they have any access to it.
pub fn machine_for_user(
    conn: &Connection,
    fleets: &Fleets,
    public_id: &str,
    user_id: i64,
    now: i64,
) -> rusqlite::Result<Option<MachineRow>> {
    Ok(accessible_machines(conn, fleets, user_id, now)?.into_iter().find(|machine| machine.public_id == public_id))
}

pub fn rename_machine(conn: &Connection, public_id: &str, name: &str) -> rusqlite::Result<()> {
    conn.execute("UPDATE machines SET name = ?1 WHERE public_id = ?2", params![name, public_id])?;
    Ok(())
}

/// Sets what `user_id` tagged a machine with. False if they have no access to
/// it at `now`.
pub fn set_tags(
    conn: &Connection,
    fleets: &Fleets,
    public_id: &str,
    user_id: i64,
    tags: &[String],
    now: i64,
) -> rusqlite::Result<bool> {
    if machine_for_user(conn, fleets, public_id, user_id, now)?.is_none() {
        return Ok(false);
    }
    if tags.is_empty() {
        conn.execute(
            "DELETE FROM machine_tags
              WHERE user_id = ?1 AND machine_id = (SELECT id FROM machines WHERE public_id = ?2)",
            params![user_id, public_id],
        )?;
    } else {
        conn.execute(
            "INSERT INTO machine_tags (user_id, machine_id, tags) SELECT ?1, id, ?3 FROM machines WHERE public_id = ?2
             ON CONFLICT (user_id, machine_id) DO UPDATE SET tags = excluded.tags",
            params![user_id, public_id, serde_json::json!(tags).to_string()],
        )?;
    }
    Ok(true)
}

pub fn saved_scripts(conn: &Connection, user_id: i64) -> rusqlite::Result<Vec<saved_scripts::Row>> {
    conn.prepare("SELECT id, version, sealed FROM saved_scripts WHERE user_id = ?1")?
        .query_map([user_id], |row| {
            Ok(saved_scripts::Row { id: row.get(0)?, version: row.get(1)?, sealed: row.get(2)? })
        })?
        .collect()
}

/// `replaces` is the version it was made from, or None for a new one.
pub fn save_script(
    conn: &Connection,
    user_id: i64,
    id: &str,
    sealed: &[u8],
    replaces: Option<i64>,
    now: i64,
) -> rusqlite::Result<Saved> {
    let tx = conn.unchecked_transaction()?;
    let version: Option<i64> = tx
        .query_row("SELECT version FROM saved_scripts WHERE user_id = ?1 AND id = ?2", params![user_id, id], |row| {
            row.get(0)
        })
        .optional()?;
    if version != replaces {
        return Ok(Saved::Changed);
    }
    let next = version.unwrap_or(0) + 1;
    tx.execute(
        "INSERT INTO saved_scripts (user_id, id, version, sealed, at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (user_id, id) DO UPDATE SET version = excluded.version, sealed = excluded.sealed, at = excluded.at",
        params![user_id, id, next, sealed, now],
    )?;
    let (count, bytes): (i64, i64) = tx.query_row(
        "SELECT COUNT(*), SUM(LENGTH(sealed)) FROM saved_scripts WHERE user_id = ?1",
        [user_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if count > saved_scripts::MAX_SCRIPTS || bytes > saved_scripts::MAX_BYTES {
        return Ok(Saved::Full); // and it's undone
    }
    tx.commit()?;
    Ok(Saved::Done(next))
}

pub fn remove_saved_script(conn: &Connection, user_id: i64, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM saved_scripts WHERE user_id = ?1 AND id = ?2", params![user_id, id])?;
    Ok(())
}

/// Keeps a copy of how a script went for the account with this identity key,
/// and lets go of the oldest it has no more room for, though never of the
/// last. False if that account
/// has no access to the machine (any more).
pub fn keep_script_result(
    conn: &Connection,
    fleets: &Fleets,
    machine: &str,
    public_key: &[u8],
    copy: &script_results::Copy,
    most_bytes: i64,
    now: i64,
) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let users: Vec<i64> = tx
        .prepare("SELECT id FROM users WHERE public_key = ?1 AND disabled = 0")?
        .query_map([public_key], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut allowed = None;
    for user in users {
        if machine_for_user(&tx, fleets, machine, user, now)?.is_some() {
            allowed = Some(user);
        }
    }
    let Some(user_id) = allowed else { return Ok(false) };
    let machine_id: i64 = tx.query_row("SELECT id FROM machines WHERE public_id = ?1", [machine], |row| row.get(0))?;
    tx.execute(
        "INSERT INTO script_results (user_id, machine_id, run, key, about, output) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (user_id, machine_id, run)
         DO UPDATE SET key = excluded.key, about = excluded.about, output = excluded.output",
        params![user_id, machine_id, copy.run, copy.key, copy.about, copy.output],
    )?;
    let trim = |machine: Option<i64>, count: i64, bytes: i64| {
        tx.execute(
            "DELETE FROM script_results WHERE seq IN (
                 SELECT seq FROM (
                     SELECT seq, ROW_NUMBER() OVER newest AS count,
                            SUM(LENGTH(key) + LENGTH(about) + LENGTH(output)) OVER newest AS bytes
                       FROM script_results
                      WHERE user_id = ?1 AND (?2 IS NULL OR machine_id = ?2)
                     WINDOW newest AS (ORDER BY seq DESC))
                  WHERE count > ?3 OR (bytes > ?4 AND count > 1))",
            params![user_id, machine, count, bytes],
        )
    };
    trim(Some(machine_id), script_results::MOST_OF_A_MACHINE, most_bytes / script_results::SHARE_OF_A_MACHINE)?;
    trim(None, script_results::MOST, most_bytes)?;
    tx.commit()?;
    Ok(true)
}

/// Those from machines the account still has access to, the newest first.
pub fn script_results(conn: &Connection, fleets: &Fleets, user_id: i64, now: i64) -> rusqlite::Result<Vec<script_results::Row>> {
    let mine: HashSet<String> =
        accessible_machines(conn, fleets, user_id, now)?.into_iter().map(|machine| machine.public_id).collect();
    let mut rows: Vec<script_results::Row> = conn
        .prepare(
            "SELECT m.public_id, r.run, r.key, r.about, LENGTH(r.output)
               FROM script_results r JOIN machines m ON m.id = r.machine_id
              WHERE r.user_id = ?1 ORDER BY r.seq DESC",
        )?
        .query_map([user_id], |row| {
            Ok(script_results::Row {
                machine: row.get(0)?,
                run: row.get(1)?,
                key: row.get(2)?,
                about: row.get(3)?,
                size: row.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    rows.retain(|row| mine.contains(&row.machine));
    Ok(rows)
}

pub fn script_result_output(
    conn: &Connection,
    fleets: &Fleets,
    user_id: i64,
    machine: &str,
    run: &str,
    now: i64,
) -> rusqlite::Result<Option<Vec<u8>>> {
    if machine_for_user(conn, fleets, machine, user_id, now)?.is_none() {
        return Ok(None);
    }
    conn.query_row(
        "SELECT r.output FROM script_results r JOIN machines m ON m.id = r.machine_id
          WHERE r.user_id = ?1 AND m.public_id = ?2 AND r.run = ?3",
        params![user_id, machine, run],
        |row| row.get(0),
    )
    .optional()
}

/// From every machine it ran on.
pub fn remove_script_results(conn: &Connection, user_id: i64, run: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM script_results WHERE user_id = ?1 AND run = ?2", params![user_id, run])?;
    Ok(())
}

/// Where the machine wants scripts left for it.
pub fn set_mailbox(conn: &Connection, machine: &str, signed: &Signed) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE machines SET mailbox_statement = ?1, mailbox_signature = ?2 WHERE public_id = ?3",
        params![signed.statement, signed.signature, machine],
    )?;
    Ok(())
}

/// Those of the machines this account may leave scripts for.
pub fn mailboxes(
    conn: &Connection,
    fleets: &Fleets,
    user_id: i64,
    now: i64,
) -> rusqlite::Result<Vec<(String, Signed)>> {
    let mut mailbox =
        conn.prepare("SELECT mailbox_statement, mailbox_signature FROM machines WHERE public_id = ?1")?;
    let mut all = Vec::new();
    for machine in accessible_machines(conn, fleets, user_id, now)? {
        if !machine.may_leave_scripts() {
            continue;
        }
        let signed = mailbox.query_row([&machine.public_id], |row| Ok(signed_from(row.get(0)?, row.get(1)?)))?;
        all.extend(signed.map(|signed| (machine.public_id, signed)));
    }
    Ok(all)
}

/// Keeps one for a machine. False if as many as may wait there already.
pub fn leave_script(
    conn: &Connection,
    user_id: i64,
    machine: &str,
    waiting: &waiting_scripts::Waiting,
    now: i64,
) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let machine_id: i64 = tx.query_row("SELECT id FROM machines WHERE public_id = ?1", [machine], |row| row.get(0))?;
    let others: i64 = tx.query_row(
        "SELECT COUNT(*) FROM waiting_scripts
          WHERE user_id = ?1 AND machine_id = ?2 AND run != ?3 AND problem IS NULL AND until > ?4",
        params![user_id, machine_id, waiting.run, now],
        |row| row.get(0),
    )?;
    if others >= waiting_scripts::MOST_FOR_A_MACHINE {
        return Ok(false);
    }
    tx.execute(
        "INSERT OR REPLACE INTO waiting_scripts
             (user_id, machine_id, run, statement, signature, sealed, key, about, until)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            user_id,
            machine_id,
            waiting.run,
            waiting.signed.statement,
            waiting.signed.signature,
            waiting.sealed,
            waiting.key,
            waiting.about,
            waiting.until
        ],
    )?;
    tx.commit()?;
    Ok(true)
}

/// What to hand a machine, the oldest first, or `only` this account's run.
/// What was left by someone who may no longer isn't.
pub fn waiting_for_machine(
    conn: &Connection,
    fleets: &Fleets,
    machine: &str,
    only: Option<(i64, &str)>,
    now: i64,
) -> rusqlite::Result<Vec<waiting_scripts::Delivery>> {
    let (user, run) = only.unzip();
    let rows: Vec<(i64, waiting_scripts::Delivery)> = conn
        .prepare(
            "SELECT w.user_id, w.run, w.statement, w.signature, w.sealed
               FROM waiting_scripts w
               JOIN machines m ON m.id = w.machine_id
               JOIN users u ON u.id = w.user_id
              WHERE m.public_id = ?1 AND w.problem IS NULL AND w.until > ?2 AND u.disabled = 0
                AND (?3 IS NULL OR w.user_id = ?3) AND (?4 IS NULL OR w.run = ?4)
              ORDER BY w.seq",
        )?
        .query_map(params![machine, now, user, run], |row| {
            let signed = Signed { statement: row.get(2)?, signature: row.get(3)? };
            Ok((row.get(0)?, waiting_scripts::Delivery { run: row.get(1)?, signed, sealed: row.get(4)? }))
        })?
        .collect::<Result<_, _>>()?;
    let mut waiting = Vec::new();
    for (user_id, delivery) in rows {
        let access = machine_for_user(conn, fleets, machine, user_id, now)?;
        if access.is_some_and(|access| access.may_leave_scripts()) {
            waiting.push(delivery);
        }
    }
    Ok(waiting)
}

/// The machine took one of this key's, or said why it never will.
pub fn waiting_script_done(
    conn: &Connection,
    machine: &str,
    public_key: &[u8],
    run: &str,
    problem: Option<&str>,
) -> rusqlite::Result<()> {
    const WHICH: &str = "run = ?1 AND user_id IN (SELECT id FROM users WHERE public_key = ?2)
                         AND machine_id = (SELECT id FROM machines WHERE public_id = ?3)";
    match problem {
        None => conn.execute(&format!("DELETE FROM waiting_scripts WHERE {WHICH}"), params![run, public_key, machine]),
        Some(problem) => conn.execute(
            &format!("UPDATE waiting_scripts SET problem = ?4, sealed = x'' WHERE {WHICH}"),
            params![run, public_key, machine, problem],
        ),
    }?;
    Ok(())
}

/// What an account left on machines it still has access to, the newest first.
pub fn waiting_scripts(
    conn: &Connection,
    fleets: &Fleets,
    user_id: i64,
    now: i64,
) -> rusqlite::Result<Vec<waiting_scripts::Row>> {
    let mine: HashSet<String> =
        accessible_machines(conn, fleets, user_id, now)?.into_iter().map(|machine| machine.public_id).collect();
    let mut rows: Vec<waiting_scripts::Row> = conn
        .prepare(
            "SELECT m.public_id, w.run, w.key, w.about, w.until, w.problem
               FROM waiting_scripts w JOIN machines m ON m.id = w.machine_id
              WHERE w.user_id = ?1 ORDER BY w.seq DESC",
        )?
        .query_map([user_id], |row| {
            Ok(waiting_scripts::Row {
                machine: row.get(0)?,
                run: row.get(1)?,
                key: row.get(2)?,
                about: row.get(3)?,
                until: row.get(4)?,
                problem: row.get(5)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    rows.retain(|row| mine.contains(&row.machine));
    Ok(rows)
}

pub fn remove_waiting_script(conn: &Connection, user_id: i64, machine: &str, run: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM waiting_scripts
          WHERE user_id = ?1 AND run = ?2 AND machine_id = (SELECT id FROM machines WHERE public_id = ?3)",
        params![user_id, run, machine],
    )?;
    Ok(())
}

/// Deletes one that `owner_id` enrolled and never put in their fleet, and
/// gives back its name. The others go with a change to the fleet.
pub fn delete_new_machine(conn: &Connection, public_id: &str, owner_id: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "DELETE FROM machines WHERE public_id = ?1 AND owner_id = ?2 AND enroll_code_hash IS NOT NULL RETURNING name",
        params![public_id, owner_id],
        |row| row.get(0),
    )
    .optional()
}

/// What the owner named the machine.
/// The top fleet a machine is in, and its name.
pub fn machine_fleet(conn: &Connection, public_id: &str) -> rusqlite::Result<Option<(String, String)>> {
    let find = "SELECT fleet_id, name FROM machines WHERE public_id = ?1 AND fleet_id IS NOT NULL";
    conn.query_row(find, [public_id], |row| Ok((row.get(0)?, row.get(1)?))).optional()
}

pub fn machine_name(conn: &Connection, public_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT name FROM machines WHERE public_id = ?1", [public_id], |row| row.get(0)).optional()
}

// ---- audit log ------------------------------------------------------------

/// Writes a batch of events in one transaction.
pub fn insert_audit_events(conn: &Connection, events: &[crate::audit::Event]) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO audit_events
                 (at, kind, user_id, subject_id, machine_id, machine_name, owner_id, through, ip, user_agent, details)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;
        for event in events {
            insert.execute(params![
                event.at,
                event.kind.as_str(),
                event.user_id,
                event.subject_id,
                event.machine_id,
                event.machine_name,
                event.owner_id,
                event.through,
                event.client.ip,
                event.client.user_agent,
                event.details.to_json()
            ])?;
        }
    }
    tx.commit()
}

/// An audit event as read back, with the accounts' current emails.
#[derive(Debug)]
pub struct AuditRow {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub user_id: Option<i64>,
    pub user_email: Option<String>,
    pub subject_id: Option<i64>,
    pub subject_email: Option<String>,
    pub machine_id: Option<String>,
    pub machine_name: Option<String>,
    /// The machine's owner when it happened.
    pub owner_id: Option<i64>,
    pub through: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub details: Option<String>,
}

/// Which events a query may see, and which of those it asks for.
#[derive(Debug, Default)]
pub struct AuditFilter {
    /// Only what this account may see: what it did, what was done to it,
    /// and everything on the machines it owns. None: everything.
    pub visible_to: Option<i64>,
    /// With that, all that's done on these machines.
    pub machines: Vec<String>,
    pub machine_id: Option<String>,
    /// Events this account did or had done to it.
    pub user_id: Option<i64>,
    /// Any of these kinds; empty: every kind.
    pub kinds: Vec<&'static str>,
    /// Nothing but these, whatever is asked for.
    pub only: Option<Vec<&'static str>>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// The cursor: only events older than this one.
    pub before: Option<i64>,
    pub limit: i64,
}

/// Matching events, newest first.
pub fn audit_events(conn: &Connection, filter: &AuditFilter) -> rusqlite::Result<Vec<AuditRow>> {
    use rusqlite::types::Value;

    let mut sql = String::from(
        "SELECT a.id, a.at, a.kind, a.user_id, u.email, a.subject_id, s.email, a.machine_id, a.machine_name,
                a.owner_id, a.through, a.ip, a.user_agent, a.details
           FROM audit_events a
           LEFT JOIN users u ON u.id = a.user_id
           LEFT JOIN users s ON s.id = a.subject_id
          WHERE 1 = 1",
    );
    let mut values: Vec<Value> = Vec::new();
    if let Some(viewer) = filter.visible_to {
        sql.push_str(
            " AND (a.user_id = ? OR a.subject_id = ? OR a.owner_id = ?
                   OR a.machine_id IN (SELECT value FROM json_each(?)))",
        );
        let machines = serde_json::to_string(&filter.machines).unwrap_or_else(|_| "[]".into());
        values.extend([Value::Integer(viewer), Value::Integer(viewer), Value::Integer(viewer), Value::Text(machines)]);
    }
    if let Some(machine_id) = &filter.machine_id {
        sql.push_str(" AND a.machine_id = ?");
        values.push(Value::Text(machine_id.clone()));
    }
    if let Some(user_id) = filter.user_id {
        sql.push_str(" AND (a.user_id = ? OR a.subject_id = ?)");
        values.extend([Value::Integer(user_id), Value::Integer(user_id)]);
    }
    for kinds in [Some(&filter.kinds).filter(|kinds| !kinds.is_empty()), filter.only.as_ref()].into_iter().flatten() {
        sql.push_str(&format!(" AND a.kind IN ({})", vec!["?"; kinds.len()].join(", ")));
        values.extend(kinds.iter().map(|kind| Value::Text((*kind).to_owned())));
    }
    for (clause, bound) in [(" AND a.at >= ?", filter.since), (" AND a.at <= ?", filter.until), (" AND a.id < ?", filter.before)] {
        if let Some(bound) = bound {
            sql.push_str(clause);
            values.push(Value::Integer(bound));
        }
    }
    sql.push_str(" ORDER BY a.id DESC LIMIT ?");
    values.push(Value::Integer(filter.limit));

    let mut statement = conn.prepare(&sql)?;
    statement
        .query_map(rusqlite::params_from_iter(values), |row| {
            Ok(AuditRow {
                id: row.get(0)?,
                at: row.get(1)?,
                kind: row.get(2)?,
                user_id: row.get(3)?,
                user_email: row.get(4)?,
                subject_id: row.get(5)?,
                subject_email: row.get(6)?,
                machine_id: row.get(7)?,
                machine_name: row.get(8)?,
                owner_id: row.get(9)?,
                through: row.get(10)?,
                ip: row.get(11)?,
                user_agent: row.get(12)?,
                details: row.get(13)?,
            })
        })?
        .collect()
}

/// Deletes up to `limit` events older than `before`, oldest first (by the
/// `at` index); returns how many. Called in chunks, so a large backlog
/// never holds the connection for long.
pub fn prune_audit_events(conn: &Connection, before: i64, limit: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM audit_events WHERE id IN (SELECT id FROM audit_events WHERE at < ?1 ORDER BY at LIMIT ?2)",
        params![before, limit],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;
    use crate::fleets::tests::{CONTROL, DEV, Home, VIEW};

    /// A database a newer relay migrated is refused, not written into.
    #[test]
    fn newer_database_is_refused() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        assert!(check_not_newer(&conn).is_ok());
        conn.pragma_update(None, "user_version", i64::try_from(MIGRATIONS.len() + 1).unwrap()).unwrap();
        assert!(check_not_newer(&conn).is_err());
    }

    #[test]
    fn saved_scripts_are_the_accounts_own_and_never_overwrite_a_newer_one() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        for id in [1, 2] {
            conn.execute(
                "INSERT INTO users (id, email, password_hash, created_at) VALUES (?1, ?2, '', 0)",
                params![id, format!("{id}@example.com")],
            )
            .unwrap();
        }
        let save = |user, id: &str, sealed: &[u8], replaces| save_script(&conn, user, id, sealed, replaces, 5).unwrap();
        let kept = |user| {
            let rows = saved_scripts(&conn, user).unwrap();
            rows.into_iter().map(|row| (row.id, row.version, row.sealed)).collect::<Vec<_>>()
        };
        assert_eq!(save(1, "a", b"first", None), Saved::Done(1));
        assert_eq!(save(1, "a", b"again", None), Saved::Changed);
        assert_eq!(save(1, "a", b"second", Some(1)), Saved::Done(2));
        assert_eq!(save(1, "a", b"from the first", Some(1)), Saved::Changed);
        assert_eq!(save(1, "gone", b"it was removed", Some(1)), Saved::Changed);
        assert_eq!(save(2, "a", b"another account's", None), Saved::Done(1));
        assert_eq!(kept(1), [("a".to_owned(), 2, b"second".to_vec())]);

        remove_saved_script(&conn, 2, "a").unwrap();
        assert_eq!((kept(1).len(), kept(2).len()), (1, 0));

        let large = vec![0; usize::try_from(saved_scripts::MAX_BYTES).unwrap() - 5];
        assert_eq!(save(1, "b", &large, None), Saved::Full);
        assert_eq!(save(1, "b", &large[1..], None), Saved::Done(1));
        assert_eq!(kept(1).len(), 2);
        for n in 0..saved_scripts::MAX_SCRIPTS {
            assert_eq!(save(2, &n.to_string(), b"x", None), Saved::Done(1));
        }
        assert_eq!(save(2, "one more", b"x", None), Saved::Full);
        assert_eq!(save(2, "0", b"y", Some(1)), Saved::Done(2));

        conn.execute("PRAGMA foreign_keys = ON", []).unwrap();
        conn.execute("DELETE FROM users WHERE id = 1", []).unwrap();
        assert!(kept(1).is_empty());
    }

    #[test]
    fn scripts_wait_for_their_machine_and_only_from_who_may() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute("PRAGMA foreign_keys = ON", []).unwrap();
        let home = Home::new(&conn, &["m1"]);
        let fleets = &home.fleets;
        home.share(&conn, "m1", 2, DEV, Some(100));
        home.share(&conn, "m1", 3, CONTROL, None);
        let leave = |user: i64, run: &str, until, now| {
            let signed = Signed { statement: format!("{user} {run}"), signature: vec![9] };
            let waiting =
                waiting_scripts::Waiting { run: run.into(), signed, sealed: vec![1], key: vec![2], about: vec![3], until };
            leave_script(&conn, user, "m1", &waiting, now).unwrap()
        };
        let due = |only, now| {
            let waiting = waiting_for_machine(&conn, fleets, "m1", only, now).unwrap();
            waiting.into_iter().map(|one| one.signed.statement).collect::<Vec<_>>()
        };
        let listed = |user, now| {
            let rows = waiting_scripts(&conn, fleets, user, now).unwrap();
            rows.into_iter().map(|row| (row.run, row.problem)).collect::<Vec<_>>()
        };

        assert!(mailboxes(&conn, fleets, 1, 5).unwrap().is_empty());
        set_mailbox(&conn, "m1", &Signed { statement: "here".into(), signature: vec![5] }).unwrap();
        assert_eq!(mailboxes(&conn, fleets, 1, 5).unwrap()[0].1.statement, "here");
        // Control has no shell, and after its last day neither has the share.
        assert_eq!([(2, 5), (2, 100), (3, 5)].map(|(user, now)| mailboxes(&conn, fleets, user, now).unwrap().len()), [1, 0, 0]);

        assert!(leave(1, "a", 500, 5) && leave(2, "a", 500, 5) && leave(1, "b", 50, 5) && leave(3, "c", 500, 5));
        assert_eq!(due(None, 5), ["1 a", "2 a", "1 b"]);
        assert_eq!(due(None, 100), ["1 a"]);
        assert_eq!(due(Some((2, "a")), 5), ["2 a"]);
        // Sent twice, after an answer that got lost.
        assert!(leave(2, "a", 500, 5));
        assert_eq!(listed(2, 5), [("a".into(), None)]);

        waiting_script_done(&conn, "m1", home.key(1), "a", None).unwrap();
        waiting_script_done(&conn, "m1", home.key(2), "a", Some("refused")).unwrap();
        assert_eq!(due(None, 5), ["1 b"]);
        assert_eq!((listed(1, 5), listed(2, 5)), (vec![("b".into(), None)], vec![("a".into(), Some("refused".into()))]));

        for run in ["c", "d", "e", "f"] {
            assert!(leave(1, run, 500, 5));
        }
        assert!(!leave(1, "g", 500, 5));
        assert!(leave(1, "f", 500, 5) && leave(1, "g", 500, 50));
        remove_waiting_script(&conn, 1, "m1", "g").unwrap();
        assert_eq!(listed(1, 5).len(), 5);
        purge_expired(&conn, 500).unwrap();
        assert_eq!(listed(1, 5).len(), 5);
        purge_expired(&conn, 50 + waiting_scripts::LISTED_AFTER).unwrap();
        assert_eq!(listed(1, 5).len(), 4);
        home.change(&conn, "remove-machine", &[("id", "m1")]);
        assert!(listed(1, 5).is_empty());
    }

    #[test]
    fn script_results_are_kept_for_who_sent_them_and_make_room() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute("PRAGMA foreign_keys = ON", []).unwrap();
        let home = Home::new(&conn, &["m1", "m2"]);
        let fleets = &home.fleets;
        home.share(&conn, "m1", 2, DEV, Some(100));
        let keep = |machine: &str, by: usize, run: &str, output: &[u8], most, now| {
            let copy = script_results::Copy {
                run: run.into(),
                key: vec![1],
                about: vec![2],
                output: output.to_vec(),
            };
            keep_script_result(&conn, fleets, machine, if by == 9 { &[9] } else { home.key(by) }, &copy, most, now).unwrap()
        };
        let runs = |user, now| {
            let rows = script_results(&conn, fleets, user, now).unwrap();
            rows.into_iter().map(|row| format!("{} {} {}", row.machine, row.run, row.size)).collect::<Vec<_>>()
        };
        assert!(keep("m1", 1, "a", b"mine", 8000, 5));
        assert!(keep("m1", 2, "a", b"a friend's", 8000, 5));
        // Sent twice, after an answer that got lost.
        assert!(keep("m1", 1, "a", b"again", 8000, 5));
        // Not for an account that has nothing to do with the machine, or no more.
        assert!(!keep("m1", 3, "a", b"x", 8000, 5));
        assert!(!keep("m1", 2, "b", b"x", 8000, 100));
        assert!(!keep("m1", 9, "b", b"x", 8000, 5));
        assert_eq!((runs(1, 5), runs(2, 5)), (vec!["m1 a 5".to_owned()], vec!["m1 a 10".to_owned()]));
        assert_eq!(script_result_output(&conn, fleets, 1, "m1", "a", 5).unwrap().unwrap(), b"again");
        assert_eq!(script_result_output(&conn, fleets, 3, "m1", "a", 5).unwrap(), None);
        // The share is over, and so is reading what it left.
        assert!(runs(2, 100).is_empty() && script_result_output(&conn, fleets, 2, "m1", "a", 100).unwrap().is_none());

        // One machine only gets part of the room, and the account all of it.
        let part = usize::try_from(8000 / script_results::SHARE_OF_A_MACHINE).unwrap();
        assert!(keep("m1", 1, "large", &vec![0; part - 2], 8000, 5));
        assert_eq!(runs(1, 5), [format!("m1 large {}", part - 2)]);
        assert!(keep("m2", 1, "b", b"x", 8000, 5));
        assert_eq!(runs(1, 5).len(), 2);
        assert!(keep("m2", 1, "c", b"x", 8000, 5));
        assert_eq!(runs(1, 5)[..2], ["m2 c 1", "m2 b 1"]);
        for n in 0..=script_results::MOST_OF_A_MACHINE {
            assert!(keep("m2", 1, &n.to_string(), b"x", 1_000_000, 5));
        }
        let kept = runs(1, 5);
        assert_eq!(kept.len() - 1, usize::try_from(script_results::MOST_OF_A_MACHINE).unwrap());
        assert!(!kept.contains(&"m2 0 1".to_owned()) && kept.contains(&"m2 1 1".to_owned()));
        assert_eq!(runs(2, 5).len(), 1);

        remove_script_results(&conn, 1, "large").unwrap();
        assert!(!runs(1, 5).iter().any(|run| run.starts_with("m1")));
        conn.execute("DELETE FROM machines WHERE public_id = 'm2'", []).unwrap();
        assert!(runs(1, 5).is_empty());
    }

    /// Machines from before there were fleets are enrolled again; accounts stay.
    #[test]
    fn fleets_migration_starts_machines_over() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        let before = MIGRATIONS.iter().position(|migration| migration.contains("CREATE TABLE fleets")).unwrap();
        for migration in &MIGRATIONS[..before] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", i64::try_from(before).unwrap()).unwrap();
        conn.execute_batch(
            "INSERT INTO users (id, email, password_hash, created_at) VALUES (1, 'a@example.com', '', 0), (2, 'b@example.com', '', 0);
             INSERT INTO machines (id, public_id, owner_id, name, hostname, key_fingerprint, created_at) VALUES (1, 'm1', 1, 'PC', 'pc', '', 0);
             INSERT INTO machine_shares (machine_id, user_id, role, created_at) VALUES (1, 2, 'dev', 0);
             INSERT INTO audit_events (at, kind, role) VALUES (1, 'view_started', 'dev');",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let count = |table: &str| -> i64 {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0)).unwrap()
        };
        assert_eq!((count("users"), count("machines"), count("audit_events")), (2, 0, 1));
        assert!(conn.prepare("SELECT 1 FROM machine_shares").is_err());
    }

    /// What's in a fleet is still there once someone can own two.
    #[test]
    fn fleets_owned_migration_keeps_what_is_in_them() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        let before = MIGRATIONS.iter().position(|migration| *migration == FLEETS_OWNED).unwrap();
        for migration in &MIGRATIONS[..before] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", i64::try_from(before).unwrap()).unwrap();
        conn.execute_batch(
            "INSERT INTO users (id, email, password_hash, created_at) VALUES (1, 'a@example.com', '', 0);
             INSERT INTO fleets (id, owner_key) VALUES ('f1', 'a');
             INSERT INTO fleet_changes (fleet_id, number, statement, signature) VALUES ('f1', 1, '', '');
             INSERT INTO fleet_people (person, fleet_id) VALUES ('a', 'f1');
             INSERT INTO machines (public_id, owner_id, name, hostname, key_fingerprint, created_at, fleet_id)
                 VALUES ('m1', 1, 'PC', 'pc', '', 0, 'f1');",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let count = |table: &str| -> i64 {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0)).unwrap()
        };
        assert_eq!(["fleets", "fleet_changes", "fleet_people", "machines"].map(count), [1, 1, 1, 1]);
        conn.execute("INSERT INTO fleets (id, owner_key) VALUES ('f2', 'a')", []).unwrap();
        // They still belong to it.
        assert!(conn.execute("INSERT INTO fleet_people (person, fleet_id) VALUES ('a', 'f3')", []).is_err());
        conn.execute("DELETE FROM fleets WHERE id = 'f1'", []).unwrap();
        assert_eq!(["fleets", "fleet_changes", "fleet_people", "machines"].map(count), [1, 0, 0, 0]);
    }

    /// Whoever was an admin still runs the relay, and nobody else does.
    #[test]
    fn relay_groups_migration_keeps_admins_in_charge() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        let before = MIGRATIONS.iter().position(|migration| migration.contains("CREATE TABLE relay_groups")).unwrap();
        for migration in &MIGRATIONS[..before] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", i64::try_from(before).unwrap()).unwrap();
        conn.execute_batch(
            "INSERT INTO users (id, email, password_hash, is_admin, created_at)
             VALUES (1, 'a@example.com', '', 1, 0), (2, 'b@example.com', '', 0, 0);",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let powers = |id| active_user(&conn, id).unwrap().unwrap().powers;
        assert_eq!((powers(1), powers(2)), (Powers::EVERYTHING, Powers::default()));
        assert!(relay_groups::somebody_has_everything(&conn).unwrap());
    }

    /// What an admin chose is still so, under its new name.
    #[test]
    fn settings_migration_keeps_what_was_chosen() {
        let conn = Connection::open_in_memory().unwrap();
        let before = MIGRATIONS.iter().position(|migration| migration.contains("'security.two-factor'")).unwrap();
        for migration in &MIGRATIONS[..before] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", i64::try_from(before).unwrap()).unwrap();
        conn.execute_batch(
            r#"INSERT INTO settings VALUES ('require_mfa', '1'), ('trusted_device_days', '7'),
                 ('recommended', '{"clipboard.mode":"off","remote.access":"wait"}');
               INSERT INTO audit_events (at, kind) VALUES (1, 'mfa_policy_changed');"#,
        )
        .unwrap();
        migrate(&conn).unwrap();
        let kept: Vec<(String, String)> = conn
            .prepare("SELECT key, value FROM settings ORDER BY key")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let expected = [
            ("recommended.clipboard.mode", "off"),
            ("recommended.remote.access", "wait"),
            (settings::TRUSTED_BROWSERS, "7"),
            (settings::TWO_FACTOR, settings::ON),
        ];
        assert_eq!(kept, expected.map(|(key, value)| (key.to_owned(), value.to_owned())));
        let kind: String = conn.query_row("SELECT kind FROM audit_events", [], |row| row.get(0)).unwrap();
        assert_eq!(kind, "relay_setting_changed");
    }

    /// Everyone has their own tags on a machine, and only on one they can get
    /// to.
    #[test]
    fn tags_belong_to_an_account() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        let home = Home::new(&conn, &["m1"]);
        let fleets = &home.fleets;
        home.share(&conn, "m1", 2, VIEW, None);
        let tags = |user| machine_for_user(&conn, fleets, "m1", user, 1).unwrap().map(|machine| machine.tags);
        assert!(set_tags(&conn, fleets, "m1", 1, &["Work".into(), "Office".into()], 1).unwrap());
        assert!(set_tags(&conn, fleets, "m1", 2, &["Friends".into()], 1).unwrap());
        assert!(!set_tags(&conn, fleets, "m1", 3, &["Mine now".into()], 1).unwrap());
        assert_eq!(tags(1).unwrap(), ["Work", "Office"]);
        assert_eq!(tags(2).unwrap(), ["Friends"]);
        assert!(set_tags(&conn, fleets, "m1", 1, &[], 1).unwrap());
        assert!(tags(1).unwrap().is_empty());
        // They go with the machine.
        home.change(&conn, "remove-machine", &[("id", "m1")]);
        assert_eq!(conn.query_row("SELECT count(*) FROM machine_tags", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
    }

    /// The audit log's migration on a database the previous relay made, with
    /// data in it and foreign keys on as in production; and pruning walks
    /// the `at` index rather than the whole table.
    #[test]
    fn audit_migration_applies_to_an_existing_database() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        let before_audit = MIGRATIONS.iter().position(|migration| migration.contains("CREATE TABLE audit_events")).unwrap();
        for (version, migration) in (1_i64..).zip(&MIGRATIONS[..before_audit]) {
            conn.execute_batch(migration).unwrap();
            conn.pragma_update(None, "user_version", version).unwrap();
        }
        conn.execute("INSERT INTO users (id, email, password_hash, created_at) VALUES (1, 'a@example.com', 'x', 0)", [])
            .unwrap();

        migrate(&conn).unwrap();
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, i64::try_from(MIGRATIONS.len()).unwrap());
        let event = crate::audit::Event::new(crate::audit::Kind::SignIn).by(1);
        insert_audit_events(&conn, &[event]).unwrap();
        // Again is a no-op.
        migrate(&conn).unwrap();
        let rows = audit_events(&conn, &AuditFilter { visible_to: Some(1), limit: 10, ..AuditFilter::default() }).unwrap();
        assert_eq!((rows.len(), rows[0].user_email.as_deref()), (1, Some("a@example.com")));

        let plan: Vec<String> = conn
            .prepare("EXPLAIN QUERY PLAN SELECT id FROM audit_events WHERE at < ?1 ORDER BY at LIMIT ?2")
            .unwrap()
            .query_map(params![0, 10], |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(plan.iter().any(|step| step.contains("USING COVERING INDEX audit_events_at")), "{plan:?}");
        assert_eq!(prune_audit_events(&conn, 0, 10).unwrap(), 0);
        assert_eq!(prune_audit_events(&conn, i64::MAX, 10).unwrap(), 1);
    }

    /// Accounts from before email verification stay verified, and a code
    /// can't be accepted twice.
    #[test]
    fn mfa_migration_and_replay() {
        let conn = Connection::open_in_memory().unwrap();
        // Up to just before the two-factor migration, whichever came after.
        let before = MIGRATIONS.iter().position(|migration| migration.contains("CREATE TABLE settings")).unwrap();
        for migration in &MIGRATIONS[..before] {
            conn.execute_batch(migration).unwrap();
        }
        conn.pragma_update(None, "user_version", i64::try_from(before).unwrap()).unwrap();
        conn.execute("INSERT INTO users (email, password_hash, created_at) VALUES ('a@example.com', 'x', 5)", [])
            .unwrap();

        migrate(&conn).unwrap();
        let flags = account_flags(&conn, 1).unwrap();
        assert!(flags.email_verified && !flags.mfa);

        let factor = NewTotp { label: "phone", secret: b"sealed", counter: 10 };
        add_totp_factor(&conn, 1, &factor, &[b"hash".to_vec()], 0, 100).unwrap();
        assert!(account_flags(&conn, 1).unwrap().mfa);
        let id = totp_factors(&conn, 1).unwrap()[0].id;
        assert!(!use_totp_counter(&conn, id, 10, 101).unwrap());
        assert!(use_totp_counter(&conn, id, 11, 101).unwrap());
        assert!(use_recovery_code(&conn, 1, b"hash", 102).unwrap());
        assert!(!use_recovery_code(&conn, 1, b"hash", 103).unwrap());

        assert!(delete_factor(&conn, 1, id, 0).unwrap());
        assert_eq!(unused_recovery_codes(&conn, 1).unwrap(), 0);
    }

    /// Account 1's authenticator, as stored before passkeys.
    fn old_authenticator(conn: &Connection, counter: i64) {
        conn.execute(
            "INSERT INTO mfa_factors (user_id, kind, label, secret, last_counter, created_at, last_used_at)
             VALUES (1, 'totp', 'phone', x'7365616c6564', ?1, 100, 100)",
            [counter],
        )
        .unwrap();
    }

    /// The rebuild that lets a factor be a passkey keeps every authenticator
    /// as it was; a credential belongs to one account only.
    #[test]
    fn passkey_migration_keeps_authenticators() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        let before = MIGRATIONS.iter().position(|migration| migration.contains("mfa_factors_new")).unwrap();
        for (version, migration) in (1_i64..).zip(&MIGRATIONS[..before]) {
            conn.execute_batch(migration).unwrap();
            conn.pragma_update(None, "user_version", version).unwrap();
        }
        for id in [1, 2] {
            conn.execute(
                "INSERT INTO users (id, email, password_hash, created_at) VALUES (?1, ?2, 'x', 0)",
                params![id, format!("user{id}@example.com")],
            )
            .unwrap();
        }
        old_authenticator(&conn, 10);

        migrate(&conn).unwrap();
        let totp = totp_factors(&conn, 1).unwrap();
        assert_eq!((totp.len(), totp[0].secret.as_slice()), (1, b"sealed".as_slice()));
        assert!(!use_totp_counter(&conn, totp[0].id, 10, 101).unwrap());
        assert!(!account_flags(&conn, 1).unwrap().passkeys);

        let key = NewPasskey { label: "key", credential_id: b"cred", credential: "{}", counter: 0, transports: None };
        assert!(add_passkey_factor(&conn, 1, &key, &[], 0, 100).unwrap());
        assert!(!add_passkey_factor(&conn, 2, &key, &[], 0, 100).unwrap());
        let flags = account_flags(&conn, 1).unwrap();
        assert!(flags.mfa && flags.passkeys);
        assert!(passkey(&conn, 1, b"cred").unwrap().is_some());
        assert!(passkey(&conn, 2, b"cred").unwrap().is_none());
        let kinds: Vec<_> = list_factors(&conn, 1).unwrap().into_iter().map(|factor| factor.kind).collect();
        assert_eq!(kinds, [FactorKind::Totp, FactorKind::Passkey]);
        // A passkey has no seed; an authenticator has nothing but.
        let seedless = "INSERT INTO mfa_factors (user_id, kind, label, created_at) VALUES (1, 'totp', 'x', 0)";
        assert!(conn.execute(seedless, []).is_err());
        assert_eq!(webauthn_handle(&conn, 1, [1; 16]).unwrap(), [1; 16]);
        assert_eq!(webauthn_handle(&conn, 1, [2; 16]).unwrap(), [1; 16]);
    }

    /// After the rebuild, the table still belongs to its users: no dangling
    /// references, a factor of no one is refused, and an account's factors
    /// go with it.
    #[test]
    fn passkey_migration_keeps_foreign_keys() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        let before = MIGRATIONS.iter().position(|migration| migration.contains("mfa_factors_new")).unwrap();
        for (version, migration) in (1_i64..).zip(&MIGRATIONS[..before]) {
            conn.execute_batch(migration).unwrap();
            conn.pragma_update(None, "user_version", version).unwrap();
        }
        conn.execute("INSERT INTO users (id, email, password_hash, created_at) VALUES (1, 'a@example.com', 'x', 0)", [])
            .unwrap();
        old_authenticator(&conn, 3);
        replace_recovery_codes(&conn, 1, &[b"hash".to_vec()]).unwrap();
        let id: i64 = conn.query_row("SELECT id FROM mfa_factors", [], |row| row.get(0)).unwrap();

        migrate(&conn).unwrap();
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, i64::try_from(MIGRATIONS.len()).unwrap());
        let row: (i64, i64, String, String, i64, i64) = conn
            .query_row("SELECT id, user_id, kind, label, last_counter, created_at FROM mfa_factors", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
            })
            .unwrap();
        assert_eq!(row, (id, 1, "totp".into(), "phone".into(), 3, 100));
        assert_eq!(unused_recovery_codes(&conn, 1).unwrap(), 1);
        let dangling: Vec<String> =
            conn.prepare("PRAGMA foreign_key_check").unwrap().query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
        assert!(dangling.is_empty(), "{dangling:?}");
        let orphan = "INSERT INTO mfa_factors (user_id, kind, label, secret, created_at) VALUES (99, 'totp', 'x', x'00', 0)";
        assert!(conn.execute(orphan, []).is_err());
        conn.execute("DELETE FROM users WHERE id = 1", []).unwrap();
        let left: i64 = conn.query_row("SELECT COUNT(*) FROM mfa_factors", [], |row| row.get(0)).unwrap();
        assert_eq!(left, 0);
    }
}
