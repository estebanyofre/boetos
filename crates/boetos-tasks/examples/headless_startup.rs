//! Run with `cargo run --release -p boetos-tasks --example headless_startup -- 20`.
//! Emits the `scenario,milliseconds` CSV accepted by `scripts/summarize-latency.ps1`.
//! Measures from creating a fresh Tokio runtime through SQLite open/migration,
//! recovery and the first snapshot. Each sample runs in the same process with no
//! OS cache flush. The reopen scenario uses the empty profile from the first run.

use std::{
    env, io,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use boetos_tasks::{SimulatedExecutor, SqliteRepository, TaskService, TimeLimits};
use tokio::runtime::Builder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let samples = args.next().map_or(Ok(20), |value| value.parse::<usize>())?;
    if samples < 5 || args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: headless_startup [samples >= 5]",
        )
        .into());
    }

    let directory = tempfile::tempdir()?;
    println!("scenario,milliseconds");
    for index in 0..samples {
        let path = directory.path().join(format!("startup-{index}.sqlite"));
        for scenario in ["headless_first_run", "headless_reopen_empty"] {
            let elapsed = measure_startup(&path)?;
            println!("{scenario},{:.6}", elapsed.as_secs_f64() * 1_000.0);
        }
    }
    Ok(())
}

fn measure_startup(path: &Path) -> Result<Duration, Box<dyn std::error::Error>> {
    let started = Instant::now();
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let ready = runtime.block_on(async {
        let store = Arc::new(SqliteRepository::open(path).await?);
        let service = TaskService::new(store, Arc::new(SimulatedExecutor), TimeLimits::default());
        service.recover().await?;
        let snapshot = service.get_activity().await?;
        Ok::<_, boetos_tasks::RepositoryError>((service, snapshot))
    })?;
    let elapsed = started.elapsed();
    drop(ready);
    Ok(elapsed)
}
