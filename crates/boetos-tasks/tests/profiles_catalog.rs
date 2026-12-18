use boetos_tasks::{
    CatalogItem, CatalogKind, CatalogRepository, MemoryRepository, ModelOption, Profile,
    ProfileCatalogStore, ProfileKind, ProfileRepository, ReasoningLevel, RepositoryError,
    SqliteRepository,
};

fn catalog() -> Vec<ModelOption> {
    vec![ModelOption {
        provider_id: "ollama".into(),
        model: "qwen3".into(),
        reasoning: vec![
            ReasoningLevel::Low,
            ReasoningLevel::Medium,
            ReasoningLevel::High,
        ],
    }]
}

fn permanent(id: &str) -> Profile {
    Profile {
        id: id.into(),
        name: "Revisor".into(),
        kind: ProfileKind::Permanent,
        provider_id: "ollama".into(),
        model: "qwen3".into(),
        reasoning: ReasoningLevel::Medium,
        prompt: None,
        expires_at: None,
    }
}

fn temporary(id: &str, expires_at: u64) -> Profile {
    Profile {
        kind: ProfileKind::Temporary,
        prompt: Some("Revisá solo el diff adjunto.".into()),
        expires_at: Some(expires_at),
        ..permanent(id)
    }
}

fn item(id: &str, kind: CatalogKind) -> CatalogItem {
    CatalogItem {
        id: id.into(),
        name: id.into(),
        kind,
        version: "1.0.0".into(),
        read_only: kind == CatalogKind::McpServer,
    }
}

#[tokio::test]
async fn memory_matches_profile_catalog_contract() {
    contract(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_matches_profile_catalog_contract() {
    let dir = tempfile::tempdir().unwrap();
    let repository = SqliteRepository::open(dir.path().join("tasks.sqlite"))
        .await
        .unwrap();
    contract(&repository).await;
}

/// Both ports must enforce the same admission rules as `ProfileStore` and
/// `CatalogStore`, mapped to `RepositoryError`.
async fn contract(store: &dyn ProfileCatalogStore) {
    let now = 1_000;

    // Admission rules of custom profiles.
    store
        .add_profile(&permanent("revisor"), &catalog(), now)
        .await
        .unwrap();
    assert!(
        matches!(
            store
                .add_profile(&permanent("revisor"), &catalog(), now)
                .await,
            Err(RepositoryError::RequestConflict)
        ),
        "a duplicate id is a conflict"
    );
    let mut predefined = permanent("predefined-rapido");
    predefined.kind = ProfileKind::Predefined;
    assert!(
        matches!(
            store.add_profile(&predefined, &catalog(), now).await,
            Err(RepositoryError::InvalidInput)
        ),
        "predefined profiles are derived, never stored"
    );
    let mut rogue = permanent("rogue");
    rogue.model = "sin-evaluar".into();
    assert!(matches!(
        store.add_profile(&rogue, &catalog(), now).await,
        Err(RepositoryError::InvalidInput)
    ));
    let restricted = vec![ModelOption {
        provider_id: "ollama".into(),
        model: "qwen3-mini".into(),
        reasoning: vec![ReasoningLevel::Medium],
    }];
    let mut ambitious = permanent("ambicioso");
    ambitious.model = "qwen3-mini".into();
    ambitious.reasoning = ReasoningLevel::High;
    assert!(matches!(
        store.add_profile(&ambitious, &restricted, now).await,
        Err(RepositoryError::InvalidInput)
    ));
    let mut bare = temporary("bare", 2_000);
    bare.prompt = None;
    assert!(matches!(
        store.add_profile(&bare, &catalog(), now).await,
        Err(RepositoryError::InvalidInput)
    ));
    let mut open_ended = temporary("open", 2_000);
    open_ended.expires_at = None;
    assert!(matches!(
        store.add_profile(&open_ended, &catalog(), now).await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(matches!(
        store
            .add_profile(&temporary("pasado", 500), &catalog(), now)
            .await,
        Err(RepositoryError::InvalidInput)
    ));

    // A valid temporary is listed and selectable until it expires.
    store
        .add_profile(&temporary("temporal", 2_000), &catalog(), now)
        .await
        .unwrap();
    assert_eq!(store.list_profiles(now).await.unwrap().len(), 2);
    let selected = store
        .select_profile("temporal", &catalog(), now)
        .await
        .unwrap();
    assert_eq!(selected.expires_at, Some(2_000));
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_000).await,
        Err(RepositoryError::InvalidInput)
    ));

    // Listing past the deadline prunes the expired temporary.
    assert_eq!(store.list_profiles(2_000).await.unwrap().len(), 1);
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_000).await,
        Err(RepositoryError::NotFound)
    ));
    // The freed id admits a new profile with a future deadline.
    store
        .add_profile(&temporary("temporal", 3_000), &catalog(), 2_100)
        .await
        .unwrap();

    // Update rules: identity and kind are immutable, replacements are validated.
    let mut renamed = permanent("revisor");
    renamed.id = "otro".into();
    assert!(matches!(
        store
            .update_profile("revisor", &renamed, &catalog(), now)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(matches!(
        store
            .update_profile("revisor", &temporary("revisor", 5_000), &catalog(), now)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(matches!(
        store
            .update_profile("missing", &permanent("missing"), &catalog(), now)
            .await,
        Err(RepositoryError::NotFound)
    ));
    let mut refined = permanent("revisor");
    refined.reasoning = ReasoningLevel::High;
    refined.name = "Revisor fino".into();
    store
        .update_profile("revisor", &refined, &catalog(), now)
        .await
        .unwrap();
    assert_eq!(
        store
            .select_profile("revisor", &catalog(), now)
            .await
            .unwrap()
            .reasoning,
        ReasoningLevel::High
    );
    let mut rogue_replacement = permanent("revisor");
    rogue_replacement.model = "sin-evaluar".into();
    assert!(
        matches!(
            store
                .update_profile("revisor", &rogue_replacement, &catalog(), now)
                .await,
            Err(RepositoryError::InvalidInput)
        ),
        "a rejected replacement leaves the stored profile intact"
    );
    assert_eq!(
        store
            .select_profile("revisor", &catalog(), now)
            .await
            .unwrap()
            .model,
        "qwen3"
    );
    store.remove_profile("temporal").await.unwrap();
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_100).await,
        Err(RepositoryError::NotFound)
    ));
    assert!(matches!(
        store.remove_profile("missing").await,
        Err(RepositoryError::NotFound)
    ));

    // Catalog: registration, assignment, effective use and revocation.
    store
        .register_item(&item("fs-mcp", CatalogKind::McpServer))
        .await
        .unwrap();
    store
        .register_item(&item("pdf-skill", CatalogKind::Skill))
        .await
        .unwrap();
    assert!(matches!(
        store
            .register_item(&item("fs-mcp", CatalogKind::Skill))
            .await,
        Err(RepositoryError::RequestConflict)
    ));
    assert_eq!(store.catalog_items().await.unwrap().len(), 2);
    assert!(matches!(
        store.assign_item("revisor", "nope").await,
        Err(RepositoryError::NotFound)
    ));
    store.assign_item("revisor", "fs-mcp").await.unwrap();
    store.assign_item("revisor", "fs-mcp").await.unwrap();
    // Assignments also reach predefined profiles, which are never stored.
    store
        .assign_item("predefined-rapido", "pdf-skill")
        .await
        .unwrap();
    assert!(store.is_item_allowed("revisor", "fs-mcp").await.unwrap());
    assert!(
        !store
            .is_item_allowed("otro-perfil", "fs-mcp")
            .await
            .unwrap()
    );
    let effective = store.effective_items("revisor").await.unwrap();
    assert_eq!(effective.len(), 1);
    assert_eq!(effective[0].id, "fs-mcp");
    assert!(store.revoke_item("revisor", "fs-mcp").await.unwrap());
    assert!(!store.revoke_item("revisor", "fs-mcp").await.unwrap());
    assert!(!store.is_item_allowed("revisor", "fs-mcp").await.unwrap());
    assert!(store.effective_items("revisor").await.unwrap().is_empty());
    store.assign_item("p2", "fs-mcp").await.unwrap();
    store.assign_item("p3", "fs-mcp").await.unwrap();
    assert_eq!(store.revoke_item_everywhere("fs-mcp").await.unwrap(), 2);
    assert!(!store.is_item_allowed("p2", "fs-mcp").await.unwrap());
    assert!(
        store
            .is_item_allowed("predefined-rapido", "pdf-skill")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn sqlite_profiles_catalog_and_assignments_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let store = SqliteRepository::open(&path).await.unwrap();
        store
            .add_profile(&permanent("revisor"), &catalog(), 1_000)
            .await
            .unwrap();
        store
            .add_profile(&temporary("temporal", 5_000), &catalog(), 1_000)
            .await
            .unwrap();
        store
            .register_item(&item("fs-mcp", CatalogKind::McpServer))
            .await
            .unwrap();
        store.assign_item("revisor", "fs-mcp").await.unwrap();
        store
            .assign_item("predefined-rapido", "fs-mcp")
            .await
            .unwrap();
    }
    let store = SqliteRepository::open(&path).await.unwrap();
    let listed = store.list_profiles(2_000).await.unwrap();
    assert_eq!(listed.len(), 2, "nothing is lost across a restart");
    let selected = store
        .select_profile("temporal", &catalog(), 2_000)
        .await
        .unwrap();
    assert_eq!(selected.expires_at, Some(5_000));
    assert!(store.is_item_allowed("revisor", "fs-mcp").await.unwrap());
    assert!(
        store
            .is_item_allowed("predefined-rapido", "fs-mcp")
            .await
            .unwrap()
    );
    let effective = store.effective_items("revisor").await.unwrap();
    assert!(effective[0].read_only);
}

#[tokio::test]
async fn sqlite_expired_temporaries_stop_being_usable_and_free_their_id() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let store = SqliteRepository::open(&path).await.unwrap();
        store
            .add_profile(&permanent("revisor"), &catalog(), 1_000)
            .await
            .unwrap();
        store
            .add_profile(&temporary("temporal", 2_000), &catalog(), 1_000)
            .await
            .unwrap();
    }
    let store = SqliteRepository::open(&path).await.unwrap();
    // Before any listing the row is still there: selecting it at the deadline fails.
    store
        .register_item(&item("pdf", CatalogKind::Skill))
        .await
        .unwrap();
    store.assign_item("temporal", "pdf").await.unwrap();
    drop(store);
    let store = SqliteRepository::open(&path).await.unwrap();
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_000).await,
        Err(RepositoryError::InvalidInput)
    ));
    // Listing prunes it; afterwards it is unknown and its id is reusable.
    let listed = store.list_profiles(2_000).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_000).await,
        Err(RepositoryError::NotFound)
    ));
    store
        .add_profile(&temporary("temporal", 3_000), &catalog(), 2_100)
        .await
        .unwrap();
    assert_eq!(store.list_profiles(2_100).await.unwrap().len(), 2);
    assert!(!store.is_item_allowed("temporal", "pdf").await.unwrap());
    store.assign_item("temporal", "pdf").await.unwrap();
    store.remove_profile("temporal").await.unwrap();
    assert!(!store.is_item_allowed("temporal", "pdf").await.unwrap());
}

#[tokio::test]
async fn sqlite_revocations_are_durable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let store = SqliteRepository::open(&path).await.unwrap();
        store
            .register_item(&item("fs-mcp", CatalogKind::McpServer))
            .await
            .unwrap();
        store
            .register_item(&item("pdf-skill", CatalogKind::Skill))
            .await
            .unwrap();
        store.assign_item("p1", "fs-mcp").await.unwrap();
        store.assign_item("p2", "fs-mcp").await.unwrap();
        store.assign_item("p2", "pdf-skill").await.unwrap();
        assert!(store.revoke_item("p1", "fs-mcp").await.unwrap());
    }
    let store = SqliteRepository::open(&path).await.unwrap();
    assert!(
        !store.is_item_allowed("p1", "fs-mcp").await.unwrap(),
        "the revocation was already effective"
    );
    assert!(store.is_item_allowed("p2", "fs-mcp").await.unwrap());
    assert!(store.is_item_allowed("p2", "pdf-skill").await.unwrap());
    assert_eq!(store.revoke_item_everywhere("fs-mcp").await.unwrap(), 1);
    {
        // The global revocation also holds after reopening.
        let store = SqliteRepository::open(&path).await.unwrap();
        assert!(!store.is_item_allowed("p2", "fs-mcp").await.unwrap());
        assert!(!store.revoke_item("p2", "fs-mcp").await.unwrap());
        assert!(store.is_item_allowed("p2", "pdf-skill").await.unwrap());
    }
}
