use boetos_tasks::{
    MemoryRepository, Preferences, PreferencesPatch, PreferencesRepository, RepositoryError,
    SqliteRepository,
};
use rusqlite::Connection;
use serde_json::json;

#[tokio::test]
async fn memory_matches_preferences_contract() {
    contract(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_matches_preferences_contract() {
    let dir = tempfile::tempdir().unwrap();
    let repository = SqliteRepository::open(dir.path().join("tasks.sqlite"))
        .await
        .unwrap();
    contract(&repository).await;
}

async fn contract(store: &dyn PreferencesRepository) {
    let defaults = Preferences::default();
    assert_eq!(defaults.language, "es");
    assert_eq!(defaults.provider, json!({}));
    assert_eq!(defaults.shell, json!({}));
    assert_eq!(store.load().await.unwrap(), defaults);

    let updated = store
        .update(&PreferencesPatch {
            provider: Some(json!({ "id": "provider-a", "model": "model-1" })),
            ..PreferencesPatch::default()
        })
        .await
        .unwrap();
    assert_eq!(updated.language, "es");
    assert_eq!(updated.provider["model"], "model-1");

    // A patch changes only what it names.
    let updated = store
        .update(&PreferencesPatch {
            language: Some("en".into()),
            shell: Some(json!({ "avatar": { "monitor": 1 } })),
            ..PreferencesPatch::default()
        })
        .await
        .unwrap();
    assert_eq!(store.load().await.unwrap(), updated);
    assert_eq!(updated.language, "en");
    assert_eq!(updated.provider["id"], "provider-a");
    assert_eq!(updated.shell["avatar"]["monitor"], 1);
    assert_eq!(updated.retention, json!({}), "untouched sections stay");

    // Retention is opaque to this crate: it only checks shape and size.
    let updated = store
        .update(&PreferencesPatch {
            retention: Some(json!({ "keep_days": 30, "max_tasks": 200 })),
            ..PreferencesPatch::default()
        })
        .await
        .unwrap();
    assert_eq!(updated.retention["keep_days"], 30);

    for invalid in [
        PreferencesPatch {
            language: Some("  ".into()),
            ..PreferencesPatch::default()
        },
        PreferencesPatch {
            provider: Some(json!("text")),
            ..PreferencesPatch::default()
        },
        PreferencesPatch {
            shell: Some(json!({ "blob": "x".repeat(70_000) })),
            ..PreferencesPatch::default()
        },
        PreferencesPatch {
            retention: Some(json!([1, 2])),
            ..PreferencesPatch::default()
        },
    ] {
        assert!(matches!(
            store.update(&invalid).await,
            Err(RepositoryError::InvalidInput)
        ));
    }
    assert_eq!(
        store.load().await.unwrap(),
        updated,
        "rejected updates change nothing"
    );
}

#[tokio::test]
async fn sqlite_preferences_survive_reopening_and_tolerate_old_or_unknown_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let store = SqliteRepository::open(&path).await.unwrap();
        store
            .update(&PreferencesPatch {
                language: Some("en".into()),
                ..PreferencesPatch::default()
            })
            .await
            .unwrap();
    }
    // Older or foreign rows: an unknown key and a malformed section must not break loading.
    let raw = Connection::open(&path).unwrap();
    raw.execute(
        "INSERT INTO preference (key, value_json) VALUES ('future_setting', '{\"a\":1}')",
        [],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO preference (key, value_json) VALUES ('shell', '[1,2]')",
        [],
    )
    .unwrap();
    raw.execute(
        "INSERT INTO preference (key, value_json) VALUES ('retention', '{\"keep_days\":7}')",
        [],
    )
    .unwrap();
    drop(raw);

    let store = SqliteRepository::open(&path).await.unwrap();
    let loaded = store.load().await.unwrap();
    assert_eq!(loaded.language, "en");
    assert_eq!(loaded.provider, json!({}));
    assert_eq!(loaded.shell, json!({}));
    // A valid stored section loads even on hosts that never wrote it.
    assert_eq!(loaded.retention, json!({ "keep_days": 7 }));
}
