use super::*;

// The stop source observes an actual first atomic commit, rather than counting
// hook calls. An in-flight commit may complete; another entry must not begin.
#[tokio::test(flavor = "current_thread")]
async fn watch_stops_between_commits_and_keeps_canonical_partial_cursor() {
    let (owned, mut alice, mut bob, settings) = pair();
    bob.enable_archive(NOW).unwrap();
    bob.enable_read_tracking().unwrap();
    let first = alice
        .queue([81; 16], "first", "authenticated first", NOW, NOW)
        .unwrap();
    let second = alice
        .queue([82; 16], "second", "authenticated second", NOW, NOW)
        .unwrap();
    let canonical = owned.0.join("bob/mail.fkv");
    let original = fs::read(&canonical).unwrap();
    let mut channel = MamScript::new(vec![first.clone(), second.clone()]);
    let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
    let allowed = || fs::read(&canonical).unwrap() == original;
    assert!(
        catch_up_checked(&mut bob, &settings, &mut channel, ready, &allowed)
            .await
            .is_err()
    );
    assert_eq!(bob.history().unwrap().len(), 1);
    assert_eq!(bob.read_summary().unwrap().unread, Some(1));
    assert_eq!(
        bob.archive_checkpoint(NOW).unwrap().after.as_deref(),
        Some("item1")
    );
    assert_eq!(channel.sent.len(), 1);
    drop(bob);
    let mut bob = CheckpointVault::unlock(
        crate::mail_vault::Store::at(&owned.0.join("bob"), false).unwrap(),
        PASS,
        false,
    )
    .unwrap();
    assert_eq!(bob.history().unwrap()[0].subject.as_str(), "first");
    // Ordinary manual CatchUp retains its existing unconditional continuation.
    let mut manual = MamScript::new(vec![first, second]);
    manual.offset = 1;
    let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
    let report = catch_up(&mut bob, &settings, &mut manual, ready)
        .await
        .unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.duplicates, 1);
    assert_eq!(bob.history().unwrap().len(), 2);
    assert_eq!(
        bob.archive_checkpoint(NOW).unwrap().after.as_deref(),
        Some("item3")
    );
}
