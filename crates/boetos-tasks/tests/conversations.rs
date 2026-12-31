use boetos_tasks::chat_memory::{DIMENSIONS, Vector};
use boetos_tasks::{
    ConversationRepository, DeleteTasks, ErrorCode, EventType, MemoryRepository, MessageRole,
    RepositoryError, SqliteRepository, StartTaskInput, TaskStore, Transition,
};
use std::time::{Duration, Instant};

/// Gives the real repository enough time on a loaded CI worker; the shell
/// separately enforces its smaller first-token deadline.
fn recall_deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

/// A normalized fixture representing a synonym relation without model files.
fn synonym_vector() -> Vector {
    let mut vector = [0.0; DIMENSIONS];
    vector[4] = 1.0;
    vector
}

/// Regression of word fallback, synonym ranking, known dates, and no invented match.
#[tokio::test]
async fn chat_memory_combines_words_and_vectors_with_original_dates() {
    let (dir, db, old, message) = indexed_chat().await;
    let current = db.create_conversation("A new chat").await.unwrap();
    let third = db.create_conversation("Old bike").await.unwrap();
    let bike = db
        .append_message(
            &third.id,
            MessageRole::User,
            "I bought a second-hand bicycle.",
        )
        .await
        .unwrap();
    rusqlite::Connection::open(dir.path().join("tasks.sqlite"))
        .unwrap()
        .execute(
            "UPDATE message SET created_at = '2025-12-25T00:00:00Z' WHERE id = ?",
            [&message],
        )
        .unwrap();
    let lexical = db
        .recall_chats(
            "¿Cuándo te dije lo de Córdoba?",
            current.id.clone(),
            None,
            recall_deadline(),
        )
        .await
        .unwrap();
    assert_eq!(lexical[0].conversation_id, old);
    assert_eq!(lexical[0].message_id, message);
    assert_eq!(
        lexical[0].created_at.as_deref(),
        Some("2025-12-25T00:00:00Z")
    );
    assert!(!lexical[0].external);
    assert!(
        db.recall_chats(
            "Which used bike did we pick?",
            current.id.clone(),
            None,
            recall_deadline()
        )
        .await
        .unwrap()
        .is_empty()
    );
    db.save_chat_embeddings(vec![(bike.id.clone(), synonym_vector())])
        .await
        .unwrap();
    let hybrid = db
        .recall_chats(
            "Which used bike did we pick?",
            current.id.clone(),
            Some(synonym_vector()),
            recall_deadline(),
        )
        .await
        .unwrap();
    assert_eq!(hybrid[0].message_id, bike.id);
    assert!(
        db.recall_chats(
            "¿Había dicho algo del eclipse?",
            current.id,
            Some([0.0; DIMENSIONS]),
            recall_deadline()
        )
        .await
        .unwrap()
        .is_empty()
    );
}

/// Excluding either side prevents recall; stale background writes cannot
/// recreate rows after exclusion or deletion, and FTS still serves history.
#[tokio::test]
async fn chat_memory_exclusion_and_deletion_are_atomic() {
    let (dir, db, old, message) = indexed_chat().await;
    let current = db.create_conversation("Otro chat").await.unwrap();
    db.save_chat_embeddings(vec![(message.clone(), synonym_vector())])
        .await
        .unwrap();
    db.set_chat_memory_excluded(current.id.clone(), true)
        .await
        .unwrap();
    assert!(
        db.recall_chats(
            "Córdoba",
            current.id.clone(),
            Some(synonym_vector()),
            recall_deadline()
        )
        .await
        .unwrap()
        .is_empty()
    );
    db.set_chat_memory_excluded(current.id.clone(), false)
        .await
        .unwrap();
    db.set_chat_memory_excluded(old.clone(), true)
        .await
        .unwrap();
    db.save_chat_embeddings(vec![(message.clone(), synonym_vector())])
        .await
        .unwrap();
    assert!(
        !db.search_conversations("Córdoba", 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(db.pending_chat_embeddings().await.unwrap().is_empty());
    let sql = rusqlite::Connection::open(dir.path().join("tasks.sqlite")).unwrap();
    assert_eq!(
        sql.query_row("SELECT COUNT(*) FROM chat_embedding", [], |row| row
            .get::<_, u32>(0))
            .unwrap(),
        0
    );
    db.set_chat_memory_excluded(old.clone(), false)
        .await
        .unwrap();
    db.save_chat_embeddings(vec![(message.clone(), synonym_vector())])
        .await
        .unwrap();
    db.delete_conversation(&old, DeleteTasks::Detach)
        .await
        .unwrap();
    db.save_chat_embeddings(vec![(message, synonym_vector())])
        .await
        .unwrap();
    assert!(
        db.recall_chats(
            "Córdoba",
            current.id,
            Some(synonym_vector()),
            recall_deadline()
        )
        .await
        .unwrap()
        .is_empty()
    );
    assert_eq!(
        sql.query_row("SELECT COUNT(*) FROM chat_embedding", [], |row| row
            .get::<_, u32>(0))
            .unwrap(),
        0
    );
}

/// Rebuilds an external-content FTS index with lost entries from the actual
/// messages, even when a MATCH query itself succeeds but finds nothing.
#[tokio::test]
async fn chat_memory_repairs_missing_fts_entries() {
    let (dir, db, _, message) = indexed_chat().await;
    let current = db.create_conversation("Otro chat").await.unwrap();
    rusqlite::Connection::open(dir.path().join("tasks.sqlite"))
        .unwrap()
        .execute(
            "INSERT INTO message_fts(message_fts) VALUES ('delete-all')",
            [],
        )
        .unwrap();
    assert!(
        db.recall_chats("Córdoba", current.id.clone(), None, recall_deadline())
            .await
            .unwrap()
            .is_empty()
    );
    db.repair_chat_search().await.unwrap();
    assert_eq!(
        db.recall_chats("Córdoba", current.id, None, recall_deadline())
            .await
            .unwrap()[0]
            .message_id,
        message
    );
}

/// The lexical fallback ignores generic question words and shows the hit
/// itself, even when the fact is well past the start of a long message.
#[tokio::test]
async fn chat_memory_returns_the_matching_passage_without_filler_hits() {
    let (_dir, db, old, _) = indexed_chat().await;
    let current = db.create_conversation("Nuevo").await.unwrap();
    let contents = format!(
        "{} Guardé la copia del pasaporte.",
        "Introducción larga. ".repeat(80)
    );
    let source = db
        .append_message(&old, MessageRole::User, &contents)
        .await
        .unwrap();
    let found = db
        .recall_chats(
            "¿Recordás lo dicho del pasaporte?",
            current.id.clone(),
            None,
            recall_deadline(),
        )
        .await
        .unwrap();
    assert_eq!(found[0].message_id, source.id);
    assert!(found[0].excerpt.contains("pasaporte"));
    assert!(
        db.recall_chats(
            "¿Qué habíamos dicho sobre la cotización del dólar?",
            current.id,
            None,
            recall_deadline()
        )
        .await
        .unwrap()
        .is_empty()
    );
}

/// Crea un índice aislado con acentos en título y cuerpo y un mensaje interno.
async fn indexed_chat() -> (tempfile::TempDir, SqliteRepository, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteRepository::open(dir.path().join("tasks.sqlite"))
        .await
        .unwrap();
    let chat = db
        .create_conversation("Revisión estratégica")
        .await
        .unwrap();
    let message = db
        .append_message(&chat.id, MessageRole::User, "Reunión en Córdoba")
        .await
        .unwrap();
    db.append_message(&chat.id, MessageRole::System, "ocultísimo")
        .await
        .unwrap();
    (dir, db, chat.id, message.id)
}

#[tokio::test]
async fn fts_matches_title_and_message_case_and_accents() {
    let (_dir, db, chat, message) = indexed_chat().await;
    // El comienzo de una palabra alcanza; el medio no.
    assert!(
        !db.search_conversations("revis", 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        db.search_conversations("vision", 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let titles = db.search_conversations("REVISION", 0, 10).await.unwrap();
    assert_eq!(titles.len(), 1);
    assert_eq!(titles[0].conversation_id, chat);
    assert_eq!(titles[0].message_id, None);
    let hits = db
        .search_conversations("reunion CORDOBA", 0, 10)
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].conversation_id, chat);
    assert_eq!(hits[0].message_id.as_deref(), Some(message.as_str()));
    assert_eq!(hits[0].ordinal, Some(1));
    assert!(
        db.search_conversations("ocultisimo", 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn fts_does_not_execute_quotes_or_query_operators() {
    let (_dir, db, _, _) = indexed_chat().await;
    assert_eq!(
        db.search_conversations("\"REUNIÓN\"", 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    for query in [
        "reunión OR revisión",
        "NEAR(reunión, revisión)",
        "title:revisión",
        "reu*ion",
        "\"",
        " \n\t",
    ] {
        assert!(
            db.search_conversations(query, 0, 10)
                .await
                .unwrap()
                .is_empty(),
            "{query:?}"
        );
    }
}

#[tokio::test]
async fn renaming_replaces_only_title_hits_and_deleting_purges_both_indexes() {
    let (dir, db, id, _) = indexed_chat().await;
    assert!(matches!(
        db.rename_conversation(&id, " \t ").await,
        Err(RepositoryError::InvalidInput)
    ));
    assert_eq!(
        db.rename_conversation(&id, "  Café  ").await.unwrap().title,
        "Café"
    );
    assert!(
        db.search_conversations("revision", 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        db.search_conversations("cafe", 0, 10).await.unwrap().len(),
        1
    );
    assert_eq!(
        db.search_conversations("reunion", 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    db.delete_conversation(&id, DeleteTasks::Detach)
        .await
        .unwrap();
    let raw = rusqlite::Connection::open(dir.path().join("tasks.sqlite")).unwrap();
    for sql in [
        "SELECT count(*) FROM conversation_fts WHERE conversation_fts MATCH 'cafe'",
        "SELECT count(*) FROM message_fts WHERE message_fts MATCH 'reunion'",
    ] {
        assert_eq!(
            raw.query_row(sql, [], |row| row.get::<_, u32>(0)).unwrap(),
            0
        );
    }
}

#[tokio::test]
async fn fts_links_keep_pointing_to_the_right_message_after_vacuum() {
    let (dir, db, id, _) = indexed_chat().await;
    let next = db.create_conversation("Segundo").await.unwrap();
    let message = db
        .append_message(&next.id, MessageRole::Assistant, "Jirafa")
        .await
        .unwrap();
    db.delete_conversation(&id, DeleteTasks::Detach)
        .await
        .unwrap();
    let path = dir.path().join("tasks.sqlite");
    drop(db);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("VACUUM")
        .unwrap();
    let db = SqliteRepository::open(&path).await.unwrap();
    let hits = db.search_conversations("jirafa", 0, 10).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].conversation_id, next.id);
    assert_eq!(hits[0].message_id.as_deref(), Some(message.id.as_str()));
}

#[tokio::test]
async fn memory_matches_conversation_contract() {
    contract(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_matches_conversation_contract() {
    let dir = tempfile::tempdir().unwrap();
    let repository = SqliteRepository::open(dir.path().join("tasks.sqlite"))
        .await
        .unwrap();
    contract(&repository).await;
}

#[tokio::test]
async fn sqlite_keeps_messages_in_order_after_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let id = {
        let store = SqliteRepository::open(&path).await.unwrap();
        let conversation = store.create_conversation("Persisted").await.unwrap();
        for text in ["one", "two", "three"] {
            store
                .append_message(&conversation.id, MessageRole::User, text)
                .await
                .unwrap();
        }
        conversation.id
    };
    let store = SqliteRepository::open(&path).await.unwrap();
    let messages = store.messages(&id).await.unwrap();
    let texts: Vec<_> = messages
        .iter()
        .map(|m| (m.ordinal, m.content.as_str()))
        .collect();
    assert_eq!(texts, [(1, "one"), (2, "two"), (3, "three")]);
    assert_eq!(store.recent_messages(&id, 2).await.unwrap(), messages[1..]);
    assert!(store.recent_messages(&id, 0).await.unwrap().is_empty());
    assert!(matches!(
        store.recent_messages("missing", 0).await,
        Err(RepositoryError::NotFound)
    ));
}

/// Fijar una conversación la sube al principio y sobrevive a reabrir la base.
async fn pinning(store: &(impl ConversationRepository + ?Sized)) {
    let old = store.create_conversation("Vieja").await.unwrap();
    let mid = store.create_conversation("Media").await.unwrap();
    let new = store.create_conversation("Nueva").await.unwrap();
    let order =
        |list: Vec<boetos_tasks::Conversation>| list.into_iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(
        order(store.list_conversations().await.unwrap()),
        [new.id.clone(), mid.id.clone(), old.id.clone()]
    );
    assert!(
        store
            .set_conversation_pinned(&old.id, true)
            .await
            .unwrap()
            .pinned
    );
    assert_eq!(
        order(store.list_conversations().await.unwrap()),
        [old.id.clone(), new.id.clone(), mid.id.clone()]
    );
    assert!(
        !store
            .set_conversation_pinned(&old.id, false)
            .await
            .unwrap()
            .pinned
    );
    assert_eq!(
        order(store.list_conversations().await.unwrap()),
        [new.id, mid.id, old.id]
    );
    assert!(matches!(
        store.set_conversation_pinned("no-existe", true).await,
        Err(RepositoryError::NotFound)
    ));
}

#[tokio::test]
async fn memory_pins_conversations() {
    pinning(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_pins_conversations() {
    let dir = tempfile::tempdir().unwrap();
    pinning(
        &SqliteRepository::open(dir.path().join("tasks.sqlite"))
            .await
            .unwrap(),
    )
    .await;
}

async fn finished_task(store: &(impl TaskStore + ?Sized), request: &str) -> (String, String) {
    let ids = store
        .register(request, &StartTaskInput::new("Summarize"))
        .await
        .unwrap()
        .ids;
    store
        .transition(&ids.attempt_id, Transition::Run)
        .await
        .unwrap()
        .unwrap();
    store
        .transition(
            &ids.attempt_id,
            Transition::Fail(ErrorCode::ProviderUnavailable),
        )
        .await
        .unwrap()
        .unwrap();
    (ids.task_id, ids.attempt_id)
}

async fn contract<S: TaskStore + ConversationRepository>(store: &S) {
    assert!(matches!(
        store.create_conversation("  ").await,
        Err(RepositoryError::InvalidInput)
    ));
    let first = store.create_conversation("First").await.unwrap();
    let second = store.create_conversation("Second").await.unwrap();
    let listed: Vec<_> = store
        .list_conversations()
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.title)
        .collect();
    assert_eq!(listed, ["Second", "First"], "newest first");

    // Ordinals are assigned by the store, from 1, without gaps.
    let a = store
        .append_message(&first.id, MessageRole::User, "hello")
        .await
        .unwrap();
    let b = store
        .append_message(&first.id, MessageRole::Assistant, "hi")
        .await
        .unwrap();
    let other = store
        .append_message(&second.id, MessageRole::User, "other")
        .await
        .unwrap();
    assert_eq!((a.ordinal, b.ordinal, other.ordinal), (1, 2, 1));
    let messages = store.messages(&first.id).await.unwrap();
    assert_eq!(
        messages
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>(),
        ["hello", "hi"]
    );
    assert_eq!(messages[1].role, MessageRole::Assistant);
    assert!(matches!(
        store
            .append_message("missing", MessageRole::User, "x")
            .await,
        Err(RepositoryError::NotFound)
    ));
    assert!(matches!(
        store.messages("missing").await,
        Err(RepositoryError::NotFound)
    ));

    // Concurrent appends stay unique and gapless.
    let texts: Vec<String> = (0..8).map(|i| format!("m{i}")).collect();
    let appends = texts
        .iter()
        .map(|text| store.append_message(&second.id, MessageRole::User, text));
    for result in futures_join(appends).await {
        result.unwrap();
    }
    let ordinals: Vec<_> = store
        .messages(&second.id)
        .await
        .unwrap()
        .iter()
        .map(|m| m.ordinal)
        .collect();
    assert_eq!(ordinals, (1..=9).collect::<Vec<_>>());

    // Detaching keeps the task and clears its link.
    let (detached_task, _) = finished_task(store, "detached").await;
    store.attach_task(&first.id, &detached_task).await.unwrap();
    assert_eq!(
        store.conversation_task_ids(&first.id).await.unwrap(),
        std::slice::from_ref(&detached_task)
    );
    let outcome = store
        .delete_conversation(&first.id, DeleteTasks::Detach)
        .await
        .unwrap();
    assert_eq!(outcome.messages_removed, 2);
    assert!(outcome.tasks_removed.is_empty());
    assert!(store.get_task(&detached_task).await.unwrap().is_some());
    assert!(matches!(
        store.messages(&first.id).await,
        Err(RepositoryError::NotFound)
    ));
    assert!(matches!(
        store
            .delete_conversation(&first.id, DeleteTasks::Detach)
            .await,
        Err(RepositoryError::NotFound)
    ));

    // An active task blocks deleting with tasks and nothing is removed.
    let third = store.create_conversation("Third").await.unwrap();
    store
        .append_message(&third.id, MessageRole::User, "keep")
        .await
        .unwrap();
    let live = store
        .register("live", &StartTaskInput::new("Live"))
        .await
        .unwrap()
        .ids;
    store.attach_task(&third.id, &live.task_id).await.unwrap();
    assert!(matches!(
        store
            .delete_conversation(&third.id, DeleteTasks::Include)
            .await,
        Err(RepositoryError::Busy)
    ));
    assert_eq!(store.messages(&third.id).await.unwrap().len(), 1);

    // Once stopped, including tasks removes messages, tasks and their history together.
    store
        .transition(&live.attempt_id, Transition::Run)
        .await
        .unwrap()
        .unwrap();
    store
        .transition(&live.attempt_id, Transition::Interrupt)
        .await
        .unwrap()
        .unwrap();
    let before = store.snapshot().await.unwrap().cursor;
    let outcome = store
        .delete_conversation(&third.id, DeleteTasks::Include)
        .await
        .unwrap();
    assert_eq!(outcome.messages_removed, 1);
    assert_eq!(outcome.tasks_removed.len(), 1);
    let tombstone = &outcome.tasks_removed[0];
    assert_eq!(tombstone.event_type, EventType::TaskDeleted);
    assert_eq!(tombstone.task_id, live.task_id);
    assert_eq!(tombstone.seq, before + 1);
    assert!(store.get_task(&live.task_id).await.unwrap().is_none());
    assert_eq!(store.snapshot().await.unwrap().cursor, tombstone.seq);
    // The unrelated detached task is untouched.
    assert!(store.get_task(&detached_task).await.unwrap().is_some());
}

/// Polls the futures together without another dependency.
async fn futures_join<T>(futures: impl IntoIterator<Item = impl Future<Output = T>>) -> Vec<T> {
    let mut set = Vec::new();
    for future in futures {
        set.push(Box::pin(future));
    }
    let mut results: Vec<Option<T>> = set.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (slot, future) in results.iter_mut().zip(set.iter_mut()) {
            if slot.is_none() {
                match future.as_mut().poll(cx) {
                    std::task::Poll::Ready(value) => *slot = Some(value),
                    std::task::Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    results.into_iter().flatten().collect()
}

/// El teléfono pagina por actividad: un mensaje o un chat nuevo suben al principio.
#[tokio::test]
async fn chats_are_paged_by_their_latest_activity() {
    let dir = std::env::temp_dir().join(format!("boetos-activity-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = SqliteRepository::open(&dir.join("t.db")).await.unwrap();
    let old = db.create_conversation("vieja").await.unwrap();
    db.create_conversation("media").await.unwrap();
    db.create_conversation("nueva").await.unwrap();
    db.append_message(&old.id, MessageRole::User, "hola")
        .await
        .unwrap();

    let first = db.conversations_by_activity(None, 2).await.unwrap();
    let titles: Vec<_> = first.iter().map(|(chat, _)| chat.title.as_str()).collect();
    assert_eq!(titles, ["vieja", "nueva"]);
    let (chat, activity) = first.last().unwrap();
    let cursor = (*activity, chat.created_at.clone(), chat.id.clone());
    let rest = db.conversations_by_activity(Some(cursor), 2).await.unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].0.title, "media");
    let _ = std::fs::remove_dir_all(dir);
}
