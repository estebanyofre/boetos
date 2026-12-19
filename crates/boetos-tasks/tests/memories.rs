use boetos_tasks::{
    DAY_SECS, MemoryCategory, MemoryDraft, Origin, RepositoryError, SqliteRepository,
};

async fn repo() -> (SqliteRepository, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let repo = SqliteRepository::open(dir.path().join("t.sqlite"))
        .await
        .unwrap();
    (repo, dir)
}

fn draft(title: &str, keep_days: Option<u32>) -> MemoryDraft {
    MemoryDraft {
        category: MemoryCategory::Preference,
        title: title.into(),
        content: format!("Detalle de {title}"),
        keep_days,
        source_conversation_id: Some("chat-1".into()),
    }
}

const T0: u64 = 1_800_000_000;

#[tokio::test]
async fn a_memory_keeps_its_category_origin_and_source_chat() {
    let (repo, _dir) = repo().await;
    let m = repo
        .create_memory(draft("Usa voseo", None), Origin::Agent, T0)
        .await
        .unwrap();
    assert_eq!(m.category, MemoryCategory::Preference);
    assert_eq!((m.origin, m.expires_at), (Origin::Agent, None));
    assert_eq!(m.source_conversation_id.as_deref(), Some("chat-1"));
    let found = repo.memory(m.id.clone(), T0).await.unwrap();
    assert_eq!(found, m);
}

#[tokio::test]
async fn the_minimum_lifetime_is_thirty_days() {
    let (repo, _dir) = repo().await;
    for days in [0, 1, 29] {
        let err = repo
            .create_memory(draft("corta", Some(days)), Origin::User, T0)
            .await
            .unwrap_err();
        assert!(matches!(err, RepositoryError::InvalidInput), "{days} días");
    }
    let m = repo
        .create_memory(draft("justa", Some(30)), Origin::User, T0)
        .await
        .unwrap();
    assert_eq!(m.expires_at, Some(T0 + 30 * DAY_SECS));
    // Acortar por debajo del mínimo también se rechaza; alargar o hacer permanente sí.
    assert!(matches!(
        repo.set_memory_keep(m.id.clone(), Some(10)).await,
        Err(RepositoryError::InvalidInput)
    ));
    repo.set_memory_keep(m.id.clone(), Some(90)).await.unwrap();
    assert_eq!(
        repo.memory(m.id.clone(), T0).await.unwrap().expires_at,
        Some(T0 + 90 * DAY_SECS)
    );
    repo.set_memory_keep(m.id.clone(), None).await.unwrap();
    assert_eq!(repo.memory(m.id, T0).await.unwrap().expires_at, None);
}

#[tokio::test]
async fn expired_memories_disappear_and_are_purged_with_their_links() {
    let (repo, _dir) = repo().await;
    let temp = repo
        .create_memory(draft("temporal", Some(30)), Origin::User, T0)
        .await
        .unwrap();
    let keep = repo
        .create_memory(draft("permanente", None), Origin::User, T0)
        .await
        .unwrap();
    repo.link_memories(temp.id.clone(), keep.id.clone(), "depende de".into(), T0)
        .await
        .unwrap();
    let later = T0 + 31 * DAY_SECS;
    let live = repo.memories(None, None, 50, later).await.unwrap();
    assert_eq!(
        live.iter().map(|m| m.title.as_str()).collect::<Vec<_>>(),
        ["permanente"]
    );
    assert!(repo.memory_links(later).await.unwrap().is_empty());
    assert!(matches!(
        repo.memory(temp.id.clone(), later).await,
        Err(RepositoryError::NotFound)
    ));
    assert_eq!(repo.purge_expired_memories(later).await.unwrap(), 1);
    assert_eq!(repo.purge_expired_memories(later).await.unwrap(), 0);
    assert_eq!(repo.memories(None, None, 50, T0).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_agent_cannot_forget_a_young_memory_but_the_person_always_can() {
    let (repo, _dir) = repo().await;
    let m = repo
        .create_memory(draft("joven", None), Origin::Agent, T0)
        .await
        .unwrap();
    let day = T0 + DAY_SECS;
    assert!(matches!(
        repo.delete_memory(m.id.clone(), Origin::Agent, day).await,
        Err(RepositoryError::InvalidInput)
    ));
    assert_eq!(repo.memories(None, None, 10, day).await.unwrap().len(), 1);
    repo.delete_memory(m.id.clone(), Origin::Agent, T0 + 30 * DAY_SECS)
        .await
        .unwrap();
    let again = repo
        .create_memory(draft("otra", None), Origin::Agent, T0)
        .await
        .unwrap();
    repo.delete_memory(again.id, Origin::User, day)
        .await
        .unwrap();
    assert!(repo.memories(None, None, 10, day).await.unwrap().is_empty());
}

#[tokio::test]
async fn filters_by_category_and_text_treat_wildcards_literally() {
    let (repo, _dir) = repo().await;
    repo.create_memory(draft("Prefiere 100% claro", None), Origin::User, T0)
        .await
        .unwrap();
    let mut person = draft("Ana, la diseñadora", None);
    person.category = MemoryCategory::Person;
    repo.create_memory(person, Origin::User, T0 + 1)
        .await
        .unwrap();
    let people = repo
        .memories(Some(MemoryCategory::Person), None, 10, T0)
        .await
        .unwrap();
    assert_eq!(people.len(), 1);
    let found = repo
        .memories(None, Some("100%".into()), 10, T0)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert!(
        repo.memories(None, Some("%".into()), 10, T0)
            .await
            .unwrap()
            .len()
            == 1,
        "el % es literal"
    );
    assert_eq!(
        repo.memories(None, Some("diseñadora".into()), 10, T0)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn links_are_validated_idempotent_and_removed_with_their_memory() {
    let (repo, _dir) = repo().await;
    let a = repo
        .create_memory(draft("a", None), Origin::User, T0)
        .await
        .unwrap();
    let b = repo
        .create_memory(draft("b", None), Origin::User, T0)
        .await
        .unwrap();
    assert!(matches!(
        repo.link_memories(a.id.clone(), a.id.clone(), "x".into(), T0)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(matches!(
        repo.link_memories(a.id.clone(), b.id.clone(), "  ".into(), T0)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(matches!(
        repo.link_memories(a.id.clone(), "nope".into(), "x".into(), T0)
            .await,
        Err(RepositoryError::NotFound)
    ));
    repo.link_memories(a.id.clone(), b.id.clone(), "contradice".into(), T0)
        .await
        .unwrap();
    repo.link_memories(a.id.clone(), b.id.clone(), "contradice".into(), T0)
        .await
        .unwrap();
    assert_eq!(repo.memory_links(T0).await.unwrap().len(), 1);
    repo.delete_memory(b.id.clone(), Origin::User, T0)
        .await
        .unwrap();
    assert!(repo.memory_links(T0).await.unwrap().is_empty());
}

#[tokio::test]
async fn invalid_text_is_rejected() {
    let (repo, _dir) = repo().await;
    let mut bad = draft("  ", None);
    assert!(matches!(
        repo.create_memory(bad.clone(), Origin::User, T0).await,
        Err(RepositoryError::InvalidInput)
    ));
    bad.title = "ok".into();
    bad.content = "x".repeat(4001);
    assert!(matches!(
        repo.create_memory(bad, Origin::User, T0).await,
        Err(RepositoryError::InvalidInput)
    ));
}
