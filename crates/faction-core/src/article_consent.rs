//! Local consent for one invited discussion destination. No listener or peer authentication.
use super::*;
use faction_articles::{Article, Headers};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

#[cfg(test)]
mod tests;

const LIMIT: usize = 16;
const LIFETIME: Duration = Duration::from_secs(300);
const MAX_WIRE: usize = 4096;

/// An opaque subscription generation. A peer's display name is never a credential.
pub struct Invitation(String);

pub(super) struct Subscription {
    generation: String,
    operator: Session,
    room: i64,
    floor: i64,
    label: String,
    peer: [u8; 16],
    held: BTreeSet<i64>,
    grants: BTreeMap<i64, Grant>,
}

struct Grant {
    id: String,
    epoch: i64,
    started: Instant,
}

/// Show all four fields to the author before requesting explicit consent.
/// The decoded text is untrusted. Use the terminal's inert text renderer.
pub struct Preview {
    label: String,
    peer: [u8; 16],
    generation: String,
    post: i64,
    member: i64,
    binding: Option<roaming::Provenance>,
    epoch: i64,
    started: Instant,
    id: String,
    article: Article,
}

impl Preview {
    pub fn peer(&self) -> (&str, [u8; 16]) {
        (&self.label, self.peer)
    }
    pub fn warning(&self) -> &'static str {
        "Both operators can read this article. Recipients can retain copies after withdrawal."
    }
    pub fn headers(&self) -> &Headers {
        self.article.headers()
    }
    pub fn body(&self) -> &str {
        self.article.body()
    }
}

/// An explicit grant for the exact preview. Never serialized or accepted as peer input.
pub struct Consent(Preview);

impl Subscription {
    fn matches(&self, invite: &Invitation) -> Result<()> {
        if self.generation != invite.0 {
            return Err(Error::Denied);
        }
        Ok(())
    }

    fn project(
        &self,
        tx: &Transaction<'_>,
        author: &Session,
        post: i64,
        id: &str,
    ) -> Result<Article> {
        current(tx, &self.operator.board, &self.operator, true, true)?;
        current(tx, &self.operator.board, author, true, false)?;
        if post <= self.floor
            || self.held.contains(&post)
            || !tx
                .prepare(
                    "SELECT 1 FROM posts p JOIN rooms r ON r.id=p.room_id
                     WHERE p.id=?1 AND p.room_id=?2 AND p.author_id=?3 AND p.reply_to IS NULL",
                )?
                .exists(params![post, self.room, author.member])?
        {
            return Err(Error::Denied);
        }
        let local = room_article::project(tx, author, post)?;
        let mut h = local.headers().clone();
        // Inspect decoded fields before MIME folding or encoding. There is no
        // authorized mapping for local reply IDs or generated local subjects.
        if h.subject == format!("Message #{post}")
            || !h.references.is_empty()
            || [h.subject.as_str(), local.body()]
                .iter()
                .any(|s| s.to_ascii_lowercase().contains("faction-file:"))
        {
            return Err(Error::Denied);
        }
        h.message_id = format!("<{id}@origin.invalid>");
        h.from = format!("author-{id}@origin.invalid");
        h.newsgroups = vec!["faction.invited".into()];
        h.path = "origin.invalid!not-for-mail".into();
        Article::new(h, local.body().into())
            .map_err(|_| Error::Invalid("unsupported invited article"))
    }

    fn check(&self, tx: &Transaction<'_>, author: &Session, preview: &Preview) -> Result<()> {
        if preview.generation != self.generation
            || preview.peer != self.peer
            || preview.member != author.member
            || preview.binding != author.roaming
            || preview.epoch != author.epoch
            || preview.started.elapsed() >= LIFETIME
            || self.project(tx, author, preview.post, &preview.id)? != preview.article
        {
            return Err(Error::Denied);
        }
        Ok(())
    }
}

fn wire(article: &Article) -> Result<String> {
    article
        .to_wire()
        .ok()
        .filter(|s| s.len() <= MAX_WIRE)
        .ok_or(Error::Invalid("invited article exceeds wire profile"))
}

impl Board {
    /// Configure one transient room and public peer identifier. A real reader
    /// must independently authenticate the peer against this configuration.
    pub fn invite_room(
        &mut self,
        sysop: &Session,
        room: i64,
        label: &str,
        peer: [u8; 16],
    ) -> Result<Invitation> {
        let tx = self.db.transaction()?;
        current(&tx, &self.identity, sysop, true, true)?;
        if self.invitation.is_some()
            || peer == [0; 16]
            || !(1..=32).contains(&label.len())
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::Denied);
        }
        // One indexed seek on room_posts(room_id,id), even for a long history.
        let floor = tx.query_row(
            "SELECT COALESCE((SELECT id FROM posts WHERE room_id=?1 ORDER BY id DESC LIMIT 1),0)
             FROM rooms WHERE id=?1", [room], |r| r.get(0)
        ).optional()?.ok_or(Error::NotFound)?;
        let generation = request_id()?;
        self.invitation = Some(Subscription {
            generation: generation.clone(),
            operator: Session { ..*sysop },
            room,
            floor,
            label: label.into(),
            peer,
            held: BTreeSet::new(),
            grants: BTreeMap::new(),
        });
        Ok(Invitation(generation))
    }

    pub fn remove_invitation(&mut self, sysop: &Session, invite: &Invitation) -> Result<()> {
        let tx = self.db.transaction()?;
        current(&tx, &self.identity, sysop, true, true)?;
        self.invitation
            .as_ref()
            .ok_or(Error::Denied)?
            .matches(invite)?;
        self.invitation = None;
        Ok(())
    }

    /// Moderation lasts for this invitation. A replacement excludes all earlier posts.
    pub fn hold_article(&mut self, sysop: &Session, invite: &Invitation, post: i64) -> Result<()> {
        let tx = self.db.transaction()?;
        current(&tx, &self.identity, sysop, true, true)?;
        let sub = self.invitation.as_mut().ok_or(Error::Denied)?;
        sub.matches(invite)?;
        if post <= sub.floor
            || !tx
                .prepare("SELECT 1 FROM posts WHERE id=?1 AND room_id=?2")?
                .exists(params![post, sub.room])?
        {
            return Err(Error::Denied);
        }
        if sub.held.len() == LIMIT && !sub.held.contains(&post) {
            return Err(Error::Invalid(
                "hold limit reached; remove invitation to stop all sharing",
            ));
        }
        sub.held.insert(post);
        sub.grants.remove(&post);
        Ok(())
    }

    pub fn preview_article(
        &mut self,
        author: &Session,
        invite: &Invitation,
        post: i64,
    ) -> Result<Preview> {
        let sub = self.invitation.as_ref().ok_or(Error::Denied)?;
        sub.matches(invite)?;
        let tx = self.db.transaction()?;
        let id = request_id()?;
        let article = sub.project(&tx, author, post, &id)?;
        wire(&article)?;
        Ok(Preview {
            generation: sub.generation.clone(),
            label: sub.label.clone(),
            peer: sub.peer,
            post,
            member: author.member,
            binding: author.roaming,
            epoch: author.epoch,
            started: Instant::now(),
            id,
            article,
        })
    }

    /// Call only on an affirmative answer. Dropping a preview grants nothing.
    pub fn consent_article(
        &mut self,
        author: &Session,
        invite: &Invitation,
        preview: Preview,
    ) -> Result<Consent> {
        let sub = self.invitation.as_mut().ok_or(Error::Denied)?;
        sub.matches(invite)?;
        let tx = self.db.transaction()?;
        sub.check(&tx, author, &preview)?;
        sub.grants.retain(|_, g| g.started.elapsed() < LIFETIME);
        if let Some(active) = sub.grants.get(&preview.post) {
            if active.epoch == author.epoch {
                return Err(Error::RequestConflict);
            }
        } else if sub.grants.len() == LIMIT {
            return Err(Error::Denied);
        }
        sub.grants.insert(
            preview.post,
            Grant {
                id: preview.id.clone(),
                epoch: author.epoch,
                started: preview.started,
            },
        );
        Ok(Consent(preview))
    }

    pub fn withdraw_article(
        &mut self,
        author: &Session,
        invite: &Invitation,
        post: i64,
    ) -> Result<()> {
        let sub = self.invitation.as_mut().ok_or(Error::Denied)?;
        sub.matches(invite)?;
        let tx = self.db.transaction()?;
        current(&tx, &self.identity, author, true, false)?;
        if !tx
            .prepare("SELECT 1 FROM posts WHERE id=?1 AND room_id=?2 AND author_id=?3")?
            .exists(params![post, sub.room, author.member])?
        {
            return Err(Error::Denied);
        }
        sub.grants.remove(&post);
        Ok(())
    }

    /// Revalidate in one snapshot at handoff. No queue, network or read-cursor effect.
    pub fn invited_article(
        &mut self,
        author: &Session,
        invite: &Invitation,
        consent: &Consent,
    ) -> Result<String> {
        let sub = self.invitation.as_ref().ok_or(Error::Denied)?;
        sub.matches(invite)?;
        let preview = &consent.0;
        if sub
            .grants
            .get(&preview.post)
            .is_none_or(|g| g.id != preview.id)
        {
            return Err(Error::Denied);
        }
        let tx = self.db.transaction()?;
        sub.check(&tx, author, preview)?;
        wire(&preview.article)
    }
}
