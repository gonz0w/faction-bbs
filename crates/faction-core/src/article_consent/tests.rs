use super::*;
use std::os::unix::fs::DirBuilderExt;

#[test]
fn expiry_covers_the_preview_and_does_not_slide_on_retry() {
    let path = std::env::temp_dir().join(format!("faction473-OWNED-{}", request_id().unwrap()));
    fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
    struct Owned(std::path::PathBuf);
    impl Drop for Owned {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
            assert!(!self.0.exists());
        }
    }
    let dir = Owned(path);
    let mut b = Board::open(&dir.0.join("board")).unwrap();
    let secret = request_id().unwrap();
    b.bootstrap("sysop", &secret).unwrap();
    let s = b.authenticate("sysop", &secret).unwrap();
    let invite = b.invite_room(&s, 1, "harbor", [1; 16]).unwrap();
    let id = b
        .post_article(
            &s,
            1,
            &request_id().unwrap(),
            PostDraft {
                subject: "Bounded",
                body: "exact",
                reply_to: None,
            },
        )
        .unwrap()
        .id;
    let mut p = b.preview_article(&s, &invite, id).unwrap();
    p.started -= Duration::from_secs(300);
    assert!(b.consent_article(&s, &invite, p).is_err());
    let p = b.preview_article(&s, &invite, id).unwrap();
    let mut grant = b.consent_article(&s, &invite, p).unwrap();
    b.invited_article(&s, &invite, &grant).unwrap();
    grant.0.started -= Duration::from_secs(300);
    assert!(b.invited_article(&s, &invite, &grant).is_err());
}

#[test]
fn wire_budget_counts_the_encoded_body_and_headers() {
    let headers = Headers {
        message_id: "<test@origin.invalid>".into(),
        from: "author@origin.invalid".into(),
        date: "02 Mar 2026 12:00:00 +0000".into(),
        subject: "Limit".into(),
        newsgroups: vec!["faction.invited".into()],
        path: "origin.invalid!not-for-mail".into(),
        references: vec![],
    };
    let article = Article::new(headers, "=".repeat(1400)).unwrap();
    assert!(article.to_wire().unwrap().len() > 4096);
    assert!(wire(&article).is_err());
}
