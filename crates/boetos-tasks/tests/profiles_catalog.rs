use boetos_tasks::{
    CatalogItem, CatalogKind, CatalogRepository, MAX_ITEM_ID_CHARS, MAX_PROFILE_ID_CHARS,
    MemoryRepository, ModelOption, PREDEFINED_DEEP_ID, PREDEFINED_FAST_ID, Profile,
    ProfileCatalogStore, ProfileKind, ProfileRepository, ReasoningLevel, RepositoryError,
    SqliteRepository,
};
use rusqlite::Connection;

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
    store
        .add_profile(&permanent("secundario"), &catalog(), now)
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
    assert!(
        matches!(
            store
                .add_profile(&permanent("predefined-fantasma"), &catalog(), now)
                .await,
            Err(RepositoryError::InvalidInput)
        ),
        "the reserved prefix is not storable, whatever the kind"
    );
    // Identity shape: blank, edge-spaced, uppercase or overlong ids are
    // rejected without normalization (the host cannot reference what the
    // store must not admit), and no rejected attempt leaves a row behind.
    for invalid_id in ["", "   ", "revisor ", " revisor", "ABC", "re visor"] {
        assert!(matches!(
            store
                .add_profile(&permanent(invalid_id), &catalog(), now)
                .await,
            Err(RepositoryError::InvalidInput)
        ));
        assert!(matches!(
            store.select_profile(invalid_id, &catalog(), now).await,
            Err(RepositoryError::NotFound)
        ));
    }
    // The 100-ASCII-character limit is shared with the host: 101 is too long.
    let overlong = "a".repeat(MAX_PROFILE_ID_CHARS + 1);
    assert!(matches!(
        store
            .add_profile(&permanent(&overlong), &catalog(), now)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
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
    assert!(
        matches!(
            store
                .add_profile(&temporary("limite", now), &catalog(), now)
                .await,
            Err(RepositoryError::InvalidInput)
        ),
        "the deadline must be strictly future already at admission"
    );
    let mut blank = permanent("sin-nombre");
    blank.name = "   ".into();
    assert!(matches!(
        store.add_profile(&blank, &catalog(), now).await,
        Err(RepositoryError::InvalidInput)
    ));
    let mut blank_temporary = temporary("sin-nombre", 2_000);
    blank_temporary.name = String::new();
    assert!(matches!(
        store.add_profile(&blank_temporary, &catalog(), now).await,
        Err(RepositoryError::InvalidInput)
    ));
    let mut prompted = permanent("prompted");
    prompted.prompt = Some("no corresponde".into());
    assert!(matches!(
        store.add_profile(&prompted, &catalog(), now).await,
        Err(RepositoryError::InvalidInput)
    ));
    let mut scheduled = permanent("scheduled");
    scheduled.expires_at = Some(5_000);
    assert!(matches!(
        store.add_profile(&scheduled, &catalog(), now).await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(
        matches!(
            store
                .add_profile(&temporary("desbordado", u64::MAX), &catalog(), now)
                .await,
            Err(RepositoryError::InvalidInput)
        ),
        "a deadline beyond the storable range is rejected the same everywhere"
    );

    // A valid temporary is listed and selectable until it expires.
    store
        .add_profile(&temporary("temporal", 2_000), &catalog(), now)
        .await
        .unwrap();
    assert_eq!(store.list_profiles(now).await.unwrap().len(), 3);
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
    assert_eq!(store.list_profiles(2_000).await.unwrap().len(), 2);
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_000).await,
        Err(RepositoryError::NotFound)
    ));
    // The freed id admits a new profile with a future deadline.
    store
        .add_profile(&temporary("temporal", 3_200), &catalog(), 2_100)
        .await
        .unwrap();

    // Catalog: registration is unique and items are listed.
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
    // Item shape: blank ids/names/versions, and ids with spaces anywhere (no
    // normalization) or beyond the shared 200-Unicode-character limit are
    // rejected, and nothing rejected gets registered.
    for invalid_id in ["", "  ", "ítem ", "fs mcp"] {
        assert!(matches!(
            store
                .register_item(&item(invalid_id, CatalogKind::Skill))
                .await,
            Err(RepositoryError::InvalidInput)
        ));
    }
    let overlong_item = item(
        "é".repeat(MAX_ITEM_ID_CHARS + 1).as_str(),
        CatalogKind::Skill,
    );
    assert!(matches!(
        store.register_item(&overlong_item).await,
        Err(RepositoryError::InvalidInput)
    ));
    let mut unnamed = item("unnamed", CatalogKind::Skill);
    unnamed.name = "  ".into();
    assert!(matches!(
        store.register_item(&unnamed).await,
        Err(RepositoryError::InvalidInput)
    ));
    let mut unversioned = item("unversioned", CatalogKind::Skill);
    unversioned.version = "".into();
    assert!(matches!(
        store.register_item(&unversioned).await,
        Err(RepositoryError::InvalidInput)
    ));
    assert_eq!(store.catalog_items().await.unwrap().len(), 2);
    assert!(matches!(
        store.assign_item("revisor", "nope", now).await,
        Err(RepositoryError::NotFound)
    ));

    // Assignments reach stored profiles and the two known predefined ids only.
    store.assign_item("revisor", "fs-mcp", 2_100).await.unwrap();
    store.assign_item("revisor", "fs-mcp", 2_100).await.unwrap();
    store
        .assign_item(PREDEFINED_FAST_ID, "pdf-skill", 2_100)
        .await
        .unwrap();
    store
        .assign_item(PREDEFINED_DEEP_ID, "fs-mcp", 2_100)
        .await
        .unwrap();
    store
        .assign_item("secundario", "fs-mcp", 2_100)
        .await
        .unwrap();
    assert!(
        store
            .is_item_allowed("revisor", "fs-mcp", 2_100)
            .await
            .unwrap()
    );
    let effective = store.effective_items("revisor", 2_100).await.unwrap();
    assert_eq!(effective.len(), 1);
    assert_eq!(effective[0].id, "fs-mcp");
    for ghost in ["fantasma", "predefined-fantasma"] {
        assert!(
            matches!(
                store.assign_item(ghost, "fs-mcp", 2_100).await,
                Err(RepositoryError::NotFound)
            ),
            "«{ghost}» names no holder"
        );
        assert!(matches!(
            store.is_item_allowed(ghost, "fs-mcp", 2_100).await,
            Err(RepositoryError::NotFound)
        ));
        assert!(matches!(
            store.effective_items(ghost, 2_100).await,
            Err(RepositoryError::NotFound)
        ));
    }

    // A temporary keeps its permissions until its deadline, and no further.
    store
        .add_profile(&temporary("caduco", 2_500), &catalog(), 2_100)
        .await
        .unwrap();
    store.assign_item("caduco", "fs-mcp", 2_100).await.unwrap();
    assert!(
        store
            .is_item_allowed("caduco", "fs-mcp", 2_400)
            .await
            .unwrap()
    );
    for query_now in [2_500, 2_600] {
        assert!(
            matches!(
                store.is_item_allowed("caduco", "fs-mcp", query_now).await,
                Err(RepositoryError::InvalidInput)
            ),
            "expired permissions are not exposed, even at the deadline"
        );
        assert!(matches!(
            store.assign_item("caduco", "pdf-skill", query_now).await,
            Err(RepositoryError::InvalidInput)
        ));
        assert!(matches!(
            store.effective_items("caduco", query_now).await,
            Err(RepositoryError::InvalidInput)
        ));
    }
    // ...and a rejected update does not revive it with a future deadline.
    assert!(
        matches!(
            store
                .update_profile("caduco", &temporary("caduco", 9_000), &catalog(), 2_600)
                .await,
            Err(RepositoryError::InvalidInput)
        ),
        "an expired temporary is not updatable"
    );
    assert!(
        store
            .is_item_allowed("secundario", "fs-mcp", 2_600)
            .await
            .unwrap(),
        "live holders keep their permissions"
    );
    // Listing prunes the expired holder and withdraws everything it held.
    assert_eq!(store.list_profiles(2_600).await.unwrap().len(), 3);
    store
        .add_profile(&temporary("caduco", 3_500), &catalog(), 2_600)
        .await
        .unwrap();
    assert!(
        !store
            .is_item_allowed("caduco", "fs-mcp", 2_600)
            .await
            .unwrap(),
        "a reused id starts without inherited permissions"
    );

    // Update rules: identity and kind are immutable, replacements are validated.
    let mut renamed = permanent("revisor");
    renamed.id = "otro".into();
    assert!(matches!(
        store
            .update_profile("revisor", &renamed, &catalog(), 2_600)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(matches!(
        store
            .update_profile("revisor", &temporary("revisor", 5_000), &catalog(), 2_600)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    assert!(matches!(
        store
            .update_profile("missing", &permanent("missing"), &catalog(), 2_600)
            .await,
        Err(RepositoryError::NotFound)
    ));
    let mut refined = permanent("revisor");
    refined.reasoning = ReasoningLevel::High;
    refined.name = "Revisor fino".into();
    store
        .update_profile("revisor", &refined, &catalog(), 2_600)
        .await
        .unwrap();
    assert_eq!(
        store
            .select_profile("revisor", &catalog(), 2_600)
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
                .update_profile("revisor", &rogue_replacement, &catalog(), 2_600)
                .await,
            Err(RepositoryError::InvalidInput)
        ),
        "a rejected replacement leaves the stored profile intact"
    );
    assert_eq!(
        store
            .select_profile("revisor", &catalog(), 2_600)
            .await
            .unwrap()
            .model,
        "qwen3"
    );
    // The revival rule also holds at the deadline of a stored temporary.
    store
        .add_profile(&temporary("borde", 3_000), &catalog(), 2_600)
        .await
        .unwrap();
    assert!(matches!(
        store
            .update_profile("borde", &temporary("borde", 9_000), &catalog(), 3_000)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    // Listing at the deadline prunes it (and every other expired holder).
    assert_eq!(store.list_profiles(3_000).await.unwrap().len(), 4);

    // The shape limits are exactly the ones the host may reference: a
    // 100-ASCII-character profile id and a 200-Unicode-character item id are
    // storable, assignable and then referable through the same predicates.
    let wide_profile = "a".repeat(MAX_PROFILE_ID_CHARS);
    store
        .add_profile(&permanent(&wide_profile), &catalog(), 3_000)
        .await
        .unwrap();
    let wide_item = "é".repeat(MAX_ITEM_ID_CHARS);
    store
        .register_item(&item(&wide_item, CatalogKind::Skill))
        .await
        .unwrap();
    store
        .assign_item(PREDEFINED_FAST_ID, &wide_item, 3_100)
        .await
        .unwrap();
    assert!(
        store
            .is_item_allowed(PREDEFINED_FAST_ID, &wide_item, 3_100)
            .await
            .unwrap()
    );

    store.remove_profile("temporal").await.unwrap();
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_600).await,
        Err(RepositoryError::NotFound)
    ));
    assert!(matches!(
        store.remove_profile("missing").await,
        Err(RepositoryError::NotFound)
    ));

    // Revocation is effective immediately, per profile and everywhere.
    assert!(store.revoke_item("revisor", "fs-mcp").await.unwrap());
    assert!(!store.revoke_item("revisor", "fs-mcp").await.unwrap());
    assert!(
        !store
            .is_item_allowed("revisor", "fs-mcp", 3_100)
            .await
            .unwrap()
    );
    assert!(
        store
            .effective_items("revisor", 3_100)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store.revoke_item_everywhere("fs-mcp").await.unwrap(),
        2,
        "secundario and the deep predefined lose it; nobody else holds it"
    );
    assert!(
        !store
            .is_item_allowed("secundario", "fs-mcp", 3_100)
            .await
            .unwrap()
    );
    assert!(
        !store
            .is_item_allowed(PREDEFINED_DEEP_ID, "fs-mcp", 3_100)
            .await
            .unwrap()
    );
    assert!(
        store
            .is_item_allowed(PREDEFINED_FAST_ID, "pdf-skill", 3_100)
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
        store.assign_item("revisor", "fs-mcp", 1_000).await.unwrap();
        store
            .assign_item(PREDEFINED_FAST_ID, "fs-mcp", 1_000)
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
    assert!(
        store
            .is_item_allowed("revisor", "fs-mcp", 2_000)
            .await
            .unwrap()
    );
    assert!(
        store
            .is_item_allowed(PREDEFINED_FAST_ID, "fs-mcp", 2_000)
            .await
            .unwrap()
    );
    let effective = store.effective_items("revisor", 2_000).await.unwrap();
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
        store
            .register_item(&item("pdf", CatalogKind::Skill))
            .await
            .unwrap();
        store.assign_item("temporal", "pdf", 1_000).await.unwrap();
    }
    let store = SqliteRepository::open(&path).await.unwrap();
    // Before any listing the row is still there: selecting it at the deadline fails...
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_000).await,
        Err(RepositoryError::InvalidInput)
    ));
    // ...no update revives it, even after a restart...
    assert!(matches!(
        store
            .update_profile("temporal", &temporary("temporal", 9_000), &catalog(), 2_000)
            .await,
        Err(RepositoryError::InvalidInput)
    ));
    // ...and its permissions are not exposed.
    assert!(matches!(
        store.is_item_allowed("temporal", "pdf", 2_000).await,
        Err(RepositoryError::InvalidInput)
    ));
    // Listing prunes it; afterwards it is unknown and its id is reusable.
    let listed = store.list_profiles(2_000).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert!(matches!(
        store.select_profile("temporal", &catalog(), 2_000).await,
        Err(RepositoryError::NotFound)
    ));
    assert!(matches!(
        store.assign_item("temporal", "pdf", 2_100).await,
        Err(RepositoryError::NotFound)
    ));
    store
        .add_profile(&temporary("temporal", 3_000), &catalog(), 2_100)
        .await
        .unwrap();
    assert_eq!(store.list_profiles(2_100).await.unwrap().len(), 2);
    assert!(
        !store
            .is_item_allowed("temporal", "pdf", 2_100)
            .await
            .unwrap(),
        "the reused id does not inherit the old assignment"
    );
    store.assign_item("temporal", "pdf", 2_100).await.unwrap();
    store.remove_profile("temporal").await.unwrap();
    assert!(matches!(
        store.is_item_allowed("temporal", "pdf", 2_100).await,
        Err(RepositoryError::NotFound)
    ));
}

#[tokio::test]
async fn sqlite_rejected_profiles_and_items_leave_no_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let store = SqliteRepository::open(&path).await.unwrap();
        for invalid_id in ["", "   ", "interino ", " interino"] {
            assert!(matches!(
                store
                    .add_profile(&permanent(invalid_id), &catalog(), 1_000)
                    .await,
                Err(RepositoryError::InvalidInput)
            ));
        }
        let mut unnamed = item("unnamed", CatalogKind::Skill);
        unnamed.name = " ".into();
        assert!(matches!(
            store.register_item(&unnamed).await,
            Err(RepositoryError::InvalidInput)
        ));
        let mut unversioned = item("unversioned", CatalogKind::Skill);
        unversioned.version = "".into();
        assert!(matches!(
            store.register_item(&unversioned).await,
            Err(RepositoryError::InvalidInput)
        ));
        assert!(matches!(
            store
                .register_item(&item("ítem ", CatalogKind::Skill))
                .await,
            Err(RepositoryError::InvalidInput)
        ));
    }
    // Nothing the ports rejected left a row behind.
    let raw = Connection::open(&path).unwrap();
    for table in ["profile", "catalog_item", "catalog_assignment"] {
        let rows: i64 = raw
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 0, "{table} must stay empty");
    }
}

#[tokio::test]
async fn sqlite_revocations_are_durable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let store = SqliteRepository::open(&path).await.unwrap();
        store
            .add_profile(&permanent("primero"), &catalog(), 1_000)
            .await
            .unwrap();
        store
            .add_profile(&permanent("segundo"), &catalog(), 1_000)
            .await
            .unwrap();
        store
            .register_item(&item("fs-mcp", CatalogKind::McpServer))
            .await
            .unwrap();
        store
            .register_item(&item("pdf-skill", CatalogKind::Skill))
            .await
            .unwrap();
        store.assign_item("primero", "fs-mcp", 1_000).await.unwrap();
        store.assign_item("segundo", "fs-mcp", 1_000).await.unwrap();
        store
            .assign_item("segundo", "pdf-skill", 1_000)
            .await
            .unwrap();
        assert!(store.revoke_item("primero", "fs-mcp").await.unwrap());
    }
    let store = SqliteRepository::open(&path).await.unwrap();
    assert!(
        !store
            .is_item_allowed("primero", "fs-mcp", 1_000)
            .await
            .unwrap(),
        "the revocation was already effective"
    );
    assert!(
        store
            .is_item_allowed("segundo", "fs-mcp", 1_000)
            .await
            .unwrap()
    );
    assert!(
        store
            .is_item_allowed("segundo", "pdf-skill", 1_000)
            .await
            .unwrap()
    );
    assert_eq!(store.revoke_item_everywhere("fs-mcp").await.unwrap(), 1);
    {
        // The global revocation also holds after reopening.
        let store = SqliteRepository::open(&path).await.unwrap();
        assert!(
            !store
                .is_item_allowed("segundo", "fs-mcp", 1_000)
                .await
                .unwrap()
        );
        assert!(!store.revoke_item("segundo", "fs-mcp").await.unwrap());
        assert!(
            store
                .is_item_allowed("segundo", "pdf-skill", 1_000)
                .await
                .unwrap()
        );
    }
}
