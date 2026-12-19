//! Administración de agentes, disparadores y ejecuciones (solo panel).
//!
//! La persona puede todo lo que puede un agente y además aprobar lo que los
//! agentes proponen. Los identificadores los genera el host.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use boetos_tasks::{
    Agent, AgentDraft, Origin, RepositoryError, Run, RunSource, RunStep, SqliteRepository, Trigger,
    TriggerDraft, TriggerKind,
};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use crate::{
    contract::{
        AgentInput, AgentView, OrchestraAction, OrchestraView, PANEL_LABEL, RunStepView, RunView,
        TriggerInput, TriggerView,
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
        interval_secs: t.interval_secs,
        event: t.event,
        enabled: t.enabled,
        approved: t.approved,
        origin: t.origin.as_str().into(),
        next_run_at: t.next_run_at,
        last_run_at: t.last_run_at,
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
        interval_secs: input.interval_secs,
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
        }
        self.view().await
    }
}

/// Lista o modifica agentes, disparadores y ejecuciones y devuelve la foto vigente.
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
            interval_secs: Some(60),
            event: None,
        };
        assert!(trigger_draft(input("schedule")).is_ok());
        assert_eq!(trigger_draft(input("cron")).unwrap_err(), "invalid");
    }
}
