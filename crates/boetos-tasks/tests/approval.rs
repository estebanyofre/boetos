use boetos_tasks::{
    ActionGrant, ApprovalLevel, ConversationRepository, MemoryRepository, Origin, RepositoryError,
    RunAuthority, RunSource, SqliteRepository, TriggerDraft, TriggerKind,
};
use rusqlite::Connection;

async fn repo() -> (SqliteRepository, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let repo = SqliteRepository::open(dir.path().join("t.sqlite"))
        .await
        .unwrap();
    repo.ensure_main_agent("Boetos".into(), "p".into(), 1)
        .await
        .unwrap();
    (repo, dir)
}

#[tokio::test]
async fn each_chat_keeps_its_own_level_and_the_default_only_affects_new_ones() {
    let (repo, dir) = repo().await;
    let first = repo.create_conversation("uno").await.unwrap();
    assert_eq!(first.approval, ApprovalLevel::SemiAutomatic);
    repo.set_default_approval(ApprovalLevel::Automatic)
        .await
        .unwrap();
    let second = repo.create_conversation("dos").await.unwrap();
    assert_eq!(second.approval, ApprovalLevel::Automatic);
    let changed = repo
        .set_conversation_approval(&first.id, ApprovalLevel::Manual)
        .await
        .unwrap();
    assert_eq!(changed.approval, ApprovalLevel::Manual);
    drop(repo);

    let repo = SqliteRepository::open(dir.path().join("t.sqlite"))
        .await
        .unwrap();
    for (id, level) in [
        (first.id, ApprovalLevel::Manual),
        (second.id, ApprovalLevel::Automatic),
    ] {
        assert_eq!(repo.conversation_approval(id).await.unwrap(), level);
    }
    assert!(matches!(
        repo.conversation_approval("no".into()).await,
        Err(RepositoryError::NotFound)
    ));
    let memory = MemoryRepository::default();
    for store in [&repo as &dyn ConversationRepository, &memory] {
        assert!(matches!(
            store
                .set_conversation_approval("no", ApprovalLevel::Manual)
                .await,
            Err(RepositoryError::NotFound)
        ));
    }
}

#[tokio::test]
async fn a_run_follows_its_chat_and_falls_back_to_its_own_level() {
    let (repo, _dir) = repo().await;
    let main = repo.agents().await.unwrap().remove(0);
    let chat = repo.create_conversation("chat").await.unwrap();
    let run = repo
        .create_run(
            main.id.clone(),
            None,
            RunSource::Delegate,
            "x".into(),
            RunAuthority {
                conversation_id: Some(chat.id.clone()),
                approval: ApprovalLevel::SemiAutomatic,
            },
            1,
        )
        .await
        .unwrap();
    repo.set_conversation_approval(&chat.id, ApprovalLevel::Manual)
        .await
        .unwrap();
    assert_eq!(
        repo.run_approval(run.id.clone()).await.unwrap(),
        ApprovalLevel::Manual
    );
    repo.delete_conversation(&chat.id, Default::default())
        .await
        .unwrap();
    assert_eq!(
        repo.run_approval(run.id).await.unwrap(),
        ApprovalLevel::SemiAutomatic
    );
}

#[tokio::test]
async fn always_permissions_are_saved_listed_and_revoked() {
    let (repo, _dir) = repo().await;
    let grant = ActionGrant {
        key: "remember".into(),
        label: "Guardar recuerdos".into(),
    };
    assert!(!repo.action_granted(grant.key.clone()).await.unwrap());
    repo.grant_action(grant.clone(), 1).await.unwrap();
    repo.grant_action(grant.clone(), 2).await.unwrap();
    assert!(repo.action_granted(grant.key.clone()).await.unwrap());
    assert_eq!(
        repo.action_grants().await.unwrap(),
        std::slice::from_ref(&grant)
    );
    repo.revoke_action_grant(grant.key.clone()).await.unwrap();
    assert!(!repo.action_granted(grant.key).await.unwrap());
}

#[tokio::test]
async fn a_trigger_remembers_the_level_it_was_created_with() {
    let (repo, _dir) = repo().await;
    let draft = TriggerDraft {
        kind: TriggerKind::Schedule,
        name: "diario".into(),
        agent_id: None,
        prompt: "resumí".into(),
        cron: Some("0 9 * * *".into()),
        event: None,
        approval: ApprovalLevel::Automatic,
    };
    let trigger = repo.create_trigger(draft, Origin::User, 1).await.unwrap();
    assert_eq!(trigger.approval, ApprovalLevel::Automatic);
    repo.set_trigger_approval(trigger.id, ApprovalLevel::Manual)
        .await
        .unwrap();
    assert_eq!(
        repo.triggers().await.unwrap()[0].approval,
        ApprovalLevel::Manual
    );
}

/// Lo que ya existía (chats, automatizaciones y permisos MCP «siempre») sobrevive a la 0020.
#[tokio::test]
async fn upgrading_leaves_everything_in_semi_automatic_and_keeps_the_mcp_permissions() {
    let (repo, dir) = repo().await;
    let chat = repo.create_conversation("viejo").await.unwrap();
    drop(repo);
    let path = dir.path().join("t.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("fixtures/remove_chat_memory.sql"))
        .unwrap();
    db.execute_batch(include_str!("fixtures/remove_chat_answers.sql"))
        .unwrap();
    db.execute_batch(include_str!("fixtures/remove_conversation_search.sql"))
        .unwrap();
    db.execute_batch(
        "DROP TABLE workflow_llm_charge; DROP INDEX task_by_creation;
         DROP TABLE message_usage; DROP TABLE run_limit;
         DROP INDEX agent_run_recent; DROP INDEX agent_run_parent;
         DROP INDEX tool_call_started; DROP INDEX workflow_run_started;
         ALTER TABLE agent_run DROP COLUMN provider; ALTER TABLE agent_run DROP COLUMN model;
         ALTER TABLE agent_run DROP COLUMN input_tokens; ALTER TABLE agent_run DROP COLUMN output_tokens;
         ALTER TABLE agent_run DROP COLUMN tokens_estimated;
         DROP INDEX agent_run_conversation; DROP TABLE workflow_tool_grant; DROP TABLE action_grant;
         DROP TABLE approval_default;
         ALTER TABLE agent_run DROP COLUMN conversation_id; ALTER TABLE agent_run DROP COLUMN approval;
         ALTER TABLE agent_trigger DROP COLUMN approval; ALTER TABLE conversation DROP COLUMN approval;
         INSERT INTO agent_trigger(id,kind,name,agent_id,prompt,event,enabled,approved,origin,created_at)
            SELECT 't','hook','viejo',id,'p','run_failed',1,1,'user',1 FROM agent;
         INSERT INTO catalog_item(id,name,kind,version,read_only) VALUES('srv','S','mcp_server','1',0);
         INSERT INTO mcp_server VALUES('srv','reg','{}');
         INSERT INTO mcp_grant VALUES('srv','leer','{}',1);
         ALTER TABLE agent_run DROP COLUMN result_task; ALTER TABLE agent_run DROP COLUMN result_schema;
         ALTER TABLE agent_run DROP COLUMN result_report; ALTER TABLE agent DROP COLUMN temporary; ALTER TABLE agent DROP COLUMN profile_id; ALTER TABLE agent_run DROP COLUMN profile_id;
         ALTER TABLE agent_run DROP COLUMN reasoning;
         ALTER TABLE conversation DROP COLUMN project_id;
         DROP TABLE reminder;
         DROP TRIGGER conversation_activity_on_create; DROP TRIGGER conversation_activity_on_message;
         DROP INDEX conversation_activity_idx; ALTER TABLE conversation DROP COLUMN last_activity;
         ALTER TABLE agent_run DROP COLUMN root_source;
         ALTER TABLE agent_trigger DROP COLUMN pending_at;
         ALTER TABLE agent_trigger DROP COLUMN pending_until;
         ALTER TABLE agent_trigger DROP COLUMN pending_reason;
         ALTER TABLE agent_trigger DROP COLUMN last_skip_at;
         ALTER TABLE agent_trigger DROP COLUMN last_skip_reason;
         ALTER TABLE workflow_trigger_state DROP COLUMN pending_at;
         ALTER TABLE workflow_trigger_state DROP COLUMN pending_until;
         ALTER TABLE workflow_trigger_state DROP COLUMN pending_reason;
         ALTER TABLE workflow_trigger_state DROP COLUMN last_skip_at;
         ALTER TABLE workflow_trigger_state DROP COLUMN last_skip_reason;
         PRAGMA user_version=19;",
    )
    .unwrap();
    drop(db);
    let repo = SqliteRepository::open(&path).await.unwrap();
    assert_eq!(
        repo.conversation_approval(chat.id).await.unwrap(),
        ApprovalLevel::SemiAutomatic
    );
    assert_eq!(
        repo.triggers().await.unwrap()[0].approval,
        ApprovalLevel::SemiAutomatic
    );
    assert_eq!(
        repo.default_approval().await.unwrap(),
        ApprovalLevel::SemiAutomatic
    );
    let kept: u32 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT count(*) FROM mcp_grant", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 1);
}
