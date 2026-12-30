//! What those who run the relay see of people's machines: as much as its
//! settings show, and they may. The terminal goes by the settings too, so
//! they mean one thing.
//!
//! A courtesy, not a wall: whoever has the server can read its database.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::Operator;
use crate::db::{self, AuditRow};
use crate::error::ApiError;
use crate::relay_groups::{Permission, Powers};
use crate::settings::{Now, SEE_ACTIONS, SEE_MACHINES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sight {
    /// What's done on machines, and in fleets.
    pub actions: bool,
    /// Their names, and which are online.
    pub machines: bool,
}

impl Sight {
    /// What the settings show to those who may see it all.
    pub fn at_most(now: &Now) -> Self {
        Self { actions: now.on(SEE_ACTIONS), machines: now.on(SEE_MACHINES) }
    }

    pub fn of(powers: Powers, now: &Now) -> Self {
        let most = Self::at_most(now);
        Self {
            actions: most.actions && powers.may(Permission::ActivityActions),
            machines: most.machines && powers.may(Permission::ActivityMachines),
        }
    }

    /// Takes a machine's name out of something that happened.
    pub fn blank(self, row: &mut AuditRow) {
        if self.machines {
            return;
        }
        row.machine_id = None;
        row.machine_name = None;
        // Its new name is in there.
        if row.kind == crate::audit::Kind::MachineRenamed.as_str() {
            row.details = None;
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineLine {
    pub name: String,
    pub owner: String,
    pub online: bool,
    /// None if it's online now, or never was.
    pub last_seen_at: Option<i64>,
    /// Its release, while it's online.
    pub version: Option<String>,
    /// None when what's done on machines isn't shown.
    pub viewers: Option<usize>,
}

/// Every machine; None when they aren't shown.
pub async fn machines(state: &AppState, sight: Sight) -> Result<Option<Vec<MachineLine>>, ApiError> {
    if !sight.machines {
        return Ok(None);
    }
    let machines = state.db.call(db::list_machines).await?;
    let mut online = state.registry.online();
    let line = |machine: db::ListedMachine| {
        let connected = online.remove(&machine.public_id);
        MachineLine {
            name: machine.name,
            owner: machine.owner,
            last_seen_at: machine.last_seen_at.filter(|_| connected.is_none()),
            viewers: sight.actions.then(|| connected.as_ref().map_or(0, |connected| connected.viewers)),
            online: connected.is_some(),
            version: connected.and_then(|connected| connected.version),
        }
    };
    Ok(Some(machines.into_iter().map(line).collect()))
}

pub async fn list_machines(
    State(state): State<AppState>,
    operator: Operator,
) -> Result<Json<Option<Vec<MachineLine>>>, ApiError> {
    operator.may(Permission::ActivityMachines)?;
    let sight = Sight::of(operator.0.user.powers, &state.settings.now());
    Ok(Json(machines(&state, sight).await?))
}
