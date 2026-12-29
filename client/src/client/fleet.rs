//! Views of many machines at once without their screens: for how each one is
//! doing, or for scripts.

use std::collections::{HashMap, HashSet};

use super::{Act, Admission, Numbers, admission};
use crate::may;
use crate::protocol::{Command, Event, Machine};
use crate::session::Reply;
use crate::view::{Update, View};

/// What they're for.
#[derive(Default, PartialEq, Eq)]
pub(super) enum Purpose {
    #[default]
    Nothing,
    /// The numbers of every machine whose numbers are shared.
    Numbers,
    /// The shell channel of these.
    Shells(HashSet<String>),
}

#[derive(Default)]
pub(super) struct Fleet {
    pub purpose: Purpose,
    /// Whether the relay knows such views: one that doesn't would have every
    /// machine capture its screen.
    pub able: bool,
    pub views: HashMap<String, View>,
    /// What each machine that said no looked like then.
    pub refused: HashMap<String, Admission>,
    /// Whether other views may be wanted than there are. Not when one just
    /// ended: its machine still counts as online then, and would be asked in
    /// vain.
    pub unsettled: bool,
    /// To send: for views that turned out to be of no use.
    pub stopped: Vec<Command>,
}

impl Fleet {
    pub fn disconnected(&mut self) {
        self.able = false;
        self.views.clear();
        self.stopped.clear();
    }

    pub fn switch(&mut self, purpose: Purpose) {
        // One that's wanted anew is asked again, whatever it said before.
        if let Purpose::Shells(machines) = &purpose {
            let before = if let Purpose::Shells(before) = &self.purpose { Some(before) } else { None };
            self.refused.retain(|id, _| !machines.contains(id) || before.is_some_and(|before| before.contains(id)));
        }
        self.purpose = purpose;
        self.unsettled = true;
    }

    /// Asks those that said no again.
    pub fn forgive(&mut self) {
        self.refused.clear();
        self.unsettled = true;
    }

    pub fn wants(&self, machine: &Machine) -> bool {
        let wanted = match &self.purpose {
            Purpose::Nothing => false,
            Purpose::Numbers => machine.has_metrics() && machine.permissions.has(may::NUMBERS),
            Purpose::Shells(machines) => machines.contains(&machine.id) && machine.permissions.has_shells(),
        };
        wanted
            && self.able
            && machine.online
            // This would use it up.
            && !machine.single_view
            && self.refused.get(&machine.id) != Some(&admission(machine))
    }

    pub fn ask(&mut self, machine: &str, act: Act) -> Option<Command> {
        act(self.views.get_mut(machine)?).ok()
    }

    /// None if it isn't about one of these views; otherwise whose it is, and
    /// what there is to tell.
    pub fn on_event(&mut self, event: &Event, machines: &[Machine]) -> Option<(String, Option<Numbers>)> {
        let id = match event {
            Event::ViewAccepted { device_id, .. }
            | Event::ViewRejected { device_id, .. }
            | Event::CaptureEnded { device_id }
            | Event::Elevation { device_id, .. }
            | Event::Shell { device_id, .. }
            | Event::Metrics { device_id, .. } => device_id.clone(),
            _ => return None,
        };
        let for_shells = matches!(self.purpose, Purpose::Shells(_));
        let refusal = match self.views.get_mut(&id)?.on_event(event) {
            Ok(Some(Update::Accepted { answer, .. })) if if for_shells { answer.shell } else { answer.analytics } => {
                return Some((id, Some(Numbers::Ready)));
            }
            Ok(Some(Update::Message(Reply::Metrics, message))) if !for_shells => {
                return Some((id, Some(Numbers::Message(message))));
            }
            Ok(Some(Update::Message(Reply::Shell, message))) if for_shells => {
                return Some((id, Some(Numbers::Message(message))));
            }
            Ok(Some(Update::Elevated(elevated))) if for_shells => return Some((id, Some(Numbers::Elevated(elevated)))),
            Ok(Some(Update::Ended)) => {
                self.views.remove(&id);
                return Some((id, for_shells.then_some(Numbers::Ended)));
            }
            Ok(Some(Update::Accepted { .. })) if for_shells => "its settings keep shells off".to_owned(),
            Ok(Some(Update::Accepted { .. })) => "its settings keep analytics off".to_owned(),
            Ok(Some(Update::Rejected(reason))) => {
                self.views.remove(&id);
                reason
            }
            Ok(_) => return Some((id, None)),
            Err(error) => error.to_string(),
        };
        self.stopped.extend(self.views.remove(&id).map(View::stop));
        if let Some(machine) = machines.iter().find(|machine| machine.id == id) {
            self.refused.insert(id.clone(), admission(machine));
        }
        Some((id, Some(Numbers::Refused(refusal))))
    }
}
