mod common;

use boetos_workflows::{
    MemoryWorkflowStore, SaveWorkflow, StoreError, WorkflowOrigin, WorkflowStatus, WorkflowStore,
};
use common::{tweak, valid};
use serde_json::json;

fn save(def: boetos_workflows::Workflow, author: WorkflowOrigin, now: u64) -> SaveWorkflow {
    SaveWorkflow {
        definition: def,
        author,
        now,
    }
}

#[tokio::test]
async fn a_new_workflow_starts_as_a_draft_at_version_one() {
    let store = MemoryWorkflowStore::new();
    let record = store
        .save(save(valid(), WorkflowOrigin::Agent, 100))
        .await
        .unwrap();
    assert_eq!(record.summary.status, WorkflowStatus::Draft);
    assert_eq!(record.summary.current_version, 1);
    assert_eq!(record.summary.origin, WorkflowOrigin::Agent);
    assert_eq!(record.summary.created_at, 100);
    assert_eq!(record.hash, valid().content_hash());
    assert_eq!(store.get("correo_nuevo").await.unwrap().unwrap(), record);
    assert!(store.get("otro").await.unwrap().is_none());
}

#[tokio::test]
async fn saving_the_same_content_does_not_create_a_version_but_keeps_the_canvas() {
    let store = MemoryWorkflowStore::new();
    store
        .save(save(valid(), WorkflowOrigin::User, 1))
        .await
        .unwrap();
    store
        .set_status("correo_nuevo", WorkflowStatus::Approved, 2)
        .await
        .unwrap();

    let mut moved = valid();
    moved.ui = json!({"contar": {"x": 5}});
    let record = store
        .save(save(moved, WorkflowOrigin::User, 3))
        .await
        .unwrap();

    assert_eq!(record.summary.current_version, 1);
    assert_eq!(
        record.summary.status,
        WorkflowStatus::Approved,
        "mover un nodo no pide reaprobar"
    );
    assert_eq!(record.definition.ui, json!({"contar": {"x": 5}}));
    assert_eq!(store.versions("correo_nuevo").await.unwrap().len(), 1);
}

#[tokio::test]
async fn changing_the_content_adds_a_version_and_goes_back_to_draft() {
    let store = MemoryWorkflowStore::new();
    store
        .save(save(valid(), WorkflowOrigin::User, 1))
        .await
        .unwrap();
    store
        .set_status("correo_nuevo", WorkflowStatus::Approved, 2)
        .await
        .unwrap();
    store
        .set_status("correo_nuevo", WorkflowStatus::Active, 3)
        .await
        .unwrap();

    let edited = tweak(|v| v["nodes"][2]["params"]["body"] = json!("Nuevo texto"));
    let record = store
        .save(save(edited.clone(), WorkflowOrigin::Agent, 4))
        .await
        .unwrap();

    assert_eq!(record.summary.current_version, 2);
    assert_eq!(
        record.summary.status,
        WorkflowStatus::Draft,
        "lo editado hay que volver a aprobarlo"
    );
    assert_eq!(
        record.summary.origin,
        WorkflowOrigin::User,
        "el origen es el del creador"
    );
    assert_eq!(record.summary.updated_at, 4);

    let versions = store.versions("correo_nuevo").await.unwrap();
    assert_eq!(
        versions.iter().map(|v| v.version).collect::<Vec<_>>(),
        [2, 1],
        "de la más nueva a la más vieja"
    );
    assert_eq!(versions[0].author, WorkflowOrigin::Agent);
    assert_eq!(versions[1].author, WorkflowOrigin::User);
    assert_eq!(
        store.get_version("correo_nuevo", 1).await.unwrap().unwrap(),
        valid()
    );
    assert_eq!(
        store.get_version("correo_nuevo", 2).await.unwrap().unwrap(),
        edited
    );
    assert!(
        store
            .get_version("correo_nuevo", 3)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn status_follows_the_lifecycle() {
    let store = MemoryWorkflowStore::new();
    store
        .save(save(valid(), WorkflowOrigin::User, 1))
        .await
        .unwrap();
    let id = "correo_nuevo";

    // No se puede saltar la aprobación.
    let err = store
        .set_status(id, WorkflowStatus::Active, 2)
        .await
        .unwrap_err();
    assert_eq!(
        err,
        StoreError::InvalidTransition {
            from: WorkflowStatus::Draft,
            to: WorkflowStatus::Active
        }
    );

    for (to, now) in [
        (WorkflowStatus::Approved, 3),
        (WorkflowStatus::Active, 4),
        (WorkflowStatus::Paused, 5),
        (WorkflowStatus::Active, 6),
        (WorkflowStatus::Draft, 7),
    ] {
        let summary = store.set_status(id, to, now).await.unwrap();
        assert_eq!(summary.status, to);
        assert_eq!(summary.updated_at, now);
    }
    assert_eq!(
        store
            .set_status("nadie", WorkflowStatus::Approved, 8)
            .await
            .unwrap_err(),
        StoreError::NotFound
    );
}

#[test]
fn the_transition_table_is_exactly_the_documented_one() {
    use WorkflowStatus::{Active, Approved, Draft, Paused};
    let all = [Draft, Approved, Active, Paused];
    let allowed = [
        (Draft, Approved),
        (Approved, Active),
        (Active, Paused),
        (Paused, Active),
        (Approved, Draft),
        (Active, Draft),
        (Paused, Draft),
    ];
    for from in all {
        for to in all {
            assert_eq!(
                from.can_become(to),
                allowed.contains(&(from, to)),
                "{from:?} → {to:?}"
            );
        }
    }
    assert!(Active.is_live() && !Approved.is_live() && !Paused.is_live() && !Draft.is_live());
}

#[test]
fn status_and_origin_round_trip_through_text() {
    for status in [
        WorkflowStatus::Draft,
        WorkflowStatus::Approved,
        WorkflowStatus::Active,
        WorkflowStatus::Paused,
    ] {
        assert_eq!(WorkflowStatus::parse(status.as_str()), Some(status));
    }
    assert_eq!(WorkflowStatus::parse("otro"), None);
    assert_eq!(WorkflowOrigin::parse("agent"), Some(WorkflowOrigin::Agent));
    assert_eq!(WorkflowOrigin::parse("user"), Some(WorkflowOrigin::User));
    assert_eq!(WorkflowOrigin::parse("x"), None);
}

#[tokio::test]
async fn unsaveable_definitions_are_refused() {
    let store = MemoryWorkflowStore::new();
    let bad_id = tweak(|v| v["id"] = json!("1-no"));
    assert!(matches!(
        store.save(save(bad_id, WorkflowOrigin::User, 1)).await,
        Err(StoreError::InvalidInput(_))
    ));
    let nameless = tweak(|v| v["name"] = json!(" "));
    assert!(matches!(
        store.save(save(nameless, WorkflowOrigin::User, 1)).await,
        Err(StoreError::InvalidInput(_))
    ));
    let huge = tweak(|v| v["description"] = json!("x".repeat(300 * 1024)));
    assert!(matches!(
        store.save(save(huge, WorkflowOrigin::User, 1)).await,
        Err(StoreError::InvalidInput(_))
    ));
    assert!(store.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn list_is_sorted_by_name_and_delete_removes_everything() {
    let store = MemoryWorkflowStore::new();
    for (id, name) in [("b", "zeta"), ("a", "Beta"), ("c", "alfa")] {
        let def = tweak(|v| {
            v["id"] = json!(id);
            v["name"] = json!(name);
            v["triggers"] = json!([]);
        });
        store
            .save(save(def, WorkflowOrigin::User, 1))
            .await
            .unwrap();
    }
    let names: Vec<_> = store
        .list()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["alfa", "Beta", "zeta"], "sin distinguir mayúsculas");

    assert!(store.delete("a").await.unwrap());
    assert!(!store.delete("a").await.unwrap());
    assert!(store.get("a").await.unwrap().is_none());
    assert!(store.versions("a").await.unwrap().is_empty());
    assert_eq!(store.list().await.unwrap().len(), 2);
}
