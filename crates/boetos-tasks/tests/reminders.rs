use boetos_tasks::{RepositoryError, SqliteRepository};

#[tokio::test]
async fn a_reminder_waits_fires_once_and_can_be_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteRepository::open(&dir.path().join("t.db"))
        .await
        .unwrap();
    let later = db
        .create_reminder(" Trámite ".into(), 2_000_000, 10)
        .await
        .unwrap();
    let soon = db
        .create_reminder("Antes".into(), 1_000_000, 10)
        .await
        .unwrap();
    assert_eq!(later.text, "Trámite");
    assert_eq!(
        db.pending_reminders().await.unwrap(),
        [soon.clone(), later.clone()]
    );
    assert_eq!(db.claim_due_reminder(999_999).await.unwrap(), (None, 0));
    assert_eq!(
        db.claim_due_reminder(1_000_000).await.unwrap(),
        (Some(soon.clone()), 0)
    );
    db.finish_reminder(soon.id, true, 1_000_000).await.unwrap();
    assert_eq!(db.claim_due_reminder(1_000_000).await.unwrap(), (None, 0));
    assert!(matches!(
        db.cancel_reminder(soon.id).await,
        Err(RepositoryError::NotFound)
    ));
    db.cancel_reminder(later.id).await.unwrap();
    assert!(db.open_reminders().await.unwrap().is_empty());
    for bad in ["  ".to_owned(), "x".repeat(241)] {
        assert!(matches!(
            db.create_reminder(bad, 1, 1).await,
            Err(RepositoryError::InvalidInput)
        ));
    }
}

#[tokio::test]
async fn what_could_not_ring_stays_visible_and_never_rings_twice() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let db = SqliteRepository::open(&path).await.unwrap();
    let day = 24 * 3600;
    let old = db.create_reminder("Viejo".into(), 1_000, 10).await.unwrap();
    let failed = db
        .create_reminder("Falla".into(), day * 2, 10)
        .await
        .unwrap();
    let cut = db
        .create_reminder("Corte".into(), day * 2 + 1, 10)
        .await
        .unwrap();
    let next = db
        .create_reminder("Luego".into(), day * 9, 10)
        .await
        .unwrap();

    // Más de un día tarde: no suena. El siguiente sí, con su hora original.
    let now = day * 2 + 600;
    assert_eq!(
        db.claim_due_reminder(now).await.unwrap(),
        (Some(failed.clone()), 1)
    );
    db.finish_reminder(failed.id, false, now).await.unwrap();
    assert_eq!(
        db.claim_due_reminder(now).await.unwrap(),
        (Some(cut.clone()), 0)
    );

    // La app se cierra antes de confirmar: al volver no suena de nuevo y queda a la vista.
    drop(db);
    let db = SqliteRepository::open(&path).await.unwrap();
    assert_eq!(db.claim_due_reminder(now).await.unwrap(), (None, 1));
    let open = db.open_reminders().await.unwrap();
    assert_eq!(
        open.iter().map(|r| (r.id, r.lost)).collect::<Vec<_>>(),
        [
            (old.id, true),
            (failed.id, true),
            (cut.id, true),
            (next.id, false)
        ]
    );
    assert_eq!(db.pending_reminders().await.unwrap(), [next]);

    // Un perdido se descarta.
    db.cancel_reminder(old.id).await.unwrap();
    assert_eq!(db.open_reminders().await.unwrap().len(), 3);
}

#[tokio::test]
async fn retention_counts_and_deletes_only_rung_or_lost() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteRepository::open(&dir.path().join("t.db"))
        .await
        .unwrap();
    let rung = db.create_reminder("Sonó".into(), 100, 10).await.unwrap();
    let lost = db.create_reminder("Perdido".into(), 200, 10).await.unwrap();
    db.create_reminder("Pendiente".into(), 9_000, 10)
        .await
        .unwrap();
    db.finish_reminder(rung.id, true, 300).await.unwrap();
    db.finish_reminder(lost.id, false, 300).await.unwrap();

    assert!(db.history_before(300).await.unwrap().is_empty());
    assert_eq!(db.history_before(10_000).await.unwrap().reminders, 2);
    assert_eq!(db.purge_runs_before(10_000, 10).await.unwrap().reminders, 2);
    assert_eq!(db.open_reminders().await.unwrap().len(), 1);
}
