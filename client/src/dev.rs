//! What the developer panel has asked for. A game for players is built without it.

use std::mem;

use protocol::{ClientMsg, Refusal};
use sim::EntityId;
use sim::world::{DevCommand, Switches};

#[derive(Default)]
pub(crate) struct Wishes {
    /// They hold for the player, but a world knows of them only during one stay.
    pub switches: Switches,
    /// Whether the present one has been told.
    told: bool,
    /// Whether this connection has carried any wish.
    asked: bool,
}

impl Wishes {
    pub fn on_open(&mut self) {
        self.asked = false;
    }

    /// A new stay begins.
    pub fn on_enter(&mut self) {
        self.told = false;
    }

    /// `message` is about to be sent.
    pub fn take_note(&mut self, message: &ClientMsg) {
        let ClientMsg::Dev { command, .. } = message else {
            return;
        };
        self.asked = true;
        if let DevCommand::Switches(switches) = command {
            self.switches = *switches;
            self.told = true;
        }
    }

    /// What has to be sent before the next inputs.
    pub fn renew(&mut self, you: EntityId) -> Option<ClientMsg> {
        let told = mem::replace(&mut self.told, true);
        if told || self.switches == Switches::default() {
            return None;
        }
        self.asked = true;
        let command = DevCommand::Switches(self.switches);
        Some(ClientMsg::Dev { you, command })
    }

    /// Why the server has refused the last request. One that is built for players does not understand
    /// wishes at all. Asked again after every attempt to connect, it would close each of them.
    pub fn explain(&mut self, refusal: Refusal) -> Refusal {
        let refusal = match refusal {
            Refusal::Malformed if self.asked => Refusal::NoDev,
            other => other,
        };
        if refusal == Refusal::NoDev {
            self.switches = Switches::default();
        }
        refusal
    }
}
