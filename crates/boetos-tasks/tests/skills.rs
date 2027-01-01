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

#[tokio::test]
async fn versions_can_be_restored_and_only_unused_learned_skills_are_archived() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteRepository::open(dir.path().join("t.db"))
        .await
        .unwrap();
    let learned = db
        .save_agent_skill("Fechas".into(), "uno".into(), 100)
        .await
        .unwrap()
        .id()
        .to_owned();
    db.approve_skill(learned.clone()).await.unwrap();
    db.save_agent_skill("Fechas".into(), "dos".into(), 200)
        .await
        .unwrap();
    let versions = db.skill_versions(learned.clone()).await.unwrap();
    assert_eq!(versions[0].instructions, "uno");

    // Deshacer vuelve al texto y a la aprobación de antes.
    db.revert_skill(learned.clone(), versions[0].version, 300)
        .await
        .unwrap();
    let now = db.skills().await.unwrap();
    assert_eq!(
        (now[0].instructions.as_str(), now[0].approved),
        ("uno", true)
    );

    db.edit_skill(learned.clone(), "de la persona".into(), 400)
        .await
        .unwrap();
    assert_eq!(db.skill_versions(learned.clone()).await.unwrap().len(), 3);

    db.install_skill(skill("mia"), "texto".into(), 100)
        .await
        .unwrap();
    assert_eq!(db.archive_unused_skills(1_000).await.unwrap(), 1);
    let skills = db.skills().await.unwrap();
    assert!(skills.iter().any(|s| s.id == learned && s.archived));
    assert!(skills.iter().any(|s| s.id == "mia" && !s.archived));
    let approved = db.approved_skills().await.unwrap();
    assert!(approved.iter().all(|s| s.id == "mia"));

    db.set_skill_archived(learned, false, 2_000).await.unwrap();
    assert_eq!(db.approved_skills().await.unwrap().len(), 2);
}
