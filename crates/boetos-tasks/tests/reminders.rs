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
    assert!(db.take_due_reminders(999_999).await.unwrap().is_empty());
    assert_eq!(
        db.take_due_reminders(1_000_000).await.unwrap(),
        std::slice::from_ref(&soon)
    );
    assert!(db.take_due_reminders(1_000_000).await.unwrap().is_empty());
    assert!(matches!(
        db.cancel_reminder(soon.id).await,
        Err(RepositoryError::NotFound)
    ));
    db.cancel_reminder(later.id).await.unwrap();
    assert!(db.pending_reminders().await.unwrap().is_empty());

    // Vencido hace más de un día: no suena, pero deja de estar pendiente.
    db.create_reminder("Viejo".into(), 1_000, 10).await.unwrap();
    assert!(db.take_due_reminders(1_000_000).await.unwrap().is_empty());
    assert!(db.pending_reminders().await.unwrap().is_empty());
    for bad in ["  ".to_owned(), "x".repeat(241)] {
        assert!(matches!(
            db.create_reminder(bad, 1, 1).await,
            Err(RepositoryError::InvalidInput)
        ));
    }
}
