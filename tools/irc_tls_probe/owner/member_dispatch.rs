// Appended only to the staged dispatch. Quiet membership loss ends this same
// native connection before any later command or writer may continue.
impl Driver<'_> {
    pub fn member_current(
        &self,
        id: faction_core::shared_chat::independent::owner554::Socket,
    ) -> bool {
        let mut state = self.0.borrow_mut();
        if state.owner.current(id) {
            true
        } else {
            state.retire();
            false
        }
    }
}
