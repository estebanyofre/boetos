use boetos_tasks::SqliteRepository;
use boetos_workflows::{
    SaveWorkflow, StoreError, Workflow, WorkflowOrigin, WorkflowStatus, WorkflowStore,
};
use rusqlite::Connection;
use serde_json::{Value, json};

fn definition(id: &str, name: &str) -> Workflow {
    serde_json::from_value(json!({
        "schema": "boetos.workflow/v1",
        "id": id,
        "name": name,
        "triggers": [{"id": "sondeo", "type": "trigger.poll", "params": {
            "every": "10m", "probe": "contar",
            "detect": {"strategy": "changed", "key": "nodes.contar.output.unread"}}}],
        "nodes": [
            {"id": "contar", "type": "const", "params": {"value": {"unread": 3}}},
            {"id": "avisar", "type": "notify.toast", "params": {"body": "Tenés {{ trigger.value }}"}}
        ],
        "edges": [{"from": "contar", "to": "avisar"}]
    }))
    .unwrap()
}

fn request(def: Workflow, author: WorkflowOrigin, now: u64) -> SaveWorkflow {
    SaveWorkflow {
        definition: def,
        author,
        now,
    }
}

async fn open() -> (tempfile::TempDir, SqliteRepository, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let repo = SqliteRepository::open(&path).await.unwrap();
    (dir, repo, path)
}

fn count(path: &std::path::Path, table: &str) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[tokio::test]
async fn migration_14_adds_empty_workflow_tables_to_an_existing_v13_database() {
    // La conservación de datos de versiones anteriores la cubre `migrations.rs`.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let db = Connection::open(&path).unwrap();
        for sql in [
            include_str!("../migrations/0001_tasks.sql"),
            include_str!("../migrations/0002_metadata_preferences_messages.sql"),
            include_str!("../migrations/0003_feedback.sql"),
            include_str!("../migrations/0004_profiles_catalog.sql"),
            include_str!("../migrations/0005_delegation_stages.sql"),
            include_str!("../migrations/0006_mcp.sql"),
            include_str!("../migrations/0007_skills.sql"),
            include_str!("../migrations/0008_orchestration.sql"),
            include_str!("../migrations/0009_projects.sql"),
            include_str!("../migrations/0010_memory.sql"),
            include_str!("../migrations/0011_conversation_pinned.sql"),
            include_str!("../migrations/0012_trigger_cron.sql"),
            include_str!("../migrations/0013_mcp_grant.sql"),
        ] {
            db.execute_batch(sql).unwrap();
        }
        db.pragma_update(None, "user_version", 13).unwrap();
    }
    let repo = SqliteRepository::open(&path).await.unwrap();
    drop(repo);

    let db = Connection::open(&path).unwrap();
    let version: u32 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert!(version >= 14, "user_version = {version}");
    for table in ["workflow", "workflow_version"] {
        assert_eq!(count(&path, table), 0, "{table} debe existir y estar vacía");
    }
}

#[tokio::test]
async fn a_saved_workflow_comes_back_identical() {
    let (_dir, repo, _) = open().await;
    let original = definition("correo_nuevo", "Aviso de correo");
    let saved = repo
        .save(request(original.clone(), WorkflowOrigin::Agent, 100))
        .await
        .unwrap();

    assert_eq!(saved.definition, original);
    assert_eq!(saved.hash, original.content_hash());
    assert_eq!(saved.summary.status, WorkflowStatus::Draft);
    assert_eq!(saved.summary.current_version, 1);
    assert_eq!(saved.summary.origin, WorkflowOrigin::Agent);
    assert_eq!(
        (saved.summary.created_at, saved.summary.updated_at),
        (100, 100)
    );
    assert_eq!(repo.get("correo_nuevo").await.unwrap().unwrap(), saved);
    assert!(repo.get("otro").await.unwrap().is_none());
}

#[tokio::test]
async fn same_content_updates_the_canvas_without_a_new_version_or_reapproval() {
    let (_dir, repo, path) = open().await;
    repo.save(request(definition("a", "A"), WorkflowOrigin::User, 1))
        .await
        .unwrap();
    repo.set_status("a", WorkflowStatus::Approved, 2)
        .await
        .unwrap();

    let mut moved = definition("a", "A");
    moved.ui = json!({"contar": {"x": 40, "y": 8}});
    let saved = repo
        .save(request(moved.clone(), WorkflowOrigin::User, 3))
        .await
        .unwrap();

    assert_eq!(saved.summary.current_version, 1);
    assert_eq!(saved.summary.status, WorkflowStatus::Approved);
    assert_eq!(saved.definition.ui, moved.ui);
    assert_eq!(count(&path, "workflow_version"), 1);
}

#[tokio::test]
async fn changed_content_adds_a_version_and_returns_to_draft() {
    let (_dir, repo, _) = open().await;
    repo.save(request(definition("a", "A"), WorkflowOrigin::User, 1))
        .await
        .unwrap();
    repo.set_status("a", WorkflowStatus::Approved, 2)
        .await
        .unwrap();
    repo.set_status("a", WorkflowStatus::Active, 3)
        .await
        .unwrap();

    let mut edited = definition("a", "A renombrado");
    edited.nodes[1].params = json!({"body": "Otro texto"});
    let saved = repo
        .save(request(edited.clone(), WorkflowOrigin::Agent, 4))
        .await
        .unwrap();

    assert_eq!(saved.summary.current_version, 2);
    assert_eq!(saved.summary.status, WorkflowStatus::Draft);
    assert_eq!(saved.summary.name, "A renombrado");
    assert_eq!(
        saved.summary.origin,
        WorkflowOrigin::User,
        "el origen es el del creador"
    );

    let versions = repo.versions("a").await.unwrap();
    assert_eq!(
        versions.iter().map(|v| v.version).collect::<Vec<_>>(),
        [2, 1]
    );
    assert_eq!(versions[0].author, WorkflowOrigin::Agent);
    assert_eq!(versions[1].author, WorkflowOrigin::User);
    assert_eq!(
        repo.get_version("a", 1).await.unwrap().unwrap(),
        definition("a", "A")
    );
    assert_eq!(repo.get_version("a", 2).await.unwrap().unwrap(), edited);
    assert!(repo.get_version("a", 3).await.unwrap().is_none());
}

#[tokio::test]
async fn the_lifecycle_is_enforced_and_failures_change_nothing() {
    let (_dir, repo, _) = open().await;
    repo.save(request(definition("a", "A"), WorkflowOrigin::User, 1))
        .await
        .unwrap();

    let err = repo
        .set_status("a", WorkflowStatus::Active, 2)
        .await
        .unwrap_err();
    assert_eq!(
        err,
        StoreError::InvalidTransition {
            from: WorkflowStatus::Draft,
            to: WorkflowStatus::Active
        }
    );
    let unchanged = repo.get("a").await.unwrap().unwrap().summary;
    assert_eq!(
        (unchanged.status, unchanged.updated_at),
        (WorkflowStatus::Draft, 1)
    );

    for (to, now) in [
        (WorkflowStatus::Approved, 3),
        (WorkflowStatus::Active, 4),
        (WorkflowStatus::Paused, 5),
        (WorkflowStatus::Active, 6),
        (WorkflowStatus::Draft, 7),
    ] {
        let summary = repo.set_status("a", to, now).await.unwrap();
        assert_eq!((summary.status, summary.updated_at), (to, now));
    }
    assert_eq!(
        repo.set_status("nadie", WorkflowStatus::Approved, 8)
            .await
            .unwrap_err(),
        StoreError::NotFound
    );
}

#[tokio::test]
async fn unsaveable_definitions_leave_no_rows() {
    let (_dir, repo, path) = open().await;
    let mut bad = definition("1-malo", "X");
    assert!(matches!(
        repo.save(request(bad.clone(), WorkflowOrigin::User, 1))
            .await,
        Err(StoreError::InvalidInput(_))
    ));
    bad.id = "ok".into();
    bad.name = "  ".into();
    assert!(matches!(
        repo.save(request(bad, WorkflowOrigin::User, 1)).await,
        Err(StoreError::InvalidInput(_))
    ));
    assert_eq!(
        (count(&path, "workflow"), count(&path, "workflow_version")),
        (0, 0)
    );
}

#[tokio::test]
async fn list_is_sorted_by_name_ignoring_case() {
    let (_dir, repo, _) = open().await;
    for (id, name) in [("b", "zeta"), ("a", "Beta"), ("c", "alfa")] {
        repo.save(request(definition(id, name), WorkflowOrigin::User, 1))
            .await
            .unwrap();
    }
    let names: Vec<_> = repo
        .list()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["alfa", "Beta", "zeta"]);
}

#[tokio::test]
async fn deleting_a_workflow_removes_all_its_versions() {
    let (_dir, repo, path) = open().await;
    repo.save(request(definition("a", "A"), WorkflowOrigin::User, 1))
        .await
        .unwrap();
    let mut v2 = definition("a", "A");
    v2.description = "cambio".into();
    repo.save(request(v2, WorkflowOrigin::User, 2))
        .await
        .unwrap();
    repo.save(request(definition("b", "B"), WorkflowOrigin::User, 3))
        .await
        .unwrap();
    assert_eq!(count(&path, "workflow_version"), 3);

    assert!(repo.delete("a").await.unwrap());
    assert!(!repo.delete("a").await.unwrap());
    assert_eq!(
        count(&path, "workflow_version"),
        1,
        "las versiones de «a» se van con él"
    );
    assert!(repo.versions("a").await.unwrap().is_empty());
    assert_eq!(repo.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn workflows_survive_reopening_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    {
        let repo = SqliteRepository::open(&path).await.unwrap();
        repo.save(request(definition("a", "A"), WorkflowOrigin::Agent, 5))
            .await
            .unwrap();
        repo.set_status("a", WorkflowStatus::Approved, 6)
            .await
            .unwrap();
    }
    let repo = SqliteRepository::open(&path).await.unwrap();
    let record = repo.get("a").await.unwrap().unwrap();
    assert_eq!(record.summary.status, WorkflowStatus::Approved);
    assert_eq!(record.definition, definition("a", "A"));
}

#[tokio::test]
async fn the_database_itself_rejects_impossible_states() {
    let (_dir, _repo, path) = open().await;
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    let bad_status = db.execute(
        "INSERT INTO workflow VALUES('x','X','volando','user',1,1,1)",
        [],
    );
    assert!(bad_status.is_err(), "estado fuera de lista");
    let orphan = db.execute(
        "INSERT INTO workflow_version VALUES('no_existe',1,'{}','h','user',1)",
        [],
    );
    assert!(orphan.is_err(), "versión sin workflow");
}

#[tokio::test]
async fn definitions_are_stored_as_the_json_the_model_serializes() {
    let (_dir, repo, path) = open().await;
    repo.save(request(definition("a", "A"), WorkflowOrigin::User, 1))
        .await
        .unwrap();
    let text: String = Connection::open(&path)
        .unwrap()
        .query_row("SELECT definition FROM workflow_version", [], |r| r.get(0))
        .unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["schema"], "boetos.workflow/v1");
    assert_eq!(value["nodes"][0]["type"], "const");
}
