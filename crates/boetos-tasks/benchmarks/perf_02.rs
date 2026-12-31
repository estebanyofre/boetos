//! Run with `cargo bench --manifest-path crates/boetos-tasks/benchmarks/Cargo.toml --bench perf_02`.
//! Transition timings include the committed event and any result; snapshot timings
//! include materializing and dropping the projection with a warm reader. The preferences,
//! conversations and metadata groups time one port call each; ppend_message is timed
//! on a fresh conversation per sample, so it covers appends to a short conversation.

use std::{
    hint::black_box,
    time::{Duration, Instant},
};

use boetos_tasks::{
    AttemptMetadata, AttemptState, ConversationRepository, MemoryRepository, MessageRole,
    PreferencesPatch, PreferencesRepository, SqliteRepository, Stage, StartTaskInput, TaskResult,
    TASK_HISTORY_PAGE_SIZE, TaskStore, Transition,
};
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use tokio::runtime::{Builder, Runtime};

fn perf_02(criterion: &mut Criterion) {
    let runtime = Builder::new_current_thread().enable_all().build().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let sqlite = runtime
        .block_on(SqliteRepository::open(
            directory.path().join("tasks.sqlite"),
        ))
        .unwrap();
    let memory = MemoryRepository::default();
    let stores: [(&str, &dyn TaskStore); 2] = [("memory", &memory), ("sqlite_wal", &sqlite)];

    transitions(criterion, &runtime, &stores);
    snapshots(criterion, &runtime, &stores);
    ports(criterion, &runtime, "memory", &memory);
    ports(criterion, &runtime, "sqlite_wal", &sqlite);
}

fn transitions(criterion: &mut Criterion, runtime: &Runtime, stores: &[(&str, &dyn TaskStore)]) {
    let mut group = criterion.benchmark_group("transitions");
    let input = StartTaskInput::new("Summarize a change");
    let result = TaskResult::summary("One change with no references.");

    for &(backend, store) in stores {
        for (name, stage, target) in [
            (
                "sending_to_streaming",
                Stage::Sending,
                Transition::Stage(Stage::Streaming),
            ),
            (
                "running_to_completed",
                Stage::Verifying,
                Transition::Complete(result.clone()),
            ),
        ] {
            group.bench_function(BenchmarkId::new(backend, name), |bench| {
                // A store allows only one active attempt. Prepare and remove one fixture
                // per iteration, excluding both operations from the measured duration.
                bench.iter_custom(|iterations| {
                    let mut measured = Duration::ZERO;
                    for _ in 0..iterations {
                        let ids = runtime.block_on(async {
                            let ids = store.register("transition", &input).await.unwrap().ids;
                            store
                                .transition(&ids.attempt_id, Transition::Run)
                                .await
                                .unwrap()
                                .unwrap();
                            store
                                .transition(&ids.attempt_id, Transition::Stage(stage))
                                .await
                                .unwrap()
                                .unwrap();
                            ids
                        });
                        let change = target.clone();
                        let started = Instant::now();
                        let event = runtime.block_on(store.transition(&ids.attempt_id, change));
                        measured += started.elapsed();
                        let event = black_box(event.unwrap().unwrap());

                        runtime.block_on(async {
                            if event.state == AttemptState::Running {
                                store
                                    .transition(&ids.attempt_id, Transition::Interrupt)
                                    .await
                                    .unwrap()
                                    .unwrap();
                            }
                            store.delete_task(&ids.task_id).await.unwrap();
                        });
                    }
                    measured
                });
            });
        }
    }
    group.finish();
}

fn snapshots(criterion: &mut Criterion, runtime: &Runtime, stores: &[(&str, &dyn TaskStore)]) {
    let mut group = criterion.benchmark_group("snapshot");
    let input = StartTaskInput::new("Summarize a change");
    let result = TaskResult::summary("One change with no references.");
    for &(backend, store) in stores {
        let mut loaded = 0;
        for count in [0, 100, 1_000] {
            runtime.block_on(async {
                for index in loaded..count {
                    let ids = store
                        .register(&format!("snapshot-{index}"), &input)
                        .await
                        .unwrap()
                        .ids;
                    store
                        .transition(&ids.attempt_id, Transition::Run)
                        .await
                        .unwrap()
                        .unwrap();
                    store
                        .transition(&ids.attempt_id, Transition::Complete(result.clone()))
                        .await
                        .unwrap()
                        .unwrap();
                }
                // Open the read connection before timing steady-state snapshots.
                assert_eq!(
                    store.snapshot().await.unwrap().tasks.len(),
                    count.min(TASK_HISTORY_PAGE_SIZE)
                );
            });
            group.bench_function(BenchmarkId::new(backend, count), |bench| {
                bench.iter(|| runtime.block_on(store.snapshot()).unwrap());
            });
            loaded = count;
        }
    }
    group.finish();
}

criterion_group!(benches, perf_02);
criterion_main!(benches);

/// Preferences, conversations and attempt metadata, measured per port call.
fn ports<S>(criterion: &mut Criterion, runtime: &Runtime, backend: &str, store: &S)
where
    S: TaskStore + PreferencesRepository + ConversationRepository,
{
    let mut group = criterion.benchmark_group("preferences");
    group.bench_function(BenchmarkId::new(backend, "load"), |bench| {
        bench.iter(|| runtime.block_on(store.load()).unwrap());
    });
    let patch = PreferencesPatch {
        language: Some("en".into()),
        provider: Some(serde_json::json!({ "id": "provider-a", "model": "model-1" })),
        shell: Some(serde_json::json!({ "avatar": { "monitor": 1 } })),
    };
    group.bench_function(BenchmarkId::new(backend, "update"), |bench| {
        bench.iter(|| runtime.block_on(store.update(&patch)).unwrap());
    });
    group.finish();

    let mut group = criterion.benchmark_group("conversations");
    runtime.block_on(async {
        for index in 0..100 {
            store
                .create_conversation(&format!("Conversation {index}"))
                .await
                .unwrap();
        }
    });
    group.bench_function(BenchmarkId::new(backend, "list_100"), |bench| {
        bench.iter(|| runtime.block_on(store.list_conversations()).unwrap());
    });
    group.bench_function(BenchmarkId::new(backend, "append_message"), |bench| {
        bench.iter_custom(|iterations| {
            let conversation = runtime
                .block_on(store.create_conversation("Appends"))
                .unwrap();
            let started = Instant::now();
            for _ in 0..iterations {
                black_box(
                    runtime
                        .block_on(store.append_message(
                            &conversation.id,
                            MessageRole::User,
                            "Hello",
                        ))
                        .unwrap(),
                );
            }
            started.elapsed()
        });
    });
    group.finish();

    let mut group = criterion.benchmark_group("metadata");
    let ids = runtime.block_on(async {
        let ids = store
            .register("metadata", &StartTaskInput::new("Summarize a change"))
            .await
            .unwrap()
            .ids;
        store
            .transition(&ids.attempt_id, Transition::Run)
            .await
            .unwrap()
            .unwrap();
        ids
    });
    let usage = AttemptMetadata {
        provider_id: Some("provider-a".into()),
        model: Some("model-1".into()),
        prompt_version: Some("review-v1".into()),
        params: Some(serde_json::json!({ "temperature": 0.2, "max_tokens": 800 })),
        input_tokens: Some(1200),
        output_tokens: Some(300),
        ..AttemptMetadata::default()
    };
    group.bench_function(BenchmarkId::new(backend, "record"), |bench| {
        bench.iter(|| {
            runtime
                .block_on(store.record_metadata(&ids.attempt_id, &usage))
                .unwrap()
        });
    });
    group.finish();
    runtime.block_on(async {
        store
            .transition(&ids.attempt_id, Transition::Interrupt)
            .await
            .unwrap()
            .unwrap();
        store.delete_task(&ids.task_id).await.unwrap();
    });
}
