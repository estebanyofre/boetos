//! Evaluates the review pipeline against the `boetos-review` golden set.
//!
//! Live mode sends diffs to a real provider and is billable: it needs
//! `--i-accept-billing` and a key in an environment variable. `--replay` runs
//! the hand-written recordings offline (no network, no key) to check the runner.

use std::{env, fs, path::PathBuf, process::ExitCode, sync::Arc};

use boetos_provider::{
    Destination, JudgeProvider, ModelProvider, OpenAiCompatible, OpenAiConfig, OutputMode,
    catalog::{catalog_entry, upsert_entry},
    eval::{
        CaseSession, JudgeOrigin, JudgeSetup, Origin, Report, SuiteOptions, detect_recording_set,
        replay_case_session, replay_judge_setup, run_suite_with, sample_for_human_review,
    },
};

const USAGE: &str = "\
usage:
  real-evals --replay [--evals-dir DIR] [--case ID]... [--baseline REPORT]
  real-evals --i-accept-billing --model ID --context-window TOKENS [options]

live options:
  --i-accept-billing        consent to billable calls to the endpoint (required)
  --model ID                model identifier (required)
  --context-window TOKENS   context window of that model (required)
  --key-env NAME            environment variable with the API key (default BOETOS_EVAL_API_KEY)
  --endpoint URL            full Chat Completions URL (default https://api.openai.com/v1/chat/completions)
  --provider-id ID          provider label recorded in the report (default openai)
  --max-completion-tokens N (default 4096)
  --json-text               ask for JSON in the prompt instead of a JSON Schema
  --no-usage                do not request token usage events
rubric judge (live; a second billable call per confirmed case):
  --judge-model ID          model that scores each confirmed case (judge@1.0.0); without it no judge runs
  --judge-context-window N  its context window (default: --context-window)
  --judge-key-env NAME      its API key variable (default: the one of --key-env)
  --judge-endpoint URL      its Chat Completions URL (default: --endpoint)
  --judge-provider-id ID    its provider label (default: --provider-id)
  --release                 every threshold of section 6 blocks (needs --judge-model; live only)
  --export-sample FILE      write a local file of judged cases (diff, response, scores) for human review
  --sample-size N           cases in that sample, plus any with a score under 3 (default 5)
  --emit-catalog FILE       live only: add the entry to that catalog when the run qualifies (QUAL-02)
common options:
  --evals-dir DIR           golden set (default: crates/boetos-review/evals)
  --case ID                 run only this case (repeatable)
  --recording-set PATH      replay only: set under EVALS/recordings (auto-detected when unique)
  --judge-recordings FILE   replay only: hand-written judge replies (default: evals/judge-replay/handwritten-v1.json)
  --baseline REPORT         compare with an earlier report of the same kind
";

#[derive(Default)]
struct Cli {
    replay: bool,
    accepted_billing: bool,
    model: Option<String>,
    context_window: Option<u32>,
    key_env: Option<String>,
    endpoint: Option<String>,
    provider_id: Option<String>,
    max_completion_tokens: Option<u32>,
    json_text: bool,
    no_usage: bool,
    evals_dir: Option<PathBuf>,
    cases: Vec<String>,
    recording_set: Option<String>,
    baseline: Option<PathBuf>,
    judge_model: Option<String>,
    judge_context_window: Option<u32>,
    judge_key_env: Option<String>,
    judge_endpoint: Option<String>,
    judge_provider_id: Option<String>,
    judge_recordings: Option<PathBuf>,
    release: bool,
    export_sample: Option<PathBuf>,
    sample_size: Option<usize>,
    emit_catalog: Option<PathBuf>,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--replay" => cli.replay = true,
            "--i-accept-billing" => cli.accepted_billing = true,
            "--json-text" => cli.json_text = true,
            "--no-usage" => cli.no_usage = true,
            "--release" => cli.release = true,
            "--model" => cli.model = Some(value()?),
            "--judge-model" => cli.judge_model = Some(value()?),
            "--judge-key-env" => cli.judge_key_env = Some(value()?),
            "--judge-endpoint" => cli.judge_endpoint = Some(value()?),
            "--judge-provider-id" => cli.judge_provider_id = Some(value()?),
            "--judge-recordings" => cli.judge_recordings = Some(value()?.into()),
            "--export-sample" => cli.export_sample = Some(value()?.into()),
            "--emit-catalog" => cli.emit_catalog = Some(value()?.into()),
            "--sample-size" => {
                cli.sample_size = Some(value()?.parse().map_err(|_| "invalid --sample-size")?);
            }
            "--judge-context-window" => {
                cli.judge_context_window = Some(
                    value()?
                        .parse()
                        .map_err(|_| "invalid --judge-context-window")?,
                );
            }
            "--key-env" => cli.key_env = Some(value()?),
            "--endpoint" => cli.endpoint = Some(value()?),
            "--provider-id" => cli.provider_id = Some(value()?),
            "--recording-set" => cli.recording_set = Some(value()?),
            "--case" => cli.cases.push(value()?),
            "--evals-dir" => cli.evals_dir = Some(value()?.into()),
            "--baseline" => cli.baseline = Some(value()?.into()),
            "--context-window" => {
                cli.context_window =
                    Some(value()?.parse().map_err(|_| "invalid --context-window")?);
            }
            "--max-completion-tokens" => {
                cli.max_completion_tokens = Some(
                    value()?
                        .parse()
                        .map_err(|_| "invalid --max-completion-tokens")?,
                );
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(cli)
}

fn main() -> ExitCode {
    let cli = match parse(env::args().skip(1)) {
        Ok(cli) => cli,
        Err(error) => return usage(&error),
    };
    // Consent is checked before reading any key or touching the network.
    if cli.replay == cli.accepted_billing {
        return usage(if cli.replay {
            "--replay and --i-accept-billing are mutually exclusive"
        } else {
            "choose --replay (offline) or --i-accept-billing (billable real calls); nothing runs without one"
        });
    }
    if let Err(error) = check_judge_flags(&cli) {
        return usage(&error);
    }
    let evals = cli.evals_dir.clone().unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../boetos-review/evals")
    });
    let baseline: Option<Report> = match &cli.baseline {
        None => None,
        Some(path) => match fs::read(path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
        {
            Ok(report) => Some(report),
            Err(error) => return usage(&format!("baseline {}: {error}", path.display())),
        },
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return usage(&format!("runtime: {error}")),
    };
    let result = if cli.replay {
        let set = match cli
            .recording_set
            .clone()
            .map_or_else(|| detect_recording_set(&evals), Ok)
        {
            Ok(set) => set,
            Err(error) => return usage(&error.to_string()),
        };
        let origin = Origin::Replay {
            recording_set: set.clone(),
        };
        let fixture = cli.judge_recordings.clone().unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("evals/judge-replay/handwritten-v1.json")
        });
        let judge = match replay_judge_setup(&fixture) {
            Ok(judge) => judge,
            Err(error) => return usage(&error.to_string()),
        };
        let options = SuiteOptions {
            release: false,
            judge: Some(judge),
        };
        runtime.block_on(run_suite_with(
            &evals,
            &cli.cases,
            origin,
            baseline.as_ref(),
            options,
            |id, expected| replay_case_session(&evals, &set, id, expected),
        ))
    } else {
        let provider = match live_provider(&cli) {
            Ok(provider) => provider,
            Err(error) => return usage(&error),
        };
        let judge = match live_judge(&cli) {
            Ok(judge) => judge,
            Err(error) => return usage(&error),
        };
        if let Some(judge) = &judge {
            let info = judge.info();
            let url = match &info.destination {
                Destination::Remote(url) | Destination::Loopback(url) => url.clone(),
                Destination::Offline => "offline".into(),
            };
            eprintln!(
                "real-evals: BILLABLE judge. Each confirmed case (diff and response) goes to {url} (model {}, prompt {}).",
                info.metadata.model, info.metadata.prompt_version,
            );
        }
        let destination = match &ModelProvider::info(&provider).destination {
            Destination::Remote(url) | Destination::Loopback(url) => url.clone(),
            Destination::Offline => "offline".into(),
        };
        eprintln!(
            "real-evals: BILLABLE run. Diffs of the golden set go to {destination} (model {}, prompt {}).",
            ModelProvider::info(&provider).metadata.model,
            ModelProvider::info(&provider).metadata.prompt_version,
        );
        let provider: Arc<dyn ModelProvider> = Arc::new(provider);
        let origin = Origin::Live { destination };
        let options = SuiteOptions {
            release: cli.release,
            judge: judge.map(|judge| JudgeSetup {
                origin: JudgeOrigin::RealModel,
                provider_for: Box::new(move |_| Ok(Arc::clone(&judge))),
            }),
        };
        runtime.block_on(run_suite_with(
            &evals,
            &cli.cases,
            origin,
            baseline.as_ref(),
            options,
            |_, _| Ok(CaseSession::live(Arc::clone(&provider))),
        ))
    };
    match result {
        Ok(suite) => {
            if let Some(path) = &cli.export_sample {
                let sample = sample_for_human_review(&suite, cli.sample_size.unwrap_or(5));
                if let Err(error) = write_new(path, &sample) {
                    eprintln!("real-evals: sample {}: {error}", path.display());
                    return ExitCode::FAILURE;
                }
                eprintln!("real-evals: sample written to {}", path.display());
            }
            let report = suite.report;
            match serde_json::to_string_pretty(&report) {
                Ok(json) => println!("{json}"),
                Err(error) => return usage(&format!("report: {error}")),
            }
            if let Some(path) = &cli.emit_catalog {
                match catalog_entry(&report) {
                    Ok(entry) => match upsert_entry(path, entry) {
                        Ok(catalog) => eprintln!(
                            "real-evals: catalog entry written to {} ({} entries)",
                            path.display(),
                            catalog.entries.len()
                        ),
                        Err(error) => {
                            eprintln!("real-evals: catalog {}: {error}", path.display());
                            return ExitCode::FAILURE;
                        }
                    },
                    Err(reasons) => {
                        eprintln!(
                            "real-evals: catalog entry NOT written to {} (the run does not qualify):",
                            path.display()
                        );
                        for reason in reasons {
                            eprintln!("  - {reason}");
                        }
                        return ExitCode::FAILURE;
                    }
                }
            }
            if report.verdict.run_passes {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("real-evals: {error}");
            ExitCode::FAILURE
        }
    }
}

fn live_provider(cli: &Cli) -> Result<OpenAiCompatible, String> {
    let model = cli.model.clone().ok_or("--model is required")?;
    let window = cli.context_window.ok_or("--context-window is required")?;
    let key_env = cli.key_env.as_deref().unwrap_or("BOETOS_EVAL_API_KEY");
    let mut config = OpenAiConfig::openai(model, window);
    if let Some(endpoint) = &cli.endpoint {
        config.endpoint = endpoint.clone();
    }
    if let Some(id) = &cli.provider_id {
        config.provider_id = id.clone();
    }
    if let Some(tokens) = cli.max_completion_tokens {
        config.max_completion_tokens = tokens;
    }
    if cli.json_text {
        config.output_mode = OutputMode::JsonText;
    }
    config.include_usage = !cli.no_usage;
    build(config, key_env)
}

/// The judge uses the same adapter with its own model, window and, if given, endpoint and key.
fn live_judge(cli: &Cli) -> Result<Option<Arc<dyn JudgeProvider>>, String> {
    let Some(model) = cli.judge_model.clone() else {
        return Ok(None);
    };
    let window = cli
        .judge_context_window
        .or(cli.context_window)
        .ok_or("--context-window is required")?;
    let key_env = cli
        .judge_key_env
        .as_deref()
        .or(cli.key_env.as_deref())
        .unwrap_or("BOETOS_EVAL_API_KEY");
    let mut config = OpenAiConfig::openai(model, window);
    if let Some(endpoint) = cli.judge_endpoint.as_ref().or(cli.endpoint.as_ref()) {
        config.endpoint = endpoint.clone();
    }
    if let Some(id) = cli.judge_provider_id.as_ref().or(cli.provider_id.as_ref()) {
        config.provider_id = id.clone();
    }
    // A judgement is a few dozen tokens.
    config.max_completion_tokens = 1024.min(window.saturating_sub(1)).max(1);
    if cli.json_text {
        config.output_mode = OutputMode::JsonText;
    }
    config.include_usage = !cli.no_usage;
    let judge: Arc<dyn JudgeProvider> = Arc::new(build(config, key_env)?);
    Ok(Some(judge))
}

fn build(config: OpenAiConfig, key_env: &str) -> Result<OpenAiCompatible, String> {
    // The key value is never printed or stored; only the variable name appears in errors.
    let key = env::var(key_env)
        .ok()
        .filter(|key| !key.trim().is_empty())
        .ok_or_else(|| format!("environment variable {key_env} is empty or unset"))?;
    OpenAiCompatible::new(config, Some(key.trim()))
        .map_err(|error| format!("{error} ({})", error.code()))
}

/// Flag combinations checked before any key is read or any call is made.
fn check_judge_flags(cli: &Cli) -> Result<(), String> {
    if cli.replay {
        if cli.release {
            return Err("--release needs a real run: a replay of hand-written recordings can never authorize a release".into());
        }
        if cli.judge_model.is_some() {
            return Err(
                "--judge-model is for live runs; --replay uses hand-written judge replies (--judge-recordings)"
                    .into(),
            );
        }
        if cli.emit_catalog.is_some() {
            return Err(
                "--emit-catalog needs a real qualifying run; --replay answers are hand-written"
                    .into(),
            );
        }
        return check_sample_target(cli);
    }
    if cli.judge_model.is_none() {
        if cli.release {
            return Err(
                "--release needs --judge-model: the rubric judge is part of section 6".into(),
            );
        }
        let stray = cli.judge_context_window.is_some()
            || cli.judge_key_env.is_some()
            || cli.judge_endpoint.is_some()
            || cli.judge_provider_id.is_some()
            || cli.export_sample.is_some()
            || cli.sample_size.is_some();
        if stray {
            return Err("judge options and --export-sample need --judge-model".into());
        }
    }
    if cli.judge_recordings.is_some() {
        return Err("--judge-recordings is for --replay".into());
    }
    check_sample_target(cli)
}

/// Refuse to overwrite an existing file before spending anything.
fn check_sample_target(cli: &Cli) -> Result<(), String> {
    match &cli.export_sample {
        Some(path) if path.exists() => Err(format!(
            "{} already exists; choose a new file for --export-sample",
            path.display()
        )),
        _ => Ok(()),
    }
}

fn write_new(path: &std::path::Path, value: &serde_json::Value) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(serde_json::to_string_pretty(value)?.as_bytes())?;
    file.write_all(b"\n")
}

fn usage(message: &str) -> ExitCode {
    eprintln!("real-evals: {message}\n\n{USAGE}");
    ExitCode::from(2)
}
