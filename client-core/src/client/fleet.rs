//! Views of many machines at once, each only for how that machine is doing.

use std::collections::HashMap;

use super::{Admission, Numbers, admission};
use crate::protocol::{Command, Event, Machine, Role};
use crate::session::{Reply, Request};
use crate::view::{Update, View};

#[derive(Default)]
pub(super) struct Fleet {
    /// Whether anyone looks at them.
    pub on: bool,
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

    pub fn switch(&mut self, on: bool) {
        self.on = on;
        self.unsettled = true;
    }

    /// Asks those that said no again.
    pub fn forgive(&mut self) {
        self.refused.clear();
        self.unsettled = true;
    }

    pub fn wants(&self, machine: &Machine) -> bool {
        self.on
            && self.able
            && machine.online
            && machine.has_metrics()
            && (machine.role == Role::Owner || machine.analytics)
            // Looking at its numbers would use it up.
            && !machine.single_view
            && self.refused.get(&machine.id) != Some(&admission(machine))
    }

    pub fn ask(&mut self, machine: &str, op: u8, header: &serde_json::Value) -> Option<Command> {
        self.views.get_mut(machine)?.message(Request::Metrics, op, header, &[]).ok()
    }

    /// None if it isn't about one of these views; otherwise whose it is, and
    /// what there is to tell.
    pub fn on_event(&mut self, event: &Event, machines: &[Machine]) -> Option<(String, Option<Numbers>)> {
        let id = match event {
            Event::ViewAccepted { device_id, .. }
            | Event::ViewRejected { device_id, .. }
            | Event::CaptureEnded { device_id }
            | Event::Metrics { device_id, .. } => device_id.clone(),
            _ => return None,
        };
        let refusal = match self.views.get_mut(&id)?.on_event(event) {
            Ok(Some(Update::Accepted { answer, .. })) if answer.analytics => return Some((id, Some(Numbers::Ready))),
            Ok(Some(Update::Message(Reply::Metrics, message))) => return Some((id, Some(Numbers::Message(message)))),
            Ok(Some(Update::Ended)) => {
                self.views.remove(&id);
                return Some((id, None));
            }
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
