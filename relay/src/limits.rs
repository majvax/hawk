//! What each account can take up here: machines, views open at once, traffic
//! and room for scripts' results. The relay's settings say it for everyone
//! (crate::settings), and an account can be given its own.
//!
//! Views and traffic count for the account that watches, whoever's machine it
//! is: nobody uses up somebody else's. A lower limit takes nothing away: what's
//! there stays, and nothing is added until there's room.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use hawk_client::relay_pages::SettingView;
use rusqlite::{Connection, params};
use tokio::time::Instant;

use crate::AppState;
use crate::admin::Actor;
use crate::audit::{Client, Details, Kind};
use crate::auth::Operator;
use crate::db::{self, Db, EnrollmentOwner, MachineAuth, NewMachine};
use crate::error::ApiError;
use crate::relay_groups::{self, Permission};
use crate::settings::{self, Now, Settings};

pub use hawk_client::relay_settings::{
    LIMIT_BANDWIDTH as BANDWIDTH, LIMIT_MACHINES as MACHINES, LIMIT_RESULTS as RESULTS, LIMIT_VIEWS as VIEWS,
};

/// By a limit's id, as in the settings.
pub type Own = BTreeMap<String, String>;

/// Those accounts have of their own, and how much each has just sent.
#[derive(Default)]
pub struct Limits {
    own: Mutex<HashMap<i64, Own>>,
    paces: Mutex<HashMap<i64, Weak<Pace>>>,
}

impl Limits {
    /// From the database: at the start, and once accounts are gone.
    pub async fn load(&self, db: &Db) -> rusqlite::Result<()> {
        let own = db.call(all).await?;
        *self.own.lock().unwrap_or_else(PoisonError::into_inner) = own;
        Ok(())
    }

    pub fn own(&self, user: i64) -> Own {
        self.own.lock().unwrap_or_else(PoisonError::into_inner).get(&user).cloned().unwrap_or_default()
    }

    /// The account's own, or else the relay's. 0 is no limit, but for results,
    /// where it keeps none.
    pub fn of(&self, now: &Now, user: i64, limit: &str) -> u32 {
        let own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
        let own = own.get(&user).and_then(|own| own.get(limit)?.parse().ok());
        own.unwrap_or_else(|| now.number(limit))
    }

    /// The room an account has for scripts' results; 0 for none.
    pub fn results_bytes(&self, now: &Now, user: i64) -> i64 {
        i64::from(self.of(now, user, RESULTS)) * 1024 * 1024
    }

    /// Whether another machine fits in the fleet, or what to say. They count
    /// for its owner, whoever adds them.
    pub fn room_for_machine(&self, conn: &Connection, now: &Now, fleet: &str) -> rusqlite::Result<Result<(), String>> {
        let Some((owner, machines)) = db::fleet_size(conn, fleet)? else { return Ok(Ok(())) };
        let most = self.of(now, owner, MACHINES);
        Ok(if most == 0 || machines < most {
            Ok(())
        } else {
            Err(format!(
                "this fleet's owner has {machines} machines, and this relay allows an account {most}: remove one \
                 first, or ask whoever runs the relay for more"
            ))
        })
    }

    /// Whether all of a fleet's machines fit with those that `user` has, whose
    /// key this is (base64), for them to take it over. Or what to say.
    pub fn room_for_fleet(
        &self,
        conn: &Connection,
        now: &Now,
        (user, key): (i64, &str),
        fleet: &str,
    ) -> rusqlite::Result<Result<(), String>> {
        let most = self.of(now, user, MACHINES);
        let machines = db::machines_owned(conn, key, fleet)?;
        Ok(if most == 0 || machines <= most {
            Ok(())
        } else {
            Err(format!(
                "with this fleet you'd have {machines} machines, and this relay allows an account {most}: ask \
                 whoever runs the relay for more"
            ))
        })
    }

    /// [`db::enroll_machine`], if there's room: None if not. Asked when the
    /// code was made too, but several can be made.
    pub fn enroll(
        &self,
        conn: &Connection,
        now: &Now,
        machine: &NewMachine<'_>,
        at: i64,
    ) -> rusqlite::Result<Option<Option<(MachineAuth, EnrollmentOwner)>>> {
        if let Some(owner) = db::enrollment_code_owner(conn, machine.code_hash.unwrap_or_default(), at)?
            && self.room_for_machine(conn, now, &owner.fleet)?.is_err()
        {
            return Ok(None);
        }
        db::enroll_machine(conn, machine, at).map(Some)
    }

    /// All of an account's dashboards share one.
    fn pace(&self, user: i64) -> Arc<Pace> {
        let mut paces = self.paces.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(pace) = paces.get(&user).and_then(Weak::upgrade) {
            return pace;
        }
        paces.retain(|_, pace| pace.strong_count() > 0);
        let pace = Arc::default();
        paces.insert(user, Arc::downgrade(&pace));
        pace
    }
}

fn all(conn: &Connection) -> rusqlite::Result<HashMap<i64, Own>> {
    let mut found = HashMap::<i64, Own>::new();
    let mut statement = conn.prepare("SELECT user_id, setting, value FROM account_limits")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    for row in rows {
        let (user, limit, value) = row?;
        found.entry(user).or_default().insert(limit, value);
    }
    Ok(found)
}

// ---- traffic -----------------------------------------------------------------

/// What an account may still send, in bytes. It can go below nothing, by one
/// message for each of its dashboards: then the next wait until it's made up.
#[derive(Default)]
struct Pace(Mutex<Option<(f64, Instant)>>);

impl Pace {
    /// Adds what has come in since, up to a second's worth, and takes `bytes`.
    fn take(&self, rate: f64, bytes: usize) -> f64 {
        let now = Instant::now();
        let mut left = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (had, at) = left.unwrap_or((rate, now));
        #[allow(clippy::cast_precision_loss)]
        let has = (had + (now - at).as_secs_f64() * rate).min(rate) - bytes as f64;
        *left = Some((has, now));
        has
    }
}

/// A dashboard's connection, held to its account's bandwidth: like a slower
/// line, so a picture on Auto settles to it, and downloads take longer.
#[derive(Clone)]
pub struct Line {
    user: i64,
    pace: Arc<Pace>,
    limits: Arc<Limits>,
    settings: Arc<Settings>,
}

impl Line {
    pub fn new(state: &AppState, user: i64) -> Self {
        let (limits, settings) = (Arc::clone(&state.limits), Arc::clone(&state.settings));
        Self { user, pace: limits.pace(user), limits, settings }
    }

    /// Bytes a second, as it is now; None for no limit.
    fn rate(&self) -> Option<f64> {
        let megabits = self.limits.of(&self.settings.now(), self.user, BANDWIDTH);
        (megabits > 0).then(|| f64::from(megabits) * 1_000_000.0 / 8.0)
    }

    /// Waits until something may go. Takes nothing, so it can be given up on.
    pub async fn open(&self) {
        while let Some(rate) = self.rate() {
            let left = self.pace.take(rate, 0);
            if left > 0.0 {
                return;
            }
            // Not for longer than it takes to notice a new limit.
            tokio::time::sleep(Duration::from_secs_f64((-left / rate).clamp(0.002, 0.5))).await;
        }
    }

    pub fn sent(&self, bytes: usize) {
        if let Some(rate) = self.rate() {
            self.pace.take(rate, bytes);
        }
    }
}

// ---- an account's own ----------------------------------------------------------

/// Each limit, as it is for the account.
pub async fn view(state: &AppState, user: i64) -> Result<Vec<SettingView>, ApiError> {
    let known = state.db.call(move |conn| Ok(db::user_email(conn, user)?.is_some() && !db::joining(conn, user)?.0)).await?;
    if !known {
        return Err(ApiError::NotFound);
    }
    Ok(settings::limits(&state.settings.now(), &state.limits.own(user)))
}

/// Gives an account limits of its own, or the relay's again (none). All of
/// them, or none.
pub async fn change(state: &AppState, actor: Actor<'_>, user: i64, changes: settings::Changes) -> Result<(), ApiError> {
    let mut read = Vec::new();
    for (id, value) in changes {
        read.push(settings::read_limit(&id, value)?);
    }
    // Also that it's an account, and let in.
    let before = state.limits.own(user);
    view(state, user).await?;
    let powers = actor.powers();
    let keep: Vec<_> = read.iter().map(|one| (one.id.clone(), one.value.clone())).collect();
    state
        .db
        .call(move |conn| {
            if let Err(refused) = relay_groups::check_reach(conn, powers, user)? {
                return Ok(Err(refused));
            }
            let tx = conn.unchecked_transaction()?;
            for (id, value) in keep {
                match value {
                    Some(value) => tx.execute(
                        "INSERT INTO account_limits (user_id, setting, value) VALUES (?1, ?2, ?3)
                         ON CONFLICT (user_id, setting) DO UPDATE SET value = ?3",
                        params![user, id, value],
                    )?,
                    None => tx.execute("DELETE FROM account_limits WHERE user_id = ?1 AND setting = ?2", params![user, id])?,
                };
            }
            tx.commit()?;
            Ok(Ok(()))
        })
        .await??;
    state.limits.load(&state.db).await?;
    for one in read {
        if before.get(&one.id) != one.value.as_ref() {
            let value = Some(one.shown.unwrap_or_else(|| "As everyone's".to_owned()));
            let details = Details { value, ..Details::name(one.label) };
            state.audit.record(actor.event(Kind::AccountLimitsChanged, details).about(user));
        }
    }
    Ok(())
}

pub async fn get(
    State(state): State<AppState>,
    operator: Operator,
    Path(user): Path<i64>,
) -> Result<Json<Vec<SettingView>>, ApiError> {
    operator.may(Permission::AccountsLimits)?;
    Ok(Json(view(&state, user).await?))
}

pub async fn set(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(user): Path<i64>,
    Json(changes): Json<settings::Changes>,
) -> Result<Json<Vec<SettingView>>, ApiError> {
    change(&state, operator.acting(Permission::AccountsLimits, &client)?, user, changes).await?;
    Ok(Json(view(&state, user).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::tests::{current, test_state};
    use crate::relay_groups::Powers;

    async fn relay(changed: &[(&str, &str)]) -> AppState {
        let (state, _) = test_state();
        let state = AppState { settings: Arc::new(Settings::of(changed)), ..state };
        state
            .db
            .call(|conn| {
                conn.execute_batch(
                    "INSERT INTO users (id, email, password_hash, created_at, joining)
                         VALUES (1, 'admin@example.com', 'x', 0, NULL), (2, 'kim@example.com', 'x', 0, NULL),
                                (3, 'eve@example.com', 'x', 0, 'ask');
                     INSERT INTO relay_group_members (group_id, user_id) VALUES (1, 1);",
                )
            })
            .await
            .unwrap();
        state
    }

    fn changes(limit: &str, value: Option<&str>) -> settings::Changes {
        [(limit.to_owned(), value.map(str::to_owned))].into()
    }

    #[tokio::test]
    async fn an_accounts_own_comes_before_everyones() {
        let state = relay(&[(VIEWS, "3")]).await;
        let of = |user| state.limits.of(&state.settings.now(), user, VIEWS);
        assert_eq!((of(1), of(2)), (3, 3));
        change(&state, Actor::Terminal, 2, changes(VIEWS, Some("0"))).await.unwrap();
        assert_eq!((of(1), of(2)), (3, 0));
        // Still so after a restart.
        let again = Limits::default();
        again.load(&state.db).await.unwrap();
        assert_eq!(again.of(&state.settings.now(), 2, VIEWS), 0);
        change(&state, Actor::Terminal, 2, changes(VIEWS, None)).await.unwrap();
        assert_eq!(of(2), 3);

        for (user, limit, value) in [(2, VIEWS, "many"), (2, "joining.who", "anyone"), (3, VIEWS, "1"), (9, VIEWS, "1")] {
            assert!(change(&state, Actor::Terminal, user, changes(limit, Some(value))).await.is_err(), "{user} {limit}");
        }
    }

    #[tokio::test]
    async fn it_takes_the_permission_and_reaches_nobody_with_more() {
        let state = relay(&[]).await;
        let set = async |permissions: &str, user| {
            let mut current = current(2, false);
            current.user.powers = Powers::read(permissions);
            let body = Json(changes(MACHINES, Some("7")));
            super::set(State(state.clone()), Client::default(), Operator(current), Path(user), body).await
        };
        assert!(matches!(set("accounts.see,settings.limits", 2).await, Err(ApiError::Forbidden)));
        assert!(matches!(set("accounts.see,accounts.limits", 1).await, Err(ApiError::Refused(_))));
        let Json(views) = set("accounts.see,accounts.limits", 2).await.unwrap();
        let machines = views.iter().find(|view| view.id == MACHINES).unwrap();
        assert!(machines.changed && machines.shown == "7 machines" && machines.start == "No limit");
        assert_eq!(views.len(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn all_of_an_accounts_dashboards_share_its_bandwidth() {
        // 1 MB a second.
        let state = relay(&[(BANDWIDTH, "8")]).await;
        let (one, two, other) = (Line::new(&state, 2), Line::new(&state, 2), Line::new(&state, 1));
        let start = Instant::now();
        let mut sent = 0;
        while start.elapsed() < Duration::from_secs(10) {
            for line in [&one, &two] {
                line.open().await;
                line.sent(50_000);
                sent += 50_000;
            }
        }
        // And the second's worth it had.
        assert!((10_000_000..11_500_000).contains(&sent), "{sent}");
        let before = Instant::now();
        other.open().await;
        assert_eq!(before, Instant::now());
    }

    #[tokio::test(start_paused = true)]
    async fn a_lifted_limit_is_noticed_while_waiting() {
        let state = relay(&[(BANDWIDTH, "1")]).await;
        let line = Line::new(&state, 2);
        line.open().await;
        line.sent(100_000_000);
        let waiting = tokio::spawn(async move { line.open().await });
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(!waiting.is_finished());
        change(&state, Actor::Terminal, 2, changes(BANDWIDTH, Some("0"))).await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), waiting).await.unwrap().unwrap();
    }

    #[test]
    fn one_of_a_rate_is_said_right() {
        let views = settings::limits(&Settings::of(&[(BANDWIDTH, "1"), (MACHINES, "1")]).now(), &Own::new());
        let shown = |id| views.iter().find(|view| view.id == id).unwrap().shown.clone();
        assert_eq!((shown(BANDWIDTH), shown(MACHINES)), ("1 Mbit/s".into(), "1 machine".into()));
    }
}
