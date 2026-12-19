use boetos_tasks::{
    CatalogItem, CatalogKind, CatalogRepository, MAX_SKILL_CHARS, PREDEFINED_FAST_ID,
    RepositoryError, SqliteRepository,
};

fn skill(id: &str) -> CatalogItem {
    CatalogItem {
        id: id.into(),
        name: format!("Skill {id}"),
        kind: CatalogKind::Skill,
        version: "1".into(),
        read_only: true,
    }
}

#[tokio::test]
async fn skills_are_text_only_assignable_and_revocable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let db = SqliteRepository::open(&path).await.unwrap();
    db.install_skill(
        skill("estilo"),
        "Respondé en español rioplatense.".into(),
        10,
    )
    .await
    .unwrap();
    // Duplicado, clase equivocada, vacía y excesiva no dejan filas.
    assert!(matches!(
        db.install_skill(skill("estilo"), "otra".into(), 10).await,
        Err(RepositoryError::RequestConflict)
    ));
    let mut server = skill("srv");
    server.kind = CatalogKind::McpServer;
    for (item, text) in [
        (server, "x".to_string()),
        (skill("vacia"), "   ".into()),
        (skill("larga"), "x".repeat(MAX_SKILL_CHARS + 1)),
        (skill("nul"), "a\0b".into()),
    ] {
        assert!(matches!(
            db.install_skill(item, text, 10).await,
            Err(RepositoryError::InvalidInput)
        ));
    }
    assert_eq!(db.skills().await.unwrap().len(), 1);
    // Sin asignación no aporta contexto; asignada, sí; revocada, deja de hacerlo.
    assert!(
        db.skill_context(PREDEFINED_FAST_ID, 10)
            .await
            .unwrap()
            .is_empty()
    );
    db.assign_item(PREDEFINED_FAST_ID, "estilo", 10)
        .await
        .unwrap();
    let context = db.skill_context(PREDEFINED_FAST_ID, 10).await.unwrap();
    assert_eq!(context.len(), 1);
    assert_eq!(context[0].instructions, "Respondé en español rioplatense.");
    assert!(db.revoke_item(PREDEFINED_FAST_ID, "estilo").await.unwrap());
    assert!(
        db.skill_context(PREDEFINED_FAST_ID, 10)
            .await
            .unwrap()
            .is_empty()
    );
    db.assign_item(PREDEFINED_FAST_ID, "estilo", 10)
        .await
        .unwrap();
    drop(db);
    let db = SqliteRepository::open(&path).await.unwrap();
    assert_eq!(
        db.skills().await.unwrap()[0].instructions,
        "Respondé en español rioplatense."
    );
    assert!(matches!(
        db.remove_skill("nada".into()).await,
        Err(RepositoryError::NotFound)
    ));
    db.remove_skill("estilo".into()).await.unwrap();
    assert!(db.skills().await.unwrap().is_empty());
    assert!(db.catalog_items().await.unwrap().is_empty());
    // La baja arrastra la asignación.
    assert!(
        db.skill_context(PREDEFINED_FAST_ID, 10)
            .await
            .unwrap()
            .is_empty()
    );
}
