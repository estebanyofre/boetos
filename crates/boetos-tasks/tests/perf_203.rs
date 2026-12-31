use std::{hint::black_box, time::Instant};

use boetos_tasks::{
    ActivityReader, ConversationRepository, MessageRole, SqliteRepository, StartTaskInput,
    TaskRepository, TaskResult, Transition,
};

/// Measures repository reads with generated data in a temporary on-disk database.
#[tokio::test]
#[ignore = "local performance measurement"]
async fn activity_and_chat() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteRepository::open(dir.path().join("perf.sqlite"))
        .await
        .unwrap();
    let chat = db.create_conversation("TK 203").await.unwrap();
    let input = StartTaskInput::new("Measure the task history");
    let result = TaskResult::summary("Synthetic result");
    let message = "A synthetic conversation message. ".repeat(8);
    for count in [100, 5000] {
        for n in (if count == 100 { 0 } else { 100 })..count {
            let ids = db.register(&format!("task-{n}"), &input).await.unwrap().ids;
            db.transition(&ids.attempt_id, Transition::Run)
                .await
                .unwrap();
            db.transition(&ids.attempt_id, Transition::Complete(result.clone()))
                .await
                .unwrap();
            db.append_message(&chat.id, MessageRole::User, &message)
                .await
                .unwrap();
        }
        let mut snapshot = Vec::new();
        let mut history = Vec::new();
        for sample in 0..35 {
            let start = Instant::now();
            let tasks = black_box(db.snapshot().await.unwrap()).tasks.len();
            let elapsed = start.elapsed();
            let start = Instant::now();
            let messages = black_box(db.recent_messages(&chat.id, 40).await.unwrap());
            let chat_elapsed = start.elapsed();
            if sample == 0 {
                println!(
                    "{count}: {tasks} tasks and {} messages read",
                    messages.len()
                );
            }
            if sample >= 5 {
                snapshot.push(elapsed.as_secs_f64() * 1000.0);
                history.push(chat_elapsed.as_secs_f64() * 1000.0);
            }
        }
        for (name, mut samples) in [("snapshot", snapshot), ("chat", history)] {
            samples.sort_by(f64::total_cmp);
            println!(
                "{count} {name}: median {:.3} ms, p95 {:.3} ms",
                (samples[14] + samples[15]) / 2.0,
                samples[28]
            );
        }
    }
}
