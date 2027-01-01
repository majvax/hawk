//! How the relay runs: its version, address, certificate and backups, and how
//! much it does. For its own terminal (crate::terminal), and from afar for
//! those who may.

use std::path::PathBuf;
use std::sync::Arc;

use axum::Json;
use axum::extract::Extension;
use hawk_client::relay_pages::{Backups, Status, Tls, Written};
use time::OffsetDateTime;

use crate::acme::{Certificates, Progress};
use crate::admin::Actor;
use crate::audit::{Client, Details, Kind};
use crate::auth::{self, Operator};
use crate::error::ApiError;
use crate::relay_groups::Permission;
use crate::{AppState, backup, db, protocol};

/// Where the relay's certificate comes from.
pub enum Certificate {
    /// Files, read at startup: when it expires.
    File(Option<i64>),
    Automatic(Arc<Certificates>),
}

impl Certificate {
    fn status(&self, pin: String) -> Tls {
        match self {
            Self::File(expires_at) => {
                Tls { pin, expires_at: *expires_at, automatic: false, error: None, next_try: None }
            }
            Self::Automatic(certificates) => {
                let Progress { expires_at, error, next_try } = certificates.progress();
                Tls { pin, expires_at, automatic: true, error, next_try }
            }
        }
    }
}

/// The relay that runs, beyond the state every handler shares.
pub struct Running {
    pub state: AppState,
    pub base_url: String,
    pub started_at: i64,
    pub certificate: Certificate,
    pub db_path: PathBuf,
    pub backup_dir: Option<PathBuf>,
}

async fn backups(relay: &Running) -> Option<Backups> {
    let dir = relay.backup_dir.clone()?;
    let settings = relay.state.settings.now();
    let folder = dir.clone();
    let last = tokio::task::spawn_blocking(move || backup::newest(&folder)).await.ok().flatten();
    Some(Backups {
        dir: dir.display().to_string(),
        every_hours: backup::interval(&settings).as_secs() / 3600,
        keep: backup::kept(&settings),
        last_at: last.map(OffsetDateTime::unix_timestamp),
    })
}

pub async fn status(relay: &Running) -> Result<Status, ApiError> {
    let now = auth::now();
    let (users, invites, asking, machines, database_bytes) = relay
        .state
        .db
        .call(move |conn| {
            let machines: usize = db::machine_counts(conn)?.iter().map(|(_, count)| count).sum();
            Ok((db::list_users(conn)?, db::list_pending_invites(conn, now)?.len(), db::list_asking(conn)?.len(), machines, db::size(conn)?))
        })
        .await?;
    let live = relay.state.registry.counts();
    Ok(Status {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        protocol: protocol::PROTOCOL_VERSION,
        started_at: relay.started_at,
        address: relay.base_url.clone(),
        tls: relay.state.relay_pin.clone().map(|pin| relay.certificate.status(pin)),
        disabled_users: users.iter().filter(|user| user.disabled).count(),
        users: users.len(),
        pending_invites: invites,
        asking,
        machines,
        machines_online: live.machines,
        dashboards: live.dashboards,
        views: live.views_by_owner + live.views_by_others,
        database_bytes,
        backups: backups(relay).await,
        mail: relay.state.mailer.is_some(),
    })
}

/// A copy of the database now, beside those the relay makes by itself.
pub async fn back_up(relay: &Running, actor: Actor<'_>) -> Result<Written, ApiError> {
    let Some(dir) = &relay.backup_dir else {
        return Err(ApiError::bad_request("backups are off: set HAWK_BACKUP_DIR and restart the relay"));
    };
    let path = backup::take(dir, backup::kept(&relay.state.settings.now()), &relay.db_path).await.map_err(ApiError::bad_request)?;
    relay.state.audit.record(actor.event(Kind::BackupTaken, Details::default()));
    Ok(Written { path: path.display().to_string() })
}

pub async fn get(operator: Operator, Extension(relay): Extension<Arc<Running>>) -> Result<Json<Status>, ApiError> {
    operator.may(Permission::RelayStatus)?;
    Ok(Json(status(&relay).await?))
}

/// Less than this after another, one from afar isn't taken: each pushes the
/// oldest out, so somebody could be rid of them all.
const APART: i64 = 3600;
/// One at a time, or several at once would each find none from just before.
static TAKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// It stays on the relay: nobody fetches the database from afar.
pub async fn take_backup(client: Client, operator: Operator, Extension(relay): Extension<Arc<Running>>) -> Result<Json<Written>, ApiError> {
    let actor = operator.acting(Permission::RelayBackup, &client)?;
    let _taking = TAKING.lock().await;
    if let Some(Backups { last_at: Some(at), .. }) = backups(&relay).await
        && auth::now() - at < APART
    {
        return Err(ApiError::bad_request("there's one from less than an hour ago already"));
    }
    Ok(Json(back_up(&relay, actor).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::tests::{current, test_state};
    use crate::relay_groups::Powers;

    fn who(permissions: &str) -> Operator {
        let mut current = current(4, false);
        current.user.powers = Powers::read(permissions);
        Operator(current)
    }

    #[tokio::test]
    async fn from_afar_it_takes_the_permission_for_each() {
        let (state, mut events) = test_state();
        let folder = std::env::temp_dir().join(format!("hawk-running-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&folder).unwrap();
        let db_path = folder.join("hawk.db");
        drop(db::Db::open(&db_path).unwrap());
        let relay = Arc::new(Running {
            state,
            base_url: "https://relay.example.com".into(),
            started_at: 0,
            certificate: Certificate::File(None),
            db_path,
            backup_dir: Some(folder.join("backups")),
        });
        let see = |permissions: &str| get(who(permissions), Extension(Arc::clone(&relay)));
        assert!(matches!(see("relay.backup,accounts.see").await, Err(ApiError::Forbidden)));
        assert_eq!(see("relay.status").await.unwrap().0.address, "https://relay.example.com");

        let take = |permissions: &str| take_backup(Client::default(), who(permissions), Extension(Arc::clone(&relay)));
        assert!(matches!(take("relay.status").await, Err(ApiError::Forbidden)));
        // Of several at once, one.
        let (one, two, three) = tokio::join!(take("relay.backup"), take("relay.backup"), take("relay.backup"));
        let taken: Vec<_> = [one, two, three].into_iter().flatten().collect();
        assert_eq!(taken.len(), 1);
        assert!(std::path::Path::new(&taken[0].0.path).exists());
        let event = events.try_recv().unwrap();
        assert_eq!((event.kind, event.user_id), (Kind::BackupTaken, Some(4)));
        // Another at once would push an older one out.
        assert!(matches!(take("relay.backup").await, Err(ApiError::BadRequest(why)) if why.contains("an hour")));
        // At its own terminal there's no such wait.
        back_up(&relay, Actor::Terminal).await.unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }
}
