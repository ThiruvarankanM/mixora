use serde::{Deserialize, Serialize};

use crate::{InputId, Show};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tally {
    Program,
    Preview,
}

/// Inputs on air and up next, also inside other inputs. One that is both is only in `program`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tallies {
    pub program: Vec<InputId>,
    pub preview: Vec<InputId>,
}

impl Tallies {
    pub fn of(&self, input: InputId) -> Option<Tally> {
        if self.program.contains(&input) {
            Some(Tally::Program)
        } else if self.preview.contains(&input) {
            Some(Tally::Preview)
        } else {
            None
        }
    }
}

impl Show {
    pub fn tallies(&self) -> Tallies {
        let on_air = self.on_air();
        // A mix on air has a preview too.
        let mixes = self.inputs().iter().filter(|i| on_air.contains_key(&i.id));
        let mixes = mixes.filter_map(|i| i.source.mix()?.preview);
        let next = self.shown(self.preview().into_iter().chain(mixes));
        let ids = self.inputs().iter().map(|i| i.id);
        let (program, others): (Vec<_>, Vec<_>) = ids.partition(|id| on_air.contains_key(id));
        let preview = others.into_iter().filter(|id| next.contains(id)).collect();
        Tallies { program, preview }
    }
}
