//! Administración de agentes, disparadores y ejecuciones (solo panel).
//!
//! La persona puede todo lo que puede un agente y además aprobar lo que los
//! agentes proponen. Los identificadores los genera el host.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use boetos_tasks::{
    Agent, AgentDraft, CliJob, CliTool, Origin, Project, RepositoryError, Run, RunSource, RunStep,
    SqliteRepository, Trigger, TriggerDraft, TriggerKind, display_path, project_path,
};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::{
    contract::{
        AgentInput, AgentView, CliJobView, OrchestraAction, OrchestraView, PANEL_LABEL,
        ProjectView, RunStepView, RunView, TriggerInput, TriggerView,
    },
    orchestrator::Orchestrator,
};

type Reply<T> = Result<T, &'static str>;

/// Ejecuciones que se envían al panel.
const RUN_LIMIT: u32 = 60;
/// Trabajos de terminal que se envían al panel.
const CLI_LIMIT: u32 = 30;

/// Estado del módulo: el repositorio compartido.
pub struct OrchestraService {
    db: Arc<SqliteRepository>,
}

/// Registra el servicio.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(OrchestraService { db });
    Ok(())
}

/// Segunda barrera además de la capability: la etiqueta proviene de Tauri.
fn panel(label: &str) -> Reply<()> {
    if label == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

fn storage(error: RepositoryError) -> &'static str {
    match error {
        RepositoryError::InvalidInput => "invalid",
        RepositoryError::NotFound => "not_found",
        RepositoryError::RequestConflict => "conflict",
        _ => "storage",
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn agent_view(a: Agent) -> AgentView {
    AgentView {
        id: a.id,
        name: a.name,
        role: a.role.as_str().into(),
        system_prompt: a.system_prompt,
        model: a.model,
        max_steps: a.max_steps,
        can_delegate: a.can_delegate,
    }
}

fn run_view(r: Run) -> RunView {
    RunView {
        id: r.id,
        agent_id: r.agent_id,
        agent_name: r.agent_name,
        parent_run_id: r.parent_run_id,
        source: r.source.as_str().into(),
        goal: r.goal,
        state: r.state.as_str().into(),
        result: r.result,
        error: r.error,
        steps: r.steps,
        created_at: r.created_at,
        started_at: r.started_at,
        finished_at: r.finished_at,
    }
}

fn trigger_view(t: Trigger) -> TriggerView {
    TriggerView {
        id: t.id,
        kind: if t.kind == TriggerKind::Hook {
            "hook"
        } else {
            "schedule"
        }
        .into(),
        name: t.name,
        agent_id: t.agent_id,
        agent_name: t.agent_name,
        prompt: t.prompt,
        cron: t.cron,
        event: t.event,
        enabled: t.enabled,
        approved: t.approved,
        origin: t.origin.as_str().into(),
        next_run_at: t.next_run_at,
        last_run_at: t.last_run_at,
    }
}

fn project_view(p: Project) -> ProjectView {
    ProjectView {
        id: p.id,
        name: p.name,
        path: p.path,
    }
}

fn job_view(j: CliJob) -> CliJobView {
    CliJobView {
        id: j.id,
        project_id: j.project_id,
        project_name: j.project_name,
        tool: j.tool.as_str().into(),
        prompt: j.prompt,
        state: j.state.as_str().into(),
        origin: j.origin.as_str().into(),
        exit_code: j.exit_code,
        output: j.output,
        stalled: j.stalled,
        created_at: j.created_at,
        started_at: j.started_at,
        last_output_at: j.last_output_at,
        finished_at: j.finished_at,
    }
}

fn draft(input: &AgentInput) -> AgentDraft {
    AgentDraft {
        name: input.name.clone(),
        system_prompt: input.system_prompt.clone(),
        model: input.model.clone(),
        max_steps: input.max_steps,
        can_delegate: input.can_delegate,
    }
}

fn trigger_draft(input: TriggerInput) -> Reply<TriggerDraft> {
    let kind = match input.kind.as_str() {
        "schedule" => TriggerKind::Schedule,
        "hook" => TriggerKind::Hook,
        _ => return Err("invalid"),
    };
    Ok(TriggerDraft {
        kind,
        name: input.name,
        agent_id: input.agent_id,
        prompt: input.prompt,
        cron: input.cron,
        event: input.event,
    })
}

impl OrchestraService {
    async fn view(&self) -> Reply<OrchestraView> {
        Ok(OrchestraView {
            agents: self
                .db
                .agents()
                .await
                .map_err(storage)?
                .into_iter()
                .map(agent_view)
                .collect(),
            triggers: self
                .db
                .triggers()
                .await
                .map_err(storage)?
                .into_iter()
                .map(trigger_view)
                .collect(),
            runs: self
                .db
                .runs(RUN_LIMIT)
                .await
                .map_err(storage)?
                .into_iter()
                .map(run_view)
                .collect(),
            projects: self
                .db
                .projects()
                .await
                .map_err(storage)?
                .into_iter()
                .map(project_view)
                .collect(),
            cli_jobs: self
                .db
                .cli_jobs(CLI_LIMIT)
                .await
                .map_err(storage)?
                .into_iter()
                .map(job_view)
                .collect(),
            autonomous: false,
        })
    }

    async fn manage(
        &self,
        engine: &Orchestrator,
        request: OrchestraAction,
    ) -> Reply<OrchestraView> {
        match request {
            OrchestraAction::List => {}
            OrchestraAction::SaveAgent { agent } => {
                let data = draft(&agent);
                match agent.id {
                    Some(id) => self.db.update_agent(id, data, now()).await.map(|_| ()),
                    None => self.db.create_agent(data, now()).await.map(|_| ()),
                }
                .map_err(storage)?;
            }
            OrchestraAction::DeleteAgent { id } => {
                self.db.delete_agent(id).await.map_err(storage)?
            }
            OrchestraAction::CreateTrigger { trigger } => {
                self.db
                    .create_trigger(trigger_draft(trigger)?, Origin::User, now())
                    .await
                    .map_err(storage)?;
            }
            OrchestraAction::SetTrigger {
                id,
                enabled,
                approve,
            } => {
                self.db
                    .set_trigger(id, enabled, approve, now())
                    .await
                    .map_err(storage)?;
            }
            OrchestraAction::DeleteTrigger { id } => {
                self.db.delete_trigger(id).await.map_err(storage)?
            }
            OrchestraAction::StartRun { agent_id, goal } => {
                engine
                    .start(agent_id, None, RunSource::Delegate, goal)
                    .await?;
            }
            OrchestraAction::CancelRun { id } => engine.cancel_run(&id).await?,
            OrchestraAction::AddProject { name, path } => {
                let canonical = project_path(&path).ok_or("invalid_path")?;
                self.db
                    .create_project(name, display_path(&canonical), now())
                    .await
                    .map_err(storage)?;
            }
            OrchestraAction::RemoveProject { id } => {
                self.db.delete_project(id).await.map_err(storage)?
            }
            OrchestraAction::StartCli {
                project_id,
                tool,
                prompt,
            } => {
                let tool = CliTool::parse(&tool).ok_or("invalid")?;
                engine
                    .start_cli(project_id, tool, prompt, Origin::User)
                    .await?;
            }
            OrchestraAction::ApproveCli { id } => engine.approve_cli(&id).await?,
            OrchestraAction::CancelCli { id } => engine.cancel_cli(&id).await?,
            OrchestraAction::SetAutonomy { enabled } => engine.set_autonomous(enabled),
        }
        let mut view = self.view().await?;
        view.autonomous = engine.autonomous();
        Ok(view)
    }
}

/// Lista o modifica agentes, disparadores y ejecuciones y devuelve la foto vigente.
/// Revisa una expresión cron sin guardar nada: dice si es válida, si dispara demasiado seguido
/// y cuáles serían los próximos tres disparos. Solo el panel puede pedirlo.
#[tauri::command]
pub fn cron_preview(
    window: WebviewWindow,
    expression: String,
) -> Reply<crate::contract::CronPreview> {
    // Solo lectura de fechas: también la usa el editor de la ventana de workflows.
    if window.label() != crate::contract::WORKFLOWS_LABEL {
        panel(window.label())?;
    }
    let Ok(schedule) = expression.parse::<boetos_tasks::CronSchedule>() else {
        return Ok(crate::contract::CronPreview {
            valid: false,
            too_frequent: false,
            next: Vec::new(),
        });
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let too_frequent = schedule
        .min_gap_secs(now, 64)
        .is_some_and(|gap| gap < boetos_tasks::MIN_INTERVAL_SECS);
    let mut next = Vec::new();
    let mut from = now;
    while next.len() < 3 {
        let Some(at) = schedule.next_after(from) else {
            break;
        };
        next.push(at);
        from = at;
    }
    Ok(crate::contract::CronPreview {
        valid: true,
        too_frequent,
        next,
    })
}

#[tauri::command]
pub async fn orchestra_manage(
    window: WebviewWindow,
    service: State<'_, OrchestraService>,
    engine: State<'_, Orchestrator>,
    request: OrchestraAction,
) -> Reply<OrchestraView> {
    panel(window.label())?;
    service.manage(&engine, request).await
}

/// Registro paso a paso de una ejecución.
#[tauri::command]
pub async fn orchestra_run_steps(
    window: WebviewWindow,
    service: State<'_, OrchestraService>,
    id: String,
) -> Reply<Vec<RunStepView>> {
    panel(window.label())?;
    let steps: Vec<RunStep> = service.db.run_steps(id).await.map_err(storage)?;
    Ok(steps
        .into_iter()
        .map(|s| RunStepView {
            ordinal: s.ordinal,
            kind: s.kind.as_str().into(),
            text: s.text,
            created_at: s.created_at,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_panel_may_manage() {
        assert!(panel("avatar").is_err());
        assert!(panel("panel").is_ok());
    }

    #[test]
    fn trigger_kinds_are_checked() {
        let input = |kind: &str| TriggerInput {
            kind: kind.into(),
            name: "n".into(),
            agent_id: None,
            prompt: "p".into(),
            cron: Some("0 9 * * mon-fri".into()),
            event: None,
        };
        assert!(trigger_draft(input("schedule")).is_ok());
        assert_eq!(trigger_draft(input("cron")).unwrap_err(), "invalid");
    }
}
