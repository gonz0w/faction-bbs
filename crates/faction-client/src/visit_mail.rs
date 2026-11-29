//! Visit-local generic mail notices; never opens a vault or network connection.
#[cfg(feature = "network-mail")]
pub(super) struct Home<'a> {
    pub paths: &'a crate::launcher::HomeMail,
    pub unicode: bool,
    pub provider_profile: Option<&'a std::path::Path>,
}
/// Process-local owner survives board sessions and picker transitions. A Stop
/// flag never frees the foreground vault slot; only actual completion and reap do.
#[cfg(feature = "network-mail")]
#[derive(Default)]
pub(super) struct FreshChecks {
    worker: Option<faction_client::mail_watch::WatchController>,
    latest: Option<faction_client::mail_watch::Snapshot>,
}
#[cfg(feature = "network-mail")]
impl FreshChecks {
    pub fn poll(&mut self) {
        if let Some(worker) = &mut self.worker {
            self.latest = Some(worker.snapshot());
            if let Some(final_state) = worker.reap() {
                self.latest = Some(final_state);
                self.worker = None;
            }
        }
    }
    pub fn start(
        &mut self,
        request: faction_client::mail_watch::StartRequest,
    ) -> std::io::Result<()> {
        self.poll();
        if self.worker.is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "previous fresh worker has not completed",
            ));
        }
        self.worker = Some(faction_client::mail_watch::WatchController::start(request)?);
        self.poll();
        Ok(())
    }
    pub fn ready(&mut self) -> bool {
        self.poll();
        self.latest
            .is_some_and(|s| s.status == faction_client::mail_watch::Status::Ready)
            && self.worker.is_some()
    }
    pub fn activate(&mut self) -> std::io::Result<()> {
        self.worker
            .as_mut()
            .ok_or_else(|| std::io::Error::other("fresh worker unavailable"))?
            .activate()
            .map_err(|_| std::io::Error::other("fresh authorization expired before return"))
    }
    pub fn stop(&self, reason: faction_client::mail_watch::StopReason) {
        if let Some(worker) = &self.worker {
            worker.request_stop(reason);
        }
    }
    pub fn alive(&mut self) -> bool {
        self.poll();
        self.worker.as_ref().is_some_and(|worker| worker.is_alive())
    }
    pub fn blocks_foreground(&mut self) -> bool {
        self.poll();
        self.worker.is_some()
    }
    pub fn notice(&self) -> crate::transport::LocalNotice {
        use crate::transport::LocalNotice;
        use faction_client::mail_watch::Status;
        let Some(state) = self.latest else {
            return LocalNotice::Unknown;
        };
        if state.status == Status::Stopping {
            return LocalNotice::Stopping;
        }
        if state.error.is_some() {
            return LocalNotice::Error;
        }
        if state.summary.is_none_or(|summary| summary.unread.is_none()) {
            return LocalNotice::Unknown;
        }
        if state.status == Status::Finished {
            return LocalNotice::Stale;
        }
        if state.newly_retained > 0 {
            return LocalNotice::NewlyRetained;
        }
        LocalNotice::Stale
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Counts {
    pub unread: Option<usize>,
    pub retained: usize,
    pub pending: usize,
}
#[derive(Clone, Copy)]
pub(super) enum NoticeContext {
    MainMenu,
    Files,
}
#[derive(Default)]
pub(super) struct VisitMail {
    configured: bool,
    notices: bool,
    snapshot: Option<Counts>,
    background_owned: bool,
}
impl VisitMail {
    pub fn new(configured: bool) -> Self {
        Self {
            configured,
            ..Self::default()
        }
    }
    pub fn configured(&self) -> bool {
        self.configured
    }
    #[cfg(any(feature = "network-mail", test))]
    pub fn background_owned(&mut self, owned: bool) {
        self.background_owned = owned;
    }
    pub fn toggle(&mut self) {
        if self.configured {
            self.notices = !self.notices;
        }
        self.snapshot = None;
    }
    #[cfg(any(feature = "network-mail", test))]
    pub fn record(&mut self, counts: Option<Counts>) {
        self.snapshot = if self.configured && self.notices {
            counts
        } else {
            None
        };
    }
    pub fn notice(&self, context: NoticeContext) -> Option<String> {
        if !self.configured {
            return None;
        }
        let open = match context {
            NoticeContext::MainMenu => 'O',
            NoticeContext::Files => 'E',
        };
        Some(if self.notices && self.background_owned {
            format!(
                "LOCAL MAIL / LOCK UNCONFIRMED\r\nFresh checks may still hold keys.\r\n{open} stops checks before fresh unlock.\r\n"
            )
        } else if !self.notices {
            format!("LOCAL MAIL: notices off. {open} opens mail.\r\n")
        } else if let Some(counts) = self.snapshot {
            let status = counts.unread.map_or_else(
                || "tracking disabled; unread unknown".into(),
                |n| format!("unread: {n}"),
            );
            format!(
                "LOCAL MAIL / LOCKED\r\nstale local snapshot; home not polled.\r\n{status}\r\nretained: {}; pending: {}\r\n{open} opens mail; N turns notices off.\r\n",
                counts.retained, counts.pending
            )
        } else {
            format!(
                "LOCAL MAIL / LOCKED: unread unknown.\r\nNotices on; {open} unlocks manually.\r\nN turns notices off.\r\n"
            )
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_owner_never_claims_locked_in_either_legacy_view() {
        let mut visit = VisitMail::new(true);
        visit.toggle();
        visit.record(Some(Counts {
            unread: Some(1),
            retained: 2,
            pending: 1,
        }));
        for context in [NoticeContext::MainMenu, NoticeContext::Files] {
            assert!(visit.notice(context).unwrap().contains("LOCKED"));
        }
        visit.background_owned(true);
        for context in [NoticeContext::MainMenu, NoticeContext::Files] {
            let text = visit.notice(context).unwrap();
            assert!(!text.contains("LOCKED"));
            assert!(text.contains("LOCK UNCONFIRMED"));
            assert!(text.lines().all(|line| line.len() <= 39));
        }
        visit.background_owned(false);
        for context in [NoticeContext::MainMenu, NoticeContext::Files] {
            assert!(visit.notice(context).unwrap().contains("LOCKED"));
        }
    }
    #[test]
    fn notices_fit_the_compact_terminal_without_control_payloads() {
        let mut visit = VisitMail::new(true);
        for stage in 0..4 {
            if stage == 1 {
                visit.toggle();
            }
            if stage == 2 {
                visit.record(Some(Counts {
                    unread: Some(64),
                    retained: 64,
                    pending: 8,
                }));
            }
            if stage == 3 {
                visit.record(Some(Counts {
                    unread: None,
                    retained: 64,
                    pending: 8,
                }));
            }
            for context in [NoticeContext::MainMenu, NoticeContext::Files] {
                let text = visit.notice(context).unwrap();
                assert!(text.lines().count() <= 5);
                assert!(text.lines().all(|line| line.len() <= 39), "{text}");
                assert!(text.is_ascii());
                assert!(
                    text.bytes()
                        .all(|b| b.is_ascii_graphic() || b" \r\n".contains(&b))
                );
                assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'));
            }
        }
    }
    #[test]
    fn context_hints_match_the_local_entry_in_every_notice_state() {
        let mut visit = VisitMail::new(true);
        for counts in [
            None,
            Some(Counts {
                unread: Some(64),
                retained: 64,
                pending: 8,
            }),
            Some(Counts {
                unread: None,
                retained: 64,
                pending: 8,
            }),
        ] {
            for enabled in [false, true] {
                if enabled {
                    visit.toggle();
                }
                visit.record(counts);
                let main = visit.notice(NoticeContext::MainMenu).unwrap();
                let files = visit.notice(NoticeContext::Files).unwrap();
                assert!(main.contains("O opens mail") || main.contains("O unlocks manually"));
                assert!(!main.contains("E opens mail") && !main.contains("E unlocks manually"));
                assert!(files.contains("E opens mail") || files.contains("E unlocks manually"));
                assert!(!files.contains("O opens mail") && !files.contains("O unlocks manually"));
                if enabled {
                    visit.toggle();
                }
            }
        }
        assert!(
            VisitMail::default()
                .notice(NoticeContext::MainMenu)
                .is_none()
        );
    }
    #[test]
    fn only_configured_visits_offer_mail_and_notices() {
        assert!(!VisitMail::default().configured());
        assert!(VisitMail::default().notice(NoticeContext::Files).is_none());
        let visit = VisitMail::new(true);
        assert!(visit.configured());
        assert!(
            visit
                .notice(NoticeContext::Files)
                .unwrap()
                .contains("notices off")
        );
    }
    #[test]
    fn explicit_opt_in_retains_only_stale_local_counts_and_opt_out_clears() {
        let mut visit = VisitMail::new(true);
        let counts = Counts {
            unread: Some(2),
            retained: 4,
            pending: 1,
        };
        visit.record(Some(counts));
        assert!(
            !visit
                .notice(NoticeContext::Files)
                .unwrap()
                .contains("unread: 2")
        );
        visit.toggle();
        assert!(
            visit
                .notice(NoticeContext::Files)
                .unwrap()
                .contains("unread unknown")
        );
        visit.record(Some(counts));
        let notice = visit.notice(NoticeContext::Files).unwrap();
        for text in ["LOCKED", "unread: 2", "stale", "retained: 4", "pending: 1"] {
            assert!(notice.contains(text), "{notice}");
        }
        visit.toggle();
        visit.toggle();
        assert!(
            visit
                .notice(NoticeContext::Files)
                .unwrap()
                .contains("unread unknown")
        );
    }
    #[test]
    fn error_or_disabled_tracking_never_claims_a_fresh_inbox_count() {
        let mut visit = VisitMail::new(true);
        visit.toggle();
        visit.record(Some(Counts {
            unread: None,
            retained: 2,
            pending: 1,
        }));
        assert!(
            visit
                .notice(NoticeContext::Files)
                .unwrap()
                .contains("tracking disabled")
        );
        visit.record(None);
        assert!(
            visit
                .notice(NoticeContext::Files)
                .unwrap()
                .contains("unread unknown")
        );
        let mut off = VisitMail::default();
        off.toggle();
        off.record(Some(Counts {
            unread: Some(99),
            retained: 99,
            pending: 9,
        }));
        assert!(off.notice(NoticeContext::Files).is_none());
    }
}
