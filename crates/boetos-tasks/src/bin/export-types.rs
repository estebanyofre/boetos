//! Generates the TypeScript DTOs: `export-types <dir>` writes them and
//! `export-types --check <dir>` fails if `<dir>` differs (line endings ignored).

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    process,
};

use boetos_tasks::{
    ActivityEvent, ActivitySnapshot, Conversation, Feedback, FeedbackRating, Message, NewFeedback,
    Preferences, StartTaskInput, StartedTask, StreamChunk,
};
use ts_rs::{Config, TS};

const USAGE: &str = "usage: export-types <output-directory> | export-types --check <directory>";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [directory] if directory != "--check" => export(Path::new(directory)),
        [flag, directory] if flag == "--check" => check(Path::new(directory)),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, USAGE).into()),
    }
}

fn export(directory: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::default().with_out_dir(PathBuf::from(directory));
    StartTaskInput::export_all(&config)?;
    // Attempt (inside the snapshot) includes AttemptMetadata.
    Conversation::export_all(&config)?;
    Message::export_all(&config)?;
    Preferences::export_all(&config)?;
    Feedback::export_all(&config)?;
    FeedbackRating::export_all(&config)?;
    NewFeedback::export_all(&config)?;
    StartedTask::export_all(&config)?;
    ActivitySnapshot::export_all(&config)?;
    ActivityEvent::export_all(&config)?;
    StreamChunk::export_all(&config)?;
    Ok(())
}

fn check(directory: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let scratch = env::temp_dir().join(format!("boetos-export-types-{}", process::id()));
    let _ = fs::remove_dir_all(&scratch);
    let outcome = export(&scratch).and_then(|()| {
        let expected = read_ts(&scratch)?;
        let actual = read_ts(directory)?;
        let mut problems = Vec::new();
        for (name, content) in &expected {
            match actual.get(name) {
                None => problems.push(format!("missing: {name}")),
                Some(found) if found != content => problems.push(format!("outdated: {name}")),
                Some(_) => (),
            }
        }
        problems.extend(
            actual
                .keys()
                .filter(|name| !expected.contains_key(*name))
                .map(|name| format!("unexpected: {name}")),
        );
        if problems.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "{} is out of date ({}). Regenerate with `cargo run -p boetos-tasks --bin export-types -- {}`",
                directory.display(),
                problems.join(", "),
                directory.display()
            )
            .into())
        }
    });
    let _ = fs::remove_dir_all(&scratch);
    outcome
}

/// Reads `*.ts` files by name with line endings normalized to `\n`.
fn read_ts(directory: &Path) -> Result<BTreeMap<String, String>, Box<dyn std::error::Error>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "ts") {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            files.insert(name, fs::read_to_string(&path)?.replace("\r\n", "\n"));
        }
    }
    Ok(files)
}
