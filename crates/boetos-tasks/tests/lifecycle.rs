use std::{sync::Arc, time::Duration};

use boetos_tasks::{
    ActivityEvent, AttemptState, ControlledExecutor, ErrorCode, ExecutionOutcome, MemoryRepository,
    Stage, StartTaskInput, TaskResult, TaskService, TimeLimits,
};
use tokio::sync::broadcast;

#[tokio::test(start_paused = true)]
async fn a_late_result_does_not_confirm_cancellation_or_replace_it() {
    let (executor, mut runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(executor),
        TimeLimits::default(),
    );
    let mut activity = service.subscribe_activity();
    let started = service
        .start_task("request-1".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    assert_eq!(run.attempt_id, started.attempt_id);
    assert_eq!(
        service.cancel_task(&started.task_id).await.unwrap(),
        AttemptState::Cancelling
    );
    run.cancelled().await;
    run.finish(ExecutionOutcome::Completed(TaskResult::summary("Late")))
        .unwrap();

    let terminal = terminal_event(&mut activity, 11).await;
    assert_eq!(terminal.state, AttemptState::Interrupted);
    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    assert!(task.attempts[0].result.is_none());
}

#[tokio::test(start_paused = true)]
async fn acknowledges_cancellation_before_its_deadline() {
    let (executor, mut runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(executor),
        TimeLimits::default(),
    );
    let mut activity = service.subscribe_activity();
    let started = service
        .start_task("request".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    service.cancel_task(&started.task_id).await.unwrap();
    run.cancelled().await;
    run.finish(ExecutionOutcome::Cancelled).unwrap();
    assert_eq!(
        terminal_event(&mut activity, 1).await.state,
        AttemptState::Cancelled
    );
}

#[tokio::test(start_paused = true)]
async fn provider_data_extends_the_inactivity_deadline() {
    let (executor, mut runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(executor),
        TimeLimits {
            provider_inactivity: Duration::from_secs(5),
            ..TimeLimits::default()
        },
    );
    let mut activity = service.subscribe_activity();
    let mut stream = service.subscribe_stream();
    let started = service
        .start_task("request".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    run.observer.stage(Stage::Sending).await;
    while activity.recv().await.unwrap().stage != Some(Stage::Sending) {}
    tokio::time::advance(Duration::from_secs(4)).await;
    run.observer.provider_data(Some("Draft".into())).await;
    assert_eq!(stream.recv().await.unwrap().text, "Draft");
    assert!(
        tokio::time::timeout(Duration::from_secs(4), activity.recv())
            .await
            .is_err()
    );
    let terminal = terminal_event(&mut activity, 2).await;
    assert_eq!(terminal.state, AttemptState::Failed);
    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    assert_eq!(
        task.attempts[0].error_code,
        Some(ErrorCode::ProviderTimeout)
    );
    run.cancelled().await;
}

#[tokio::test(start_paused = true)]
async fn total_timeout_covers_preparation_and_discards_late_results() {
    let (executor, mut runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(executor),
        TimeLimits {
            total_attempt: Duration::from_secs(2),
            ..TimeLimits::default()
        },
    );
    let mut activity = service.subscribe_activity();
    let started = service
        .start_task("request".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    assert_eq!(
        terminal_event(&mut activity, 3).await.state,
        AttemptState::Failed
    );
    run.cancelled().await;
    assert!(
        run.finish(ExecutionOutcome::Completed(TaskResult::summary("Late")))
            .is_err()
    );
    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    assert_eq!(task.attempts[0].error_code, Some(ErrorCode::AttemptTimeout));
    assert!(task.attempts[0].result.is_none());
}

#[tokio::test(start_paused = true)]
async fn the_demo_completes_with_persisted_stages_and_a_result() {
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(boetos_tasks::SimulatedExecutor),
        TimeLimits::default(),
    );
    let mut activity = service.subscribe_activity();
    let mut stream = service.subscribe_stream();
    let started = service
        .start_task("demo".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let mut stages = Vec::new();
    loop {
        let event = activity.recv().await.unwrap();
        stages.extend(event.stage);
        if event.state == AttemptState::Completed {
            break;
        }
    }
    assert_eq!(
        stages,
        [
            Stage::PreparingInput,
            Stage::Sending,
            Stage::Streaming,
            Stage::Verifying
        ]
    );
    let draft = stream.recv().await.unwrap();
    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    assert_eq!(draft.attempt_id, started.attempt_id);
    assert_eq!(
        task.attempts[0].result.as_ref().unwrap().summary,
        draft.text
    );
    // The demo executor reports QUAL-05 metadata through the observer.
    let metadata = &task.attempts[0].metadata;
    assert_eq!(metadata.provider_id.as_deref(), Some("simulated"));
    assert!(metadata.model.is_some() && metadata.prompt_version.is_some());
    assert!(metadata.params.is_some());
    assert!(metadata.input_tokens.is_some_and(|tokens| tokens > 0));
    assert!(metadata.output_tokens.is_some_and(|tokens| tokens > 0));
    assert!(metadata.first_token_ms.is_some());
    assert!(metadata.duration_ms.is_some_and(|ms| ms >= 1200));
}

#[tokio::test(start_paused = true)]
async fn shutdown_stops_the_active_attempt_and_rejects_new_work() {
    let (executor, mut runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(executor),
        TimeLimits::default(),
    );
    let started = service
        .start_task("request".into(), StartTaskInput::new("Summarize"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    let (shutdown, ()) = tokio::join!(service.shutdown(), async {
        run.cancelled().await;
        run.finish(ExecutionOutcome::Cancelled).unwrap();
    });
    shutdown.unwrap();
    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    assert_eq!(task.attempts[0].state, AttemptState::Cancelled);
    assert!(matches!(
        service
            .start_task("new".into(), StartTaskInput::new("Other"))
            .await,
        Err(boetos_tasks::RepositoryError::ShuttingDown)
    ));
}

#[tokio::test(start_paused = true)]
async fn planning_prepares_locally_while_delegating_arms_the_watchdog() {
    let (executor, mut runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(executor),
        TimeLimits {
            provider_inactivity: Duration::from_secs(5),
            ..TimeLimits::default()
        },
    );
    let mut activity = service.subscribe_activity();
    let started = service
        .start_task("request".into(), StartTaskInput::new("Delegate"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    // Sending arms the watchdog; Planning is local preparation and clears it.
    run.observer.stage(Stage::Sending).await;
    while activity.recv().await.unwrap().stage != Some(Stage::Sending) {}
    run.observer.stage(Stage::Planning).await;
    while activity.recv().await.unwrap().stage != Some(Stage::Planning) {}
    // A long local plan must not fail the attempt: 30 s pass with a 5 s limit
    // and the attempt is still running.
    tokio::time::advance(Duration::from_secs(30)).await;
    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    assert_eq!(task.attempts[0].state, AttemptState::Running);
    // Delegating dispatches subtasks through the provider: it arms the
    // watchdog at stage entry, before the first fragment.
    run.observer.stage(Stage::Delegating).await;
    while activity.recv().await.unwrap().stage != Some(Stage::Delegating) {}
    let terminal = terminal_event(&mut activity, 6).await;
    assert_eq!(terminal.state, AttemptState::Failed);
    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    assert_eq!(
        task.attempts[0].error_code,
        Some(ErrorCode::ProviderTimeout)
    );
    run.cancelled().await;
}

#[tokio::test(start_paused = true)]
async fn consolidating_arms_the_watchdog_before_the_first_fragment() {
    let (executor, mut runs) = ControlledExecutor::new();
    let service = TaskService::new(
        Arc::new(MemoryRepository::default()),
        Arc::new(executor),
        TimeLimits {
            provider_inactivity: Duration::from_secs(5),
            ..TimeLimits::default()
        },
    );
    let mut activity = service.subscribe_activity();
    let started = service
        .start_task("request".into(), StartTaskInput::new("Delegate"))
        .await
        .unwrap();
    let run = runs.recv().await.unwrap();
    // Consolidating merges subagent results through the provider: a silent
    // call fails by inactivity even if no fragment ever arrives.
    run.observer.stage(Stage::Consolidating).await;
    while activity.recv().await.unwrap().stage != Some(Stage::Consolidating) {}
    let terminal = terminal_event(&mut activity, 6).await;
    assert_eq!(terminal.state, AttemptState::Failed);
    let task = service.get_task(&started.task_id).await.unwrap().unwrap();
    assert_eq!(
        task.attempts[0].error_code,
        Some(ErrorCode::ProviderTimeout)
    );
    run.cancelled().await;
}

async fn terminal_event(
    activity: &mut broadcast::Receiver<ActivityEvent>,
    seconds: u64,
) -> ActivityEvent {
    tokio::time::timeout(Duration::from_secs(seconds), async {
        loop {
            let event = activity.recv().await.unwrap();
            if event.state.is_terminal() {
                return event;
            }
        }
    })
    .await
    .unwrap()
}
