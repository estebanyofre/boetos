use std::{
    future::pending,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio::{
    sync::{Mutex, broadcast, mpsc, watch},
    time::{Instant, sleep_until},
};
use tokio_util::sync::CancellationToken;

use crate::{
    ActivityEvent, ActivitySnapshot, AttemptMetadata, AttemptState, ErrorCode, ExecutionObserver,
    ExecutionOutcome, ExecutionRequest, Registration, RepositoryError, Stage, StartTaskInput,
    StartedTask, StreamChunk, Task, TaskExecutor, TaskHistoryCursor, TaskStore, Transition,
    executor::Observation, repository::storage,
};

#[derive(Clone, Copy, Debug)]
pub struct TimeLimits {
    pub cancel_confirmation: Duration,
    pub provider_inactivity: Duration,
    pub total_attempt: Duration,
}

impl Default for TimeLimits {
    fn default() -> Self {
        Self {
            cancel_confirmation: Duration::from_secs(10),
            provider_inactivity: Duration::from_secs(30),
            total_attempt: Duration::from_secs(300),
        }
    }
}

/// Tasks removed per transaction when purging history.
const PURGE_BATCH: u32 = 100;

#[derive(Clone)]
pub struct TaskService(Arc<Service>);

struct Service {
    store: Arc<dyn TaskStore>,
    executor: Arc<dyn TaskExecutor>,
    limits: TimeLimits,
    activity: broadcast::Sender<ActivityEvent>,
    stream: broadcast::Sender<StreamChunk>,
    closing: AtomicBool,
    // Serializes lifecycle commands and publication so committed events are emitted in order.
    active: Mutex<Option<Active>>,
}

struct Active {
    ids: StartedTask,
    cancellation: CancellationToken,
    cancellation_deadline: Option<Instant>,
    completion: watch::Receiver<Option<Result<(), String>>>,
}

impl TaskService {
    pub fn new(
        store: Arc<dyn TaskStore>,
        executor: Arc<dyn TaskExecutor>,
        limits: TimeLimits,
    ) -> Self {
        let (activity, _) = broadcast::channel(128);
        let (stream, _) = broadcast::channel(128);
        Self(Arc::new(Service {
            store,
            executor,
            limits,
            activity,
            stream,
            closing: AtomicBool::new(false),
            active: Mutex::new(None),
        }))
    }

    /// Call once at host startup before registering task commands.
    pub async fn recover(&self) -> Result<(), RepositoryError> {
        let service = self.clone();
        tokio::spawn(async move {
            let active = service.0.active.lock().await;
            if active.is_some() {
                return Err(RepositoryError::Busy);
            }
            for event in service.0.store.recover().await? {
                service.publish(event);
            }
            Ok(())
        })
        .await
        .map_err(storage)?
    }

    pub fn subscribe_activity(&self) -> broadcast::Receiver<ActivityEvent> {
        self.0.activity.subscribe()
    }

    /// Partial text is ephemeral; filter by attempt ID. Lag does not change the final result.
    pub fn subscribe_stream(&self) -> broadcast::Receiver<StreamChunk> {
        self.0.stream.subscribe()
    }

    pub async fn get_activity(&self) -> Result<ActivitySnapshot, RepositoryError> {
        self.0.store.snapshot().await
    }

    /// Reads the next older history page before `before`, propagating repository errors.
    pub async fn history_before(
        &self,
        before: TaskHistoryCursor,
    ) -> Result<ActivitySnapshot, RepositoryError> {
        self.0.store.task_history_before(before).await
    }

    pub async fn get_task(&self, task_id: &str) -> Result<Option<Task>, RepositoryError> {
        self.0.store.get_task(task_id).await
    }

    /// Reject new work and wait for cancellation (or interruption) before exiting.
    pub async fn shutdown(&self) -> Result<(), RepositoryError> {
        let Some((ids, mut completion)) = ({
            let active = self.0.active.lock().await;
            self.0.closing.store(true, Ordering::Relaxed);
            active
                .as_ref()
                .map(|run| (run.ids.clone(), run.completion.clone()))
        }) else {
            return Ok(());
        };
        match self.cancel_task(&ids.task_id).await {
            Ok(state) if !state.is_terminal() => (),
            Ok(_) | Err(RepositoryError::NotFound) => return Ok(()),
            Err(error) => return Err(error),
        }
        let outcome = completion
            .wait_for(Option::is_some)
            .await
            .map_err(storage)?;
        match &*outcome {
            Some(Ok(())) => Ok(()),
            Some(Err(error)) => Err(storage(error)),
            None => Err(storage("worker ended without reporting its outcome")),
        }
    }

    pub async fn start_task(
        &self,
        request_id: String,
        input: StartTaskInput,
    ) -> Result<StartedTask, RepositoryError> {
        self.register(input, request_id, false).await
    }

    pub async fn retry_task(
        &self,
        task_id: String,
        input: StartTaskInput,
    ) -> Result<StartedTask, RepositoryError> {
        self.register(input, task_id, true).await
    }

    async fn register(
        &self,
        input: StartTaskInput,
        id: String,
        retry: bool,
    ) -> Result<StartedTask, RepositoryError> {
        let service = self.clone();
        // The host may drop an IPC reply; registration and worker launch must still finish together.
        tokio::spawn(async move {
            let mut active = service.0.active.lock().await;
            if service.0.closing.load(Ordering::Relaxed) {
                return Err(RepositoryError::ShuttingDown);
            }
            let Registration { ids, event } = if retry {
                service.0.store.retry(&id, &input).await?
            } else {
                service.0.store.register(&id, &input).await?
            };
            if let Some(event) = event {
                let cancellation = CancellationToken::new();
                let (done, completion) = watch::channel(None);
                *active = Some(Active {
                    ids: ids.clone(),
                    cancellation: cancellation.clone(),
                    cancellation_deadline: None,
                    completion,
                });
                service.publish(event);
                let run_ids = ids.clone();
                let worker = service.clone();
                let deadline = Instant::now() + worker.0.limits.total_attempt;
                tokio::spawn(async move {
                    let outcome = match worker.run(&run_ids, input, cancellation, deadline).await {
                        Ok(()) => Ok(()),
                        Err(error) => {
                            eprintln!("task attempt {} failed: {error}", run_ids.attempt_id);
                            let mut state = RunState::new();
                            worker
                                .finish(&run_ids, Transition::Interrupt, &mut state)
                                .await
                                .map(|_| ())
                                .map_err(|error| error.to_string())
                        }
                    };
                    let _ = done.send(Some(outcome));
                });
            }
            Ok(ids)
        })
        .await
        .map_err(storage)?
    }

    pub async fn cancel_task(&self, task_id: &str) -> Result<AttemptState, RepositoryError> {
        let service = self.clone();
        let task_id = task_id.to_owned();
        tokio::spawn(async move {
            let mut active = service.0.active.lock().await;
            let task = service
                .0
                .store
                .get_task(&task_id)
                .await?
                .ok_or(RepositoryError::NotFound)?;
            let attempt = task.attempts.last().ok_or(RepositoryError::NotFound)?;
            let change = match attempt.state {
                AttemptState::Queued => Transition::CancelQueued,
                AttemptState::Running => Transition::RequestCancellation,
                state => return Ok(state),
            };
            let event = service
                .0
                .store
                .transition(&attempt.id, change)
                .await?
                .ok_or_else(|| storage("task state changed outside the service"))?;
            let state = event.state;
            if let Some(run) = active
                .as_mut()
                .filter(|run| run.ids.attempt_id == attempt.id)
            {
                run.cancellation_deadline =
                    Some(Instant::now() + service.0.limits.cancel_confirmation);
                run.cancellation.cancel();
                if state.is_terminal() {
                    *active = None;
                }
            }
            service.publish(event);
            Ok(state)
        })
        .await
        .map_err(storage)?
    }

    /// Purges terminal history whose last attempt ended before `cutoff` (RFC 3339 UTC) and
    /// publishes one tombstone per removed task on the activity channel, like `delete_task`.
    /// Active attempts are never removed. It works in batches so other writes get their turn.
    pub async fn purge_history_before(
        &self,
        cutoff: &str,
    ) -> Result<Vec<ActivityEvent>, RepositoryError> {
        let service = self.clone();
        let cutoff = cutoff.to_owned();
        tokio::spawn(async move {
            let mut purged = Vec::new();
            loop {
                let events = service
                    .0
                    .store
                    .purge_history_before(&cutoff, PURGE_BATCH)
                    .await?;
                if events.is_empty() {
                    return Ok(purged);
                }
                service.publish_events(events.iter().cloned());
                purged.extend(events);
            }
        })
        .await
        .map_err(storage)?
    }

    pub async fn delete_task(&self, task_id: &str) -> Result<(), RepositoryError> {
        let service = self.clone();
        let task_id = task_id.to_owned();
        tokio::spawn(async move {
            let _active = service.0.active.lock().await;
            let event = service.0.store.delete_task(&task_id).await?;
            service.publish(event);
            Ok(())
        })
        .await
        .map_err(storage)?
    }

    /// Publishes events committed outside the service, such as the tombstones returned by
    /// `ConversationRepository::delete_conversation`, to `subscribe_activity` listeners.
    pub fn publish_events(&self, events: impl IntoIterator<Item = ActivityEvent>) {
        events.into_iter().for_each(|event| self.publish(event));
    }

    fn publish(&self, event: ActivityEvent) {
        let _ = self.0.activity.send(event);
    }

    async fn run(
        &self,
        ids: &StartedTask,
        input: StartTaskInput,
        cancellation: CancellationToken,
        total_deadline: Instant,
    ) -> Result<(), RepositoryError> {
        {
            let active = self.0.active.lock().await;
            if !active.as_ref().is_some_and(|run| run.ids == *ids) {
                return Ok(());
            }
            if let Some(event) = self
                .0
                .store
                .transition(&ids.attempt_id, Transition::Run)
                .await?
            {
                self.publish(event);
            }
            if let Some(event) = self
                .0
                .store
                .transition(&ids.attempt_id, Transition::Stage(Stage::PreparingInput))
                .await?
            {
                self.publish(event);
            }
        }
        let (observer, mut observations) = mpsc::channel(32);
        let request = ExecutionRequest {
            ids: ids.clone(),
            input,
            observer: ExecutionObserver(observer),
            cancellation: cancellation.clone(),
        };
        let execution = self.0.executor.execute(request);
        tokio::pin!(execution);
        let mut execution_done = false;
        let mut observations_open = true;
        let mut state = RunState::new();
        let mut cancel_deadline = None;

        loop {
            tokio::select! {
                biased;
                _ = cancellation.cancelled(), if cancel_deadline.is_none() => {
                    let active = self.0.active.lock().await;
                    let Some(run) = active.as_ref().filter(|run| run.ids == *ids) else {
                        return Ok(());
                    };
                    cancel_deadline = run.cancellation_deadline;
                }
                _ = wait_until(cancel_deadline) => {
                    self.finish(ids, Transition::Interrupt, &mut state).await?;
                    return Ok(());
                }
                _ = sleep_until(total_deadline), if cancel_deadline.is_none() => {
                    if self.finish(ids, Transition::Fail(ErrorCode::AttemptTimeout), &mut state).await? {
                        cancellation.cancel();
                        return Ok(());
                    }
                }
                _ = wait_until(state.inactivity), if cancel_deadline.is_none() => {
                    if self.finish(ids, Transition::Fail(ErrorCode::ProviderTimeout), &mut state).await? {
                        cancellation.cancel();
                        return Ok(());
                    }
                }
                observation = observations.recv(), if observations_open => {
                    match observation {
                        Some(observation) if cancel_deadline.is_none() => {
                            self.observe(ids, observation, &mut state).await?;
                        }
                        Some(_) => (),
                        None => observations_open = false,
                    }
                }
                outcome = &mut execution, if !execution_done => {
                    execution_done = true;
                    // An executor can send observations and finish in the same poll.
                    // Preserve their order before publishing a terminal state.
                    observations.close();
                    while let Ok(observation) = observations.try_recv() {
                        if cancel_deadline.is_none() {
                            self.observe(ids, observation, &mut state).await?;
                        }
                    }
                    let change = match outcome {
                        ExecutionOutcome::Completed(result) => Transition::Complete(result),
                        ExecutionOutcome::Failed(error) => Transition::Fail(error),
                        ExecutionOutcome::LostSession => Transition::Interrupt,
                        ExecutionOutcome::Cancelled if cancellation.is_cancelled() => Transition::ConfirmCancellation,
                        ExecutionOutcome::Cancelled => Transition::Interrupt,
                    };
                    if self.finish(ids, change, &mut state).await? {
                        return Ok(());
                    }
                }
            }
        }
    }

    async fn observe(
        &self,
        ids: &StartedTask,
        observation: Observation,
        state: &mut RunState,
    ) -> Result<(), RepositoryError> {
        let active = self.0.active.lock().await;
        if !active
            .as_ref()
            .is_some_and(|run| run.ids == *ids && run.cancellation_deadline.is_none())
        {
            return Ok(());
        }
        match observation {
            Observation::Stage(stage) => {
                if let Some(event) = self
                    .0
                    .store
                    .transition(&ids.attempt_id, Transition::Stage(stage))
                    .await?
                {
                    match stage {
                        // Provider-call stages arm the watchdog at stage entry, so a
                        // provider that stops answering fails even before any text
                        // arrives. `Delegating` dispatches subtasks through the
                        // provider and `Consolidating` merges their results there;
                        // `Planning` prepares the plan locally without any network
                        // call, so it falls into the catch-all below and never
                        // arms the watchdog.
                        Stage::Sending
                        | Stage::Streaming
                        | Stage::Delegating
                        | Stage::Consolidating => {
                            state.inactivity.get_or_insert_with(|| {
                                Instant::now() + self.0.limits.provider_inactivity
                            });
                        }
                        _ => state.inactivity = None,
                    }
                    self.publish(event);
                }
            }
            Observation::Metadata(patch) => {
                state.metadata.merge(&patch);
                self.0
                    .store
                    .record_metadata(&ids.attempt_id, &patch)
                    .await?;
            }
            Observation::ProviderData(text) => {
                state.inactivity = Some(Instant::now() + self.0.limits.provider_inactivity);
                if let Some(text) = text {
                    if state.metadata.first_token_ms.is_none() {
                        state.metadata.first_token_ms = Some(millis(state.started));
                    }
                    let _ = self.0.stream.send(StreamChunk {
                        task_id: ids.task_id.clone(),
                        attempt_id: ids.attempt_id.clone(),
                        text,
                    });
                }
            }
        }
        Ok(())
    }

    /// Applies a terminal change together with the metadata gathered during the run.
    async fn finish(
        &self,
        ids: &StartedTask,
        change: Transition,
        state: &mut RunState,
    ) -> Result<bool, RepositoryError> {
        let mut active = self.0.active.lock().await;
        if !active.as_ref().is_some_and(|run| run.ids == *ids) {
            return Ok(true);
        }
        state.metadata.duration_ms = Some(millis(state.started));
        if let Some(event) = self
            .0
            .store
            .transition_with_metadata(&ids.attempt_id, change, &state.metadata)
            .await?
        {
            self.publish(event);
            *active = None;
            return Ok(true);
        }
        Ok(false)
    }
}

/// Facts the worker observes while one attempt runs.
struct RunState {
    inactivity: Option<Instant>,
    metadata: AttemptMetadata,
    started: Instant,
}

impl RunState {
    fn new() -> Self {
        Self {
            inactivity: None,
            metadata: AttemptMetadata::default(),
            started: Instant::now(),
        }
    }
}

fn millis(since: Instant) -> u32 {
    u32::try_from(since.elapsed().as_millis()).unwrap_or(u32::MAX)
}

async fn wait_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => pending().await,
    }
}
