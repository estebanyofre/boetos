//! Genera los DTO TypeScript de workflows: `export-types <dir>` los escribe y
//! `export-types --check <dir>` falla si `<dir>` difiere (ignora fines de línea).

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    process,
};

use boetos_workflows::engine::scheduler::{SchedulerConfig, WorkflowTriggerView};
use boetos_workflows::engine::{RunRecord, StepRecord};
use boetos_workflows::{
    ComponentSpec, ComponentSummary, Issue, Workflow, WorkflowRecord, WorkflowSummary,
    WorkflowVersionInfo,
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
    // Cada raíz arrastra sus dependencias (nodos, aristas, permisos, estados…).
    Workflow::export_all(&config)?;
    WorkflowRecord::export_all(&config)?;
    WorkflowSummary::export_all(&config)?;
    WorkflowVersionInfo::export_all(&config)?;
    ComponentSpec::export_all(&config)?;
    ComponentSummary::export_all(&config)?;
    Issue::export_all(&config)?;
    RunRecord::export_all(&config)?;
    StepRecord::export_all(&config)?;
    SchedulerConfig::export_all(&config)?;
    WorkflowTriggerView::export_all(&config)?;
    Ok(())
}

fn check(directory: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let scratch = env::temp_dir().join(format!("boetos-workflows-export-types-{}", process::id()));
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
                "{} is out of date ({}). Regenerate with `cargo run -p boetos-workflows --bin export-types -- {}`",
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
