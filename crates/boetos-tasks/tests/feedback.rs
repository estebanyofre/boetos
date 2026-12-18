use boetos_tasks::{
    ErrorCode, FeedbackRating, FeedbackRepository, MemoryRepository, NewFeedback, RepositoryError,
    SqliteRepository, StartTaskInput, TaskStore, Transition,
};

#[tokio::test]
async fn memory_matches_feedback_contract() {
    contract(&MemoryRepository::default()).await;
}

#[tokio::test]
async fn sqlite_matches_feedback_contract() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let repository = SqliteRepository::open(&path).await.unwrap();
    // The task that keeps its rating at the end of the contract.
    let task_id = contract(&repository).await;
    drop(repository);
    // Ratings survive a reopen.
    let reopened = SqliteRepository::open(&path).await.unwrap();
    let ratings = reopened.feedback_for_task(&task_id).await.unwrap();
    assert_eq!(ratings.len(), 1);
    assert_eq!(ratings[0].rating, FeedbackRating::Down);
}

async fn finished_attempt(store: &(impl TaskStore + ?Sized), request: &str) -> (String, String) {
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

async fn contract(store: &(impl TaskStore + FeedbackRepository + ?Sized)) -> String {
    let (task_id, attempt_id) = finished_attempt(store, "rated").await;
    let created = store
        .save_feedback(&NewFeedback {
            task_id: task_id.clone(),
            attempt_id: attempt_id.clone(),
            rating: FeedbackRating::Up,
            reason: Some("  exactly what I needed  ".into()),
        })
        .await
        .unwrap();
    assert_eq!(created.rating, FeedbackRating::Up);
    assert_eq!(created.reason.as_deref(), Some("exactly what I needed"));
    assert_eq!(created.created_at, created.updated_at);
    assert_eq!(
        store.feedback_for_attempt(&attempt_id).await.unwrap(),
        Some(created.clone())
    );

    // Saving again on the same attempt replaces the rating, keeping the original timestamp.
    let updated = store
        .save_feedback(&NewFeedback {
            task_id: task_id.clone(),
            attempt_id: attempt_id.clone(),
            rating: FeedbackRating::Down,
            reason: None,
        })
        .await
        .unwrap();
    assert_eq!(updated.id, created.id);
    assert_eq!(updated.created_at, created.created_at);
    assert!(updated.updated_at >= created.updated_at);
    assert_eq!(updated.rating, FeedbackRating::Down);
    assert_eq!(updated.reason, None);
    let all = store.feedback_for_task(&task_id).await.unwrap();
    assert_eq!(all.len(), 1, "one rating per attempt");

    // A blank reason is stored as absent; an oversized one is rejected whole.
    let blank = store
        .save_feedback(&NewFeedback {
            task_id: task_id.clone(),
            attempt_id: attempt_id.clone(),
            rating: FeedbackRating::Up,
            reason: Some("   ".into()),
        })
        .await
        .unwrap();
    assert_eq!(blank.reason, None);
    let oversized = NewFeedback {
        task_id: task_id.clone(),
        attempt_id: attempt_id.clone(),
        rating: FeedbackRating::Up,
        reason: Some("x".repeat(1001)),
    };
    assert!(matches!(
        store.save_feedback(&oversized).await,
        Err(RepositoryError::InvalidInput)
    ));
    assert_eq!(store.feedback_for_task(&task_id).await.unwrap().len(), 1);

    // Second task and attempt, oldest first in feedback_for_task.
    let (other_task, other_attempt) = finished_attempt(store, "second").await;
    store
        .save_feedback(&NewFeedback {
            task_id: other_task.clone(),
            attempt_id: other_attempt.clone(),
            rating: FeedbackRating::Down,
            reason: None,
        })
        .await
        .unwrap();
    let ratings = store.feedback_for_task(&task_id).await.unwrap();
    assert_eq!(ratings.len(), 1);
    // An unknown or unrated attempt is simply unrated.
    assert_eq!(store.feedback_for_attempt("missing").await.unwrap(), None);
    assert!(
        store
            .feedback_for_attempt(&other_attempt)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        store.feedback_for_task("missing").await.unwrap(),
        Vec::new()
    );

    // Cross-task references are refused: the attempt must belong to the task.
    let mismatch = NewFeedback {
        task_id: other_task.clone(),
        attempt_id: attempt_id.clone(),
        rating: FeedbackRating::Up,
        reason: None,
    };
    assert!(matches!(
        store.save_feedback(&mismatch).await,
        Err(RepositoryError::NotFound)
    ));
    let unknown_task = NewFeedback {
        task_id: "missing".into(),
        attempt_id: attempt_id.clone(),
        rating: FeedbackRating::Up,
        reason: None,
    };
    assert!(matches!(
        store.save_feedback(&unknown_task).await,
        Err(RepositoryError::NotFound)
    ));

    // Deleting a task removes its ratings in the same transaction.
    store.delete_task(&task_id).await.unwrap();
    assert_eq!(store.feedback_for_task(&task_id).await.unwrap(), Vec::new());
    assert_eq!(
        store.feedback_for_task(&other_task).await.unwrap().len(),
        1,
        "the other task keeps its rating"
    );
    other_task
}
