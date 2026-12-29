//! #603 offline reader reference, with one outstanding display per session.
use super::*;
use faction_core::Session as Member;

const GROUP: &str = "faction.local.r1";

// The server holds both borrows. Only the projected Article crosses the
// reader boundary. A second login has a different Session even for the same user.
struct Pending<'a> {
    receipt: &'a mut Receipt,
    member: &'a Member,
    alias: String,
    generation: Generation,
    source_id: String,
}

fn current(r: &mut Receipt, member: &Member, now: u64) -> Option<Article> {
    r.reader.check(now).ok()?;
    r.article_for(member)
}

fn display<'a>(
    receipt: &'a mut Receipt,
    member: &'a Member,
    now: u64,
) -> Option<(Article, Pending<'a>)> {
    let source = current(receipt, member, now)?;
    let mut headers = source.headers().clone();
    let alias = format!(
        "<{}@member.faction.invalid>",
        faction_core::request_id().ok()?
    );
    headers.message_id = alias.clone();
    let article = Article::new(headers, source.body().into()).ok()?;
    Some((
        article,
        Pending {
            generation: receipt.generation.clone(),
            source_id: receipt.id.clone(),
            receipt,
            member,
            alias,
        },
    ))
}

impl<'a> Pending<'a> {
    // Consume on success or refusal. A current projection may have replaced
    // the displayed receipt while the same member stayed logged in.
    fn resolve(
        self,
        member: &Member,
        group: &str,
        references: &[&str],
        now: u64,
    ) -> Option<&'a str> {
        if !std::ptr::eq(member, self.member)
            || group != GROUP
            || references != [self.alias.as_str()]
            || self.generation != self.receipt.generation
            || self.source_id != self.receipt.id
        {
            return None;
        }
        current(self.receipt, member, now)?;
        Some(&self.receipt.id)
    }
}

fn unchanged(r: &Receipt) {
    for (endpoint, count) in [(&r.reader.endpoint, 0), (&r.publisher.endpoint, 1)] {
        let active = endpoint.active.as_ref().unwrap();
        assert!(active.pending.is_none());
        assert_eq!(endpoint.exports(), count);
    }
}

#[test]
fn original_projection_aliases_two_distinct_sources() {
    let mut a = Receipt::new();
    let mut b = Receipt::new();
    assert_ne!(a.id, b.id);
    assert_ne!(a.generation, b.generation);
    assert_eq!(
        a.article().unwrap().headers().message_id,
        b.article().unwrap().headers().message_id
    );
    unchanged(&a);
    unchanged(&b);
}

fn login(r: &mut Receipt, name: &str) -> Member {
    let site = &mut r.reader.endpoint.site;
    site.board.authenticate(name, &site.pass).unwrap()
}

#[test]
fn only_a_fresh_visible_alias_resolves_to_the_private_source() {
    let mut r = Receipt::new();
    let member = login(&mut r, "raven");
    let id = r.id.clone();
    let original = r.article_for(&member).unwrap();
    let (article, pending) = display(&mut r, &member, 0).unwrap();
    let wire = article.to_wire().unwrap();
    assert!(!wire.contains(&id));
    let parsed = Article::parse(wire.as_bytes()).unwrap();
    let alias = &parsed.headers().message_id;
    assert_ne!(alias, &original.headers().message_id);
    let mut expected = original.headers().clone();
    expected.message_id = alias.clone();
    assert_eq!(parsed.headers(), &expected);
    assert_eq!(parsed.body(), original.body());
    assert_eq!(
        pending.resolve(&member, GROUP, &[alias], EXPIRY - 1),
        Some(id.as_str())
    );
    unchanged(&r);
}

#[test]
fn ambiguity_other_group_other_member_and_new_login_are_refused() {
    let mut r = Receipt::new();
    let member = login(&mut r, "raven");
    let other = login(&mut r, "sysop");
    let reconnect = login(&mut r, "raven");
    assert!(r.article_for(&other).is_some());
    for case in 0..7 {
        let (article, pending) = display(&mut r, &member, 1).unwrap();
        let alias = article.headers().message_id.as_str();
        let denied = match case {
            0 => pending.resolve(&member, GROUP, &[], 1),
            1 => pending.resolve(&member, GROUP, &[alias, alias], 1),
            2 => pending.resolve(&member, GROUP, &["<receipt577@member.faction.invalid>"], 1),
            3 => pending.resolve(&member, "faction.local.r2", &[alias], 1),
            4 => pending.resolve(&other, GROUP, &[alias], 1),
            5 => pending.resolve(&reconnect, GROUP, &[alias], 1),
            _ => pending.resolve(&member, GROUP, &[alias, "<other@invalid>"], 1),
        };
        assert!(denied.is_none());
        unchanged(&r);
    }
}

#[test]
fn loss_expiry_revocation_and_observed_withdrawal_end_resolution() {
    for case in 0..4 {
        let mut r = Receipt::new();
        let member = login(&mut r, "raven");
        let (article, pending) = display(&mut r, &member, 0).unwrap();
        unchanged(pending.receipt);
        match case {
            0 => pending.receipt.reader.stop(),
            1 => (),
            2 => pending.receipt.set_member_status("raven", Status::Revoked),
            _ => {
                pending.receipt.publisher.endpoint.withdraw(0);
                pending.receipt.hide();
            }
        }
        let now = if case == 1 { EXPIRY } else { 1 };
        assert!(
            pending
                .resolve(&member, GROUP, &[&article.headers().message_id], now)
                .is_none()
        );
        assert!(display(&mut r, &member, now).is_none());
        if case < 2 {
            assert!(r.reader.off());
        } else {
            unchanged(&r);
        }
    }
}

#[test]
fn old_draft_cannot_resolve_after_a_fresh_invitation() {
    let mut old = Receipt::new();
    let first = login(&mut old, "raven");
    let (draft, pending) = display(&mut old, &first, 0).unwrap();
    pending.receipt.reader.stop();
    let stale = &draft.headers().message_id;
    assert!(pending.resolve(&first, GROUP, &[stale], 1).is_none());
    let mut new = Receipt::new();
    let member = login(&mut new, "raven");
    assert_ne!(old.generation, new.generation);
    let (article, current) = display(&mut new, &member, 0).unwrap();
    assert_ne!(stale, &article.headers().message_id);
    assert!(current.resolve(&member, GROUP, &[stale], 1).is_none());
    unchanged(&new);
}

// Exercise a replacement on the same boards while the member stays logged
// in. Move the stopped endpoints into fresh carriers without cloning a board.
fn reinvite(r: &mut Receipt) {
    use super::super::super::super::{boards, connect};
    r.reader.stop();
    r.publisher.stop();
    let (left, right, _guard) = boards();
    let mut a = std::mem::replace(&mut r.publisher.endpoint, left);
    let mut b = std::mem::replace(&mut r.reader.endpoint, right);
    connect(&mut a, &mut b);
    let mut publisher = Offline::new(a, [0x63; 16], 0);
    let mut reader = Offline::new(b, [0x63; 16], 0);
    let post = publisher.endpoint.site.post(BODY);
    assert!(publisher.endpoint.stage(post));
    publisher.prepare(0).unwrap();
    while publisher.pending() {
        reader.receive(0, &publisher.send(0, 64).unwrap()).unwrap();
    }
    let active = reader.endpoint.active.as_ref().unwrap();
    assert_ne!(active.publisher.generation(), &r.generation);
    assert_ne!(active.receipts[0].0, r.id);
    r.generation = active.publisher.generation().clone();
    r.id = active.receipts[0].0.clone();
    r.publisher = ReceiptEndpoint::Offline(publisher);
    r.reader = ReceiptEndpoint::Offline(reader);
}

#[test]
fn same_login_must_not_retarget_an_outstanding_draft() {
    let mut r = Receipt::new();
    let member = login(&mut r, "raven");
    let (article, pending) = display(&mut r, &member, 0).unwrap();
    reinvite(pending.receipt);
    assert!(pending.receipt.article_for(&member).is_some());
    let stale = &article.headers().message_id;
    assert!(pending.resolve(&member, GROUP, &[stale], 1).is_none());
    unchanged(&r);
}

// Keep the mapping with its receipt between commands. A weak handle cannot
// prolong a login or turn a new login into the one that saw the article.
#[cfg(bound_reader)]
pub(super) struct Display {
    member: std::rc::Weak<Member>,
    alias: String,
    generation: Generation,
    source_id: String,
}

#[cfg(bound_reader)]
impl Display {
    pub(super) fn alias_for(&self, receipt: &Receipt, member: &Member) -> Option<String> {
        (std::ptr::eq(self.member.upgrade()?.as_ref(), member)
            && self.generation == receipt.generation
            && self.source_id == receipt.id)
            .then(|| self.alias.clone())
    }
}

#[cfg(bound_reader)]
impl Receipt {
    #[cfg(local_followup)]
    pub(crate) fn check_local_only(&self) {
        unchanged(self);
        assert!(self.publisher.endpoint.visible().is_empty());
    }

    pub(crate) fn reader_alias(&self) -> Option<&str> {
        self.display.as_ref().map(|d| d.alias.as_str())
    }

    pub(crate) fn bind_reader(&mut self, member: &std::rc::Rc<Member>) -> Option<()> {
        if self.display.is_some() {
            return None;
        }
        let (_, pending) = display(self, member, 0)?;
        pending.receipt.display = Some(Display {
            member: std::rc::Rc::downgrade(member),
            alias: pending.alias,
            generation: pending.generation,
            source_id: pending.source_id,
        });
        Some(())
    }

    pub(crate) fn resolve_reader(&mut self, member: &Member, reference: &str) -> bool {
        let Some(saved) = self.display.take() else {
            return false;
        };
        if !self.sharing() {
            return false;
        }
        let Some(original) = saved.member.upgrade() else {
            return false;
        };
        unchanged(self);
        let pending = Pending {
            receipt: self,
            member: &original,
            alias: saved.alias,
            generation: saved.generation,
            source_id: saved.source_id,
        };
        let matched = pending.resolve(member, GROUP, &[reference], 0).is_some();
        unchanged(self);
        matched
    }
}
