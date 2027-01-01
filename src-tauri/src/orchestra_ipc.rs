//! Administración de agentes, disparadores y ejecuciones (solo panel).
//!
//! La persona puede todo lo que puede un agente y además aprobar lo que los
//! agentes proponen. Los identificadores los genera el host.

use crate::clock::unix_now;
use crate::contract::{ComputerLogView, ComputerView, ComputerWindowView};
use crate::contract::{ObserveProposalView, ObserveView, ObservedView};
use crate::observe::Observer;

use std::sync::Arc;

use boetos_tasks::{
    Agent, AgentDraft, Origin, Project, RepositoryError, Run, RunAuthority, RunSource, RunStep,
    SqliteRepository, Trigger, TriggerDraft, TriggerKind, display_path, project_path,
};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::{
    contract::{
        ActionGrantView, AgentInput, AgentView, OrchestraAction, OrchestraView, PANEL_LABEL,
        ProjectView, ReminderView, RunStepView, RunView, TriggerInput, TriggerView,
    },
    orchestrator::Orchestrator,
};

type Reply<T> = Result<T, &'static str>;

/// Ejecuciones que se envían al panel.
const RUN_LIMIT: u32 = 60;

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

fn agent_view(a: Agent) -> AgentView {
    AgentView {
        id: a.id,
        name: a.name,
        role: a.role.as_str().into(),
        system_prompt: a.system_prompt,
        model: a.model,
        max_steps: a.max_steps,
        can_delegate: a.can_delegate,
        profile_id: a.profile_id,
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
        provider: r.provider,
        model: r.model,
        input_tokens: r.input_tokens,
        output_tokens: r.output_tokens,
        tokens_estimated: r.tokens_estimated,
        profile_id: r.profile_id,
        reasoning: r.reasoning,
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
        approval: t.approval,
        enabled: t.enabled,
        approved: t.approved,
        origin: t.origin.as_str().into(),
        next_run_at: t.next_run_at,
        last_run_at: t.last_run_at,
        last_skip_at: t.last_skip_at,
        last_skip_reason: t.last_skip_reason,
    }
}

fn project_view(p: Project) -> ProjectView {
    ProjectView {
        id: p.id,
        name: p.name,
        path: p.path,
    }
}

fn draft(input: &AgentInput) -> AgentDraft {
    AgentDraft {
        name: input.name.clone(),
        system_prompt: input.system_prompt.clone(),
        model: input.model.clone(),
        max_steps: input.max_steps,
        can_delegate: input.can_delegate,
        profile_id: input.profile_id.clone(),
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
        approval: input.approval,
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
            default_approval: self.db.default_approval().await.map_err(storage)?,
            grants: self
                .db
                .action_grants()
                .await
                .map_err(storage)?
                .into_iter()
                .map(|g| ActionGrantView {
                    key: g.key,
                    label: g.label,
                })
                .collect(),
            commands: Vec::new(),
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
                    Some(id) => self.db.update_agent(id, data, unix_now()).await.map(|_| ()),
                    None => self.db.create_agent(data, unix_now()).await.map(|_| ()),
                }
                .map_err(storage)?;
            }
            OrchestraAction::DeleteAgent { id } => {
                self.db.delete_agent(id).await.map_err(storage)?
            }
            OrchestraAction::CreateTrigger { trigger } => {
                self.db
                    .create_trigger(trigger_draft(trigger)?, Origin::User, unix_now())
                    .await
                    .map_err(storage)?;
            }
            OrchestraAction::SetTrigger {
                id,
                enabled,
                approve,
            } => {
                self.db
                    .set_trigger(id, enabled, approve, unix_now())
                    .await
                    .map_err(storage)?;
            }
            OrchestraAction::DeleteTrigger { id } => {
                self.db.delete_trigger(id).await.map_err(storage)?
            }
            OrchestraAction::StartRun { agent_id, goal } => {
                let authority = RunAuthority {
                    conversation_id: None,
                    approval: self.db.default_approval().await.map_err(storage)?,
                };
                engine
                    .start(
                        agent_id,
                        None,
                        RunSource::Delegate,
                        goal,
                        authority,
                        &engine.token(),
                    )
                    .await?;
            }
            OrchestraAction::CancelRun { id } => engine.cancel_run(&id).await?,
            OrchestraAction::AddProject { name, path } => {
                let canonical = project_path(&path).ok_or("invalid_path")?;
                self.db
                    .create_project(name, display_path(&canonical), unix_now())
                    .await
                    .map_err(storage)?;
            }
            OrchestraAction::RemoveProject { id } => {
                self.db.delete_project(id).await.map_err(storage)?
            }
            OrchestraAction::SetDefaultApproval { level } => {
                self.db.set_default_approval(level).await.map_err(storage)?
            }
            OrchestraAction::SetTriggerApproval { id, level } => self
                .db
                .set_trigger_approval(id, level)
                .await
                .map_err(storage)?,
            OrchestraAction::RevokeActionGrant { key } => {
                self.db.revoke_action_grant(key).await.map_err(storage)?
            }
        }
        let mut view = self.view().await?;
        view.commands = engine.running_commands();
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
    let now = unix_now();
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

/// Recordatorios pendientes y perdidos.
///
/// # Errores
/// `denied` fuera del panel; `storage`.
#[tauri::command]
pub async fn reminder_list(
    window: WebviewWindow,
    engine: State<'_, Orchestrator>,
) -> Reply<Vec<ReminderView>> {
    panel(window.label())?;
    Ok(engine
        .reminders()
        .await?
        .into_iter()
        .map(|r| ReminderView {
            id: r.id,
            text: r.text,
            at: r.at,
            lost: r.lost,
        })
        .collect())
}

/// Cancela un recordatorio pendiente o descarta uno perdido.
///
/// # Errores
/// `denied` fuera del panel; `not_found` si ya no está; `storage`.
#[tauri::command]
pub async fn reminder_remove(
    window: WebviewWindow,
    engine: State<'_, Orchestrator>,
    id: u32,
) -> Reply<()> {
    panel(window.label())?;
    engine.remove_reminder(id).await
}

/// Usar la PC: ajustes, ventanas abiertas y registro.
async fn computer_view(engine: &Orchestrator) -> Reply<ComputerView> {
    let computer = engine.computer().ok_or("storage")?;
    tokio::task::spawn_blocking(move || {
        let settings = computer.settings();
        let mut open: Vec<ComputerWindowView> = Vec::new();
        for window in computer.candidates() {
            if !open.iter().any(|seen| seen.program == window.program) {
                open.push(ComputerWindowView {
                    program: window.program,
                    title: window.title,
                });
            }
        }
        ComputerView {
            supported: cfg!(target_os = "windows"),
            enabled: settings.enabled,
            programs: settings.programs,
            open,
            log: computer
                .log()
                .into_iter()
                .map(|entry| ComputerLogView {
                    at: entry.at,
                    program: entry.program,
                    what: entry.what,
                    result: entry.result,
                })
                .collect(),
        }
    })
    .await
    .map_err(|_| "storage")
}

/// # Errores
/// `denied` fuera del panel; `storage`.
#[tauri::command]
pub async fn computer_get(
    window: WebviewWindow,
    engine: State<'_, Orchestrator>,
) -> Reply<ComputerView> {
    panel(window.label())?;
    computer_view(&engine).await
}

/// Enciende o apaga «Usar la PC» y fija los programas autorizados. Solo la persona, desde el panel.
///
/// # Errores
/// `denied` fuera del panel; `storage`.
#[tauri::command]
pub async fn computer_set(
    window: WebviewWindow,
    engine: State<'_, Orchestrator>,
    enabled: bool,
    programs: Vec<String>,
) -> Reply<ComputerView> {
    panel(window.label())?;
    let computer = engine.computer().ok_or("storage")?;
    computer
        .save_settings(crate::computer::ComputerSettings { enabled, programs })
        .map_err(|_| "storage")?;
    computer_view(&engine).await
}

/// Los pedidos escritos por la persona en sus chats, sin los excluidos de la memoria.
async fn asked(engine: &Orchestrator) -> Vec<(u64, String)> {
    engine.person_requests().await
}

async fn observe_view(observer: &Arc<Observer>, engine: &Orchestrator) -> Reply<ObserveView> {
    let asked = asked(engine).await;
    let observer = Arc::clone(observer);
    tokio::task::spawn_blocking(move || {
        let now = crate::clock::unix_now();
        let settings = observer.settings();
        let entries = observer.entries(now);
        ObserveView {
            supported: cfg!(target_os = "windows"),
            enabled: settings.enabled,
            paused: settings.paused,
            screen_text: settings.screen_text,
            excluded: settings.excluded,
            total: u32::try_from(entries.len()).unwrap_or(u32::MAX),
            recorded: entries
                .into_iter()
                .rev()
                .take(100)
                .map(|e| ObservedView {
                    at: e.at,
                    program: e.program,
                    title: e.title,
                    text: e.text,
                })
                .collect(),
            proposals: observer
                .proposals(now, &asked)
                .into_iter()
                .map(|p| ObserveProposalView {
                    key: p.key,
                    kind: p.kind.into(),
                    steps: p.steps,
                    times: p.times,
                    when: p.when,
                })
                .collect(),
        }
    })
    .await
    .map_err(|_| "storage")
}

/// # Errores
/// `denied` fuera del panel; `storage`.
#[tauri::command]
pub async fn observe_get(
    window: WebviewWindow,
    observer: State<'_, Arc<Observer>>,
    engine: State<'_, Orchestrator>,
) -> Reply<ObserveView> {
    panel(window.label())?;
    observe_view(&observer, &engine).await
}

/// Lo elige solo la persona, desde el panel.
///
/// # Errores
/// `denied` fuera del panel; `storage`.
#[tauri::command]
pub async fn observe_set(
    window: WebviewWindow,
    observer: State<'_, Arc<Observer>>,
    engine: State<'_, Orchestrator>,
    enabled: bool,
    paused: bool,
    screen_text: bool,
    excluded: Vec<String>,
) -> Reply<ObserveView> {
    panel(window.label())?;
    let mut settings = observer.settings();
    settings.enabled = enabled;
    settings.paused = paused;
    settings.screen_text = screen_text;
    settings.excluded = excluded
        .iter()
        .map(|name| {
            let name = name.trim().to_lowercase();
            name.strip_suffix(".exe").unwrap_or(&name).to_owned()
        })
        .collect();
    observer.save_settings(&settings).map_err(|_| "storage")?;
    observe_view(&observer, &engine).await
}

/// # Errores
/// `denied` fuera del panel; `storage`.
#[tauri::command]
pub async fn observe_dismiss(
    window: WebviewWindow,
    observer: State<'_, Arc<Observer>>,
    engine: State<'_, Orchestrator>,
    key: String,
) -> Reply<ObserveView> {
    panel(window.label())?;
    observer.dismiss(&key).map_err(|_| "storage")?;
    observe_view(&observer, &engine).await
}

/// Borra lo anotado y apaga la función.
///
/// # Errores
/// `denied` fuera del panel; `storage`.
#[tauri::command]
pub async fn observe_clear(
    window: WebviewWindow,
    observer: State<'_, Arc<Observer>>,
    engine: State<'_, Orchestrator>,
) -> Reply<ObserveView> {
    panel(window.label())?;
    observer.clear().map_err(|_| "storage")?;
    observe_view(&observer, &engine).await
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
            approval: Default::default(),
        };
        assert!(trigger_draft(input("schedule")).is_ok());
        assert_eq!(trigger_draft(input("cron")).unwrap_err(), "invalid");
    }
}
