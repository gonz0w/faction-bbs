//! Work accounting for one service poll cycle. No connection or peer authority.
const UNITS: usize = 16;

pub struct Sweep {
    remaining: usize,
    link_used: bool,
}

impl Default for Sweep {
    fn default() -> Self {
        Self {
            remaining: UNITS,
            link_used: false,
        }
    }
}

impl Sweep {
    /// Check readiness only while capacity remains, before charging the unit.
    pub fn take_local_if(&mut self, ready: impl FnOnce() -> bool) -> bool {
        if self.remaining == 0 || !ready() {
            return false;
        }
        self.remaining -= 1;
        true
    }

    pub fn take_local(&mut self) -> bool {
        self.take_local_if(|| true)
    }

    /// Charge before attempting work, even if the operation stalls or fails.
    pub fn take_link(&mut self) -> bool {
        if self.link_used || !self.take_local() {
            return false;
        }
        self.link_used = true;
        true
    }

    pub fn next_start(turn: usize, clients: usize) -> usize {
        if clients == 0 {
            0
        } else {
            (turn + UNITS) % clients
        }
    }

    #[cfg(test)]
    pub(super) fn remaining(&self) -> usize {
        self.remaining
    }
}
