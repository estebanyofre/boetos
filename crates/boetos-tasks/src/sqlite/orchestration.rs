//! Persistencia de la orquestación: agentes, ejecuciones, disparadores y
//! skills propuestas por agentes.
use super::{approval::read_level, *};
use crate::CronSchedule;
use crate::{
    Agent, AgentDraft, AgentRole, ApprovalLevel, MAX_GOAL_CHARS, Origin, Run, RunAuthority,
    RunSource, RunState, RunStep, SkillContext, StepKind, Trigger, TriggerDraft, TriggerKind,
};
use boetos_workflows::engine::scheduler::schedule_deadline;

/// Próximo disparo de un cron después de `after`; `None` si no se puede leer o no hay ninguno.
fn next_run(cron: Option<&str>, after: u64) -> Option<u64> {
    cron?.parse::<CronSchedule>().ok()?.next_after(after)
}

/// Tope de caracteres de un paso del registro (el resto se corta).
const MAX_STEP_CHARS: usize = 6_000;

const AGENT_COLUMNS: &str = "id,name,role,system_prompt,model,max_steps,can_delegate,profile_id";
const RUN_SELECT: &str = "SELECT r.id,r.agent_id,a.name,r.parent_run_id,r.source,r.goal,r.state,r.result,\
    r.error,r.steps,r.created_at,r.started_at,r.finished_at,r.conversation_id,\
    r.provider,r.model,r.input_tokens,r.output_tokens,r.tokens_estimated,\
    r.profile_id,r.reasoning,r.root_source FROM agent_run r JOIN agent a ON a.id=r.agent_id";
const TRIGGER_SELECT: &str = "SELECT t.id,t.kind,t.name,t.agent_id,a.name,t.prompt,t.cron,t.event,\
    t.enabled,t.approved,t.origin,t.next_run_at,t.last_run_at,t.approval,\
    t.pending_at,t.pending_until,t.pending_reason,t.last_skip_at,t.last_skip_reason FROM agent_trigger t JOIN agent a ON a.id=t.agent_id";

fn agent_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Agent> {
    Ok(Agent {
        id: r.get(0)?,
        name: r.get(1)?,
        role: AgentRole::parse(&r.get::<_, String>(2)?).unwrap_or(AgentRole::Sub),
        system_prompt: r.get(3)?,
        model: r.get(4)?,
        max_steps: r.get(5)?,
        can_delegate: r.get::<_, i64>(6)? != 0,
        profile_id: r.get(7)?,
    })
}

fn run_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?,
        agent_id: r.get(1)?,
        agent_name: r.get(2)?,
        parent_run_id: r.get(3)?,
        source: RunSource::parse(&r.get::<_, String>(4)?).unwrap_or(RunSource::Chat),
        goal: r.get(5)?,
        state: RunState::parse(&r.get::<_, String>(6)?).unwrap_or(RunState::Failed),
        result: r.get(7)?,
        error: r.get(8)?,
        steps: r.get(9)?,
        created_at: r.get(10)?,
        started_at: r.get(11)?,
        finished_at: r.get(12)?,
        conversation_id: r.get(13)?,
        provider: r.get(14)?,
        model: r.get(15)?,
        input_tokens: r.get(16)?,
        output_tokens: r.get(17)?,
        tokens_estimated: r.get(18)?,
        profile_id: r.get(19)?,
        reasoning: r.get(20)?,
        root_source: RunSource::parse(&r.get::<_, String>(21)?).unwrap_or(RunSource::Chat),
    })
}

fn trigger_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Trigger> {
    Ok(Trigger {
        id: r.get(0)?,
        kind: if r.get::<_, String>(1)? == "hook" {
            TriggerKind::Hook
        } else {
            TriggerKind::Schedule
        },
        name: r.get(2)?,
        agent_id: r.get(3)?,
        agent_name: r.get(4)?,
        prompt: r.get(5)?,
        cron: r.get(6)?,
        event: r.get(7)?,
        enabled: r.get::<_, i64>(8)? != 0,
        approved: r.get::<_, i64>(9)? != 0,
        origin: Origin::parse(&r.get::<_, String>(10)?).unwrap_or(Origin::Agent),
        next_run_at: r.get(11)?,
        last_run_at: r.get(12)?,
        approval: read_level(r, 13)?,
        pending_at: r.get(14)?,
        pending_until: r.get(15)?,
        pending_reason: r.get(16)?,
        last_skip_at: r.get(17)?,
        last_skip_reason: r.get(18)?,
    })
}

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

impl SqliteRepository {
    /// Devuelve el agente principal; si no existe lo crea con `name` y `prompt`.
    /// Es idempotente y seguro ante llamadas concurrentes (índice único).
    pub async fn ensure_main_agent(
        &self,
        name: String,
        prompt: String,
        now: u64,
    ) -> Result<Agent, RepositoryError> {
        self.write(move |db| {
            db.execute(
                "INSERT OR IGNORE INTO agent(id,name,role,system_prompt,model,max_steps,can_delegate,created_at,updated_at)
                 VALUES(?,?,'main',?, '',8,1,?,?)",
                params![uuid::Uuid::new_v4().to_string(), name, prompt, now, now],
            )
            .map_err(storage)?;
            db.query_row(
                &format!("SELECT {AGENT_COLUMNS} FROM agent WHERE role='main'"),
                [],
                agent_row,
            )
            .map_err(storage)
        })
        .await
    }

    /// Los agentes que siguen disponibles: el principal primero, luego por nombre. Un temporal
    /// deja de estarlo cuando su ejecución termina; su fila queda por el historial.
    pub async fn agents(&self) -> Result<Vec<Agent>, RepositoryError> {
        self.read(|db| {
            db.prepare(&format!(
                "SELECT {AGENT_COLUMNS} FROM agent a
                 WHERE NOT a.temporary
                    OR NOT EXISTS(SELECT 1 FROM agent_run r WHERE r.agent_id=a.id)
                    OR EXISTS(SELECT 1 FROM agent_run r WHERE r.agent_id=a.id
                              AND r.state IN ('queued','running'))
                 ORDER BY role='sub', lower(name)"
            ))
            .map_err(storage)?
            .query_map([], agent_row)
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }

    /// Crea un subagente. `InvalidInput` si el borrador no es válido;
    /// `RequestConflict` si el nombre ya existe (sin distinguir mayúsculas).
    pub async fn create_agent(
        &self,
        draft: AgentDraft,
        now: u64,
    ) -> Result<Agent, RepositoryError> {
        self.insert_agent(draft, false, now).await
    }

    /// Crea un subagente para una sola tarea: admite una única ejecución, no admite
    /// disparadores y al terminar deja de figurar en [`agents`](Self::agents). Mismos errores
    /// que [`create_agent`](Self::create_agent); el nombre queda ocupado aunque ya no figure.
    pub async fn create_temporary_agent(
        &self,
        draft: AgentDraft,
        now: u64,
    ) -> Result<Agent, RepositoryError> {
        self.insert_agent(draft, true, now).await
    }

    async fn insert_agent(
        &self,
        draft: AgentDraft,
        temporary: bool,
        now: u64,
    ) -> Result<Agent, RepositoryError> {
        if !draft.is_valid() {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let id = uuid::Uuid::new_v4().to_string();
            let name = draft.name.trim().to_owned();
            let inserted = db
                .execute(
                    "INSERT INTO agent(id,name,role,system_prompt,model,max_steps,can_delegate,profile_id,temporary,created_at,updated_at)
                     VALUES(?,?,'sub',?,?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
                    params![id, name, draft.system_prompt, draft.model.trim(), draft.max_steps, draft.can_delegate, draft.profile_id, temporary, now, now],
                )
                .map_err(storage)?;
            if inserted == 0 {
                return Err(RepositoryError::RequestConflict);
            }
            db.query_row(&format!("SELECT {AGENT_COLUMNS} FROM agent WHERE id=?"), [&id], agent_row)
                .map_err(storage)
        })
        .await
    }

    /// Reemplaza los datos editables de un agente. El principal conserva su
    /// capacidad de delegar. `NotFound`, `InvalidInput` o `RequestConflict`.
    pub async fn update_agent(
        &self,
        id: String,
        draft: AgentDraft,
        now: u64,
    ) -> Result<Agent, RepositoryError> {
        if !draft.is_valid() {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let taken: i64 = db
                .query_row(
                    "SELECT count(*) FROM agent WHERE lower(name)=lower(?) AND id<>?",
                    params![draft.name.trim(), id],
                    |r| r.get(0),
                )
                .map_err(storage)?;
            if taken > 0 {
                return Err(RepositoryError::RequestConflict);
            }
            let changed = db
                .execute(
                    "UPDATE agent SET name=?,system_prompt=?,model=?,max_steps=?,profile_id=?,
                     can_delegate=CASE WHEN role='main' THEN 1 ELSE ? END,updated_at=? WHERE id=?",
                    params![
                        draft.name.trim(),
                        draft.system_prompt,
                        draft.model.trim(),
                        draft.max_steps,
                        draft.profile_id,
                        draft.can_delegate,
                        now,
                        id
                    ],
                )
                .map_err(storage)?;
            if changed == 0 {
                return Err(RepositoryError::NotFound);
            }
            db.query_row(
                &format!("SELECT {AGENT_COLUMNS} FROM agent WHERE id=?"),
                [&id],
                agent_row,
            )
            .map_err(storage)
        })
        .await
    }

    /// Elimina un subagente con sus ejecuciones y disparadores. El principal
    /// no se elimina (`InvalidInput`).
    pub async fn delete_agent(&self, id: String) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let role: Option<String> = db
                .query_row("SELECT role FROM agent WHERE id=?", [&id], |r| r.get(0))
                .optional()
                .map_err(storage)?;
            match role.as_deref() {
                None => Err(RepositoryError::NotFound),
                Some("main") => Err(RepositoryError::InvalidInput),
                Some(_) => {
                    db.execute("DELETE FROM agent WHERE id=?", [&id])
                        .map_err(storage)?;
                    Ok(())
                }
            }
        })
        .await
    }

    /// Crea y devuelve una ejecución en cola para `agent_id` con su `source`, `authority` y
    /// momento de creación `now` (segundos Unix). Si tiene `parent_run_id`, hereda su origen
    /// raíz en el mismo INSERT; una delegación sin padre nace del chat.
    /// `InvalidInput` si `goal` está vacío o supera [`MAX_GOAL_CHARS`]. `NotFound` si el
    /// agente o el padre no existen, o si el agente es temporal y ya tuvo su ejecución.
    pub async fn create_run(
        &self,
        agent_id: String,
        parent_run_id: Option<String>,
        source: RunSource,
        goal: String,
        authority: RunAuthority,
        now: u64,
    ) -> Result<Run, RepositoryError> {
        if goal.trim().is_empty() || goal.chars().count() > MAX_GOAL_CHARS {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let id = uuid::Uuid::new_v4().to_string();
            let inserted = db
                .execute(
                    "INSERT INTO agent_run(id,agent_id,parent_run_id,source,goal,state,created_at,conversation_id,approval,root_source)
                     SELECT ?1,?2,?3,?4,?5,'queued',?6,?7,?8,
                            CASE WHEN ?3 IS NOT NULL THEN (SELECT root_source FROM agent_run WHERE id=?3)
                                 WHEN ?4='delegate' THEN 'chat' ELSE ?4 END
                     WHERE NOT EXISTS(SELECT 1 FROM agent a JOIN agent_run r ON r.agent_id=a.id
                                      WHERE a.id=?2 AND a.temporary)",
                    params![id, agent_id, parent_run_id, source.as_str(), goal, now,
                        authority.conversation_id, authority.approval.as_str()],
                )
                .map_err(|_| RepositoryError::NotFound)?;
            if inserted == 0 {
                return Err(RepositoryError::NotFound);
            }
            db.query_row(&format!("{RUN_SELECT} WHERE r.id=?"), [&id], run_row)
                .map_err(storage)
        })
        .await
    }

    /// Anota con qué corre una ejecución antes de llamar al modelo, para que conste aunque la
    /// llamada falle. `profile_id` y `reasoning` van en `None` si el agente no tiene perfil.
    /// Un id que no existe no hace nada.
    pub async fn set_run_model(
        &self,
        run_id: String,
        provider: String,
        model: String,
        profile_id: Option<String>,
        reasoning: Option<String>,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE agent_run SET provider=?,model=?,profile_id=?,reasoning=? WHERE id=?",
                params![provider, model, profile_id, reasoning, run_id],
            )
            .map(|_| ())
            .map_err(storage)
        })
        .await
    }

    /// Marca que el resultado de la ejecución tiene que cumplir [`crate::RESULT_SCHEMA`].
    pub async fn require_result(
        &self,
        run_id: String,
        task: crate::ResultTask,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE agent_run SET result_task=?,result_schema=? WHERE id=?",
                params![task.as_str(), crate::RESULT_SCHEMA, run_id],
            )
            .map(|_| ())
            .map_err(storage)
        })
        .await
    }

    /// La tarea con esquema de una ejecución y el informe de su validación, si ya se hizo.
    /// `None` si no existe o su resultado es texto libre.
    pub async fn run_result(
        &self,
        run_id: String,
    ) -> Result<Option<(crate::ResultTask, Option<String>)>, RepositoryError> {
        self.read(move |db| {
            let row: Option<(Option<String>, Option<String>)> = db
                .query_row(
                    "SELECT result_task,result_report FROM agent_run WHERE id=?",
                    [&run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(storage)?;
            Ok(row.and_then(|(task, report)| Some((crate::ResultTask::parse(&task?)?, report))))
        })
        .await
    }

    /// Guarda el informe de validación del resultado.
    pub async fn set_result_report(
        &self,
        run_id: String,
        report: String,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE agent_run SET result_report=? WHERE id=?",
                params![report, run_id],
            )
            .map(|_| ())
            .map_err(storage)
        })
        .await
    }

    /// Pasa una ejecución en cola a `running`; `false` si ya no estaba en cola.
    pub async fn start_run(&self, id: String, now: u64) -> Result<bool, RepositoryError> {
        self.write(move |db| {
            Ok(db
                .execute(
                    "UPDATE agent_run SET state='running',started_at=? WHERE id=? AND state='queued'",
                    params![now, id],
                )
                .map_err(storage)?
                > 0)
        })
        .await
    }

    /// Agrega un paso al registro y suma uno a `steps` si es del modelo.
    /// Una ejecución terminada no admite pasos (`false`). El texto se corta a 6000 caracteres.
    pub async fn append_run_step(
        &self,
        run_id: String,
        kind: StepKind,
        text: String,
        now: u64,
    ) -> Result<bool, RepositoryError> {
        let text = clip(&text, MAX_STEP_CHARS);
        self.write(move |db| {
            let live: i64 = db
                .query_row(
                    "SELECT count(*) FROM agent_run WHERE id=? AND state IN('queued','running')",
                    [&run_id],
                    |r| r.get(0),
                )
                .map_err(storage)?;
            if live == 0 {
                return Ok(false);
            }
            db.execute(
                "INSERT INTO agent_run_step(run_id,ordinal,kind,text,created_at)
                 VALUES(?,(SELECT coalesce(max(ordinal),0)+1 FROM agent_run_step WHERE run_id=?),?,?,?)",
                params![run_id, run_id, kind.as_str(), text, now],
            )
            .map_err(storage)?;
            if kind == StepKind::Model {
                db.execute("UPDATE agent_run SET steps=steps+1 WHERE id=?", [&run_id]).map_err(storage)?;
            }
            Ok(true)
        })
        .await
    }

    /// Termina una ejecución viva con su estado final. Devuelve la ejecución
    /// actualizada, o `None` si ya estaba terminada (el primer cierre gana).
    pub async fn finish_run(
        &self,
        id: String,
        state: RunState,
        result: Option<String>,
        error: Option<String>,
        now: u64,
    ) -> Result<Option<Run>, RepositoryError> {
        if !state.is_terminal() {
            return Err(RepositoryError::InvalidInput);
        }
        let result = result.map(|t| clip(&t, MAX_GOAL_CHARS));
        let error = error.map(|t| clip(&t, 500));
        self.write(move |db| {
            let changed = db
                .execute(
                    "UPDATE agent_run SET state=?,result=?,error=?,finished_at=?
                     WHERE id=? AND state IN('queued','running')",
                    params![state.as_str(), result, error, now, id],
                )
                .map_err(storage)?;
            if changed == 0 {
                return Ok(None);
            }
            db.query_row(&format!("{RUN_SELECT} WHERE r.id=?"), [&id], run_row)
                .map(Some)
                .map_err(storage)
        })
        .await
    }

    /// Marca como fallidas las ejecuciones que quedaron vivas al cerrar la
    /// app; devuelve cuántas.
    pub async fn fail_interrupted_runs(&self, now: u64) -> Result<usize, RepositoryError> {
        self.write(move |db| {
            db.execute(
                "UPDATE agent_run SET state='failed',error='interrupted',finished_at=?
                 WHERE state IN('queued','running')",
                [now],
            )
            .map_err(storage)
        })
        .await
    }

    /// Una ejecución por id.
    pub async fn run(&self, id: String) -> Result<Run, RepositoryError> {
        self.read(move |db| {
            db.query_row(&format!("{RUN_SELECT} WHERE r.id=?"), [&id], run_row)
                .optional()
                .map_err(storage)?
                .ok_or(RepositoryError::NotFound)
        })
        .await
    }

    /// Las `limit` ejecuciones más recientes (vivas primero).
    pub async fn runs(&self, limit: u32) -> Result<Vec<Run>, RepositoryError> {
        self.read(move |db| {
            db.prepare(&format!(
                "{RUN_SELECT} WHERE r.rowid IN(
                    SELECT rowid FROM agent_run WHERE state IN('queued','running')
                    UNION SELECT * FROM(SELECT rowid FROM agent_run ORDER BY created_at DESC, rowid DESC LIMIT ?1))
                 ORDER BY r.state IN('queued','running') DESC, r.created_at DESC, r.rowid DESC LIMIT ?1"
            ))
            .map_err(storage)?
            .query_map([limit.min(200)], run_row)
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }

    /// Cuántas ejecuciones hay en cola o corriendo.
    pub async fn live_runs(&self) -> Result<u32, RepositoryError> {
        self.read(|db| {
            db.query_row(
                "SELECT COUNT(*) FROM agent_run WHERE state IN('queued','running')",
                [],
                |r| r.get(0),
            )
            .map_err(storage)
        })
        .await
    }

    /// Registro de una ejecución, en orden.
    pub async fn run_steps(&self, run_id: String) -> Result<Vec<RunStep>, RepositoryError> {
        self.read(move |db| {
            db.prepare("SELECT run_id,ordinal,kind,text,created_at FROM agent_run_step WHERE run_id=? ORDER BY ordinal")
                .map_err(storage)?
                .query_map([&run_id], |r| {
                    Ok(RunStep {
                        run_id: r.get(0)?,
                        ordinal: r.get(1)?,
                        kind: StepKind::parse(&r.get::<_, String>(2)?).unwrap_or(StepKind::Note),
                        text: r.get(3)?,
                        created_at: r.get(4)?,
                    })
                })
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
        })
        .await
    }

    /// Crea un disparador. Lo creado por la persona queda aprobado; lo creado
    /// por un agente, no. Un schedule parte con su primer disparo en el próximo
    /// instante que cumple su cron después de `now`.
    /// `InvalidInput` si el borrador no es válido o el agente es temporal; `NotFound` si el
    /// agente no existe.
    pub async fn create_trigger(
        &self,
        draft: TriggerDraft,
        origin: Origin,
        now: u64,
    ) -> Result<Trigger, RepositoryError> {
        if !draft.is_valid() {
            return Err(RepositoryError::InvalidInput);
        }
        self.write(move |db| {
            let agent_id = match draft.agent_id {
                Some(id) => id,
                None => db
                    .query_row("SELECT id FROM agent WHERE role='main'", [], |r| r.get(0))
                    .map_err(|_| RepositoryError::NotFound)?,
            };
            let temporary: Option<bool> = db
                .query_row("SELECT temporary FROM agent WHERE id=?", [&agent_id], |r| r.get(0))
                .optional()
                .map_err(storage)?;
            if temporary == Some(true) {
                return Err(RepositoryError::InvalidInput);
            }
            let id = uuid::Uuid::new_v4().to_string();
            let kind = if draft.kind == TriggerKind::Hook { "hook" } else { "schedule" };
            let next = next_run(draft.cron.as_deref(), now);
            db.execute(
                "INSERT INTO agent_trigger(id,kind,name,agent_id,prompt,cron,event,enabled,approved,origin,next_run_at,created_at,approval)
                 VALUES(?,?,?,?,?,?,?,1,?,?,?,?,?)",
                params![id, kind, draft.name.trim(), agent_id, draft.prompt, draft.cron, draft.event,
                    origin == Origin::User, origin.as_str(), next, now, draft.approval.as_str()],
            )
            .map_err(|_| RepositoryError::NotFound)?;
            db.query_row(&format!("{TRIGGER_SELECT} WHERE t.id=?"), [&id], trigger_row).map_err(storage)
        })
        .await
    }

    /// Todos los disparadores, los pendientes de aprobación primero.
    pub async fn triggers(&self) -> Result<Vec<Trigger>, RepositoryError> {
        self.read(|db| {
            db.prepare(&format!(
                "{TRIGGER_SELECT} ORDER BY t.approved, lower(t.name)"
            ))
            .map_err(storage)?
            .query_map([], trigger_row)
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }

    /// Activa o pausa un disparador y, si `approve`, lo aprueba. Un schedule
    /// que se reactiva o aprueba recalcula su próximo disparo desde `now`.
    pub async fn set_trigger(
        &self,
        id: String,
        enabled: bool,
        approve: bool,
        now: u64,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let cron: Option<String> = db
                .query_row("SELECT cron FROM agent_trigger WHERE id=?", [&id], |r| {
                    r.get(0)
                })
                .map_err(|_| RepositoryError::NotFound)?;
            db.execute(
                "UPDATE agent_trigger SET enabled=?,approved=approved OR ?,next_run_at=?,
                 pending_at=NULL,pending_until=NULL,pending_reason=NULL WHERE id=?",
                params![enabled, approve, next_run(cron.as_deref(), now), id],
            )
            .map_err(storage)?;
            Ok(())
        })
        .await
    }

    /// Cambia el nivel con el que corre un disparador. Solo por decisión de la persona.
    pub async fn set_trigger_approval(
        &self,
        id: String,
        level: ApprovalLevel,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            match db
                .execute(
                    "UPDATE agent_trigger SET approval=? WHERE id=?",
                    params![level.as_str(), id],
                )
                .map_err(storage)?
            {
                0 => Err(RepositoryError::NotFound),
                _ => Ok(()),
            }
        })
        .await
    }

    /// Borra un disparador.
    pub async fn delete_trigger(&self, id: String) -> Result<(), RepositoryError> {
        self.write(move |db| {
            if db
                .execute("DELETE FROM agent_trigger WHERE id=?", [&id])
                .map_err(storage)?
                == 0
            {
                Err(RepositoryError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }

    /// Registra como pendientes los schedules activos y aprobados observados hasta `now`.
    /// `opened_at` es el arranque actual (segundos Unix): se saltean fechas anteriores que
    /// todavía no se habían observado. Devuelve también los pendientes de arranques anteriores.
    pub async fn due_schedules(
        &self,
        now: u64,
        opened_at: u64,
    ) -> Result<Vec<Trigger>, RepositoryError> {
        self.write(move |db| {
            let candidates: Vec<Trigger> = db
                .prepare(&format!(
                    "{TRIGGER_SELECT} WHERE t.kind='schedule' AND t.enabled=1 AND t.approved=1
                     AND (t.pending_at IS NOT NULL OR t.next_run_at<=?)
                     ORDER BY COALESCE(t.pending_at,t.next_run_at),t.id"
                ))
                .map_err(storage)?
                .query_map([now], trigger_row)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            let mut due = Vec::new();
            for mut trigger in candidates {
                let previous = trigger.next_run_at;
                if previous.is_some_and(|at| at < opened_at) {
                    trigger.next_run_at =
                        next_run(trigger.cron.as_deref(), opened_at.saturating_sub(1));
                }
                if trigger.pending_at.is_none()
                    && let Some(at) = trigger.next_run_at.filter(|at| *at <= now)
                {
                    trigger.pending_at = Some(at);
                    trigger.pending_until = Some(schedule_deadline(at, next_run(trigger.cron.as_deref(), at)));
                    trigger.next_run_at = next_run(trigger.cron.as_deref(), now);
                }
                if trigger.next_run_at != previous {
                    db.execute(
                        "UPDATE agent_trigger SET pending_at=?,pending_until=?,next_run_at=? WHERE id=?",
                        params![trigger.pending_at, trigger.pending_until, trigger.next_run_at, trigger.id],
                    )
                    .map_err(storage)?;
                }
                if trigger.pending_at.is_some() {
                    due.push(trigger);
                }
            }
            Ok(due)
        })
        .await
    }

    /// Admite el vencimiento `at` de `id` a `now` (segundos Unix), registrando la ejecución
    /// y consumiendo el pendiente en una transacción. `None` si ya cambió, `Busy` si no hay cupo.
    pub async fn admit_schedule(
        &self,
        id: String,
        at: u64,
        now: u64,
        limit: u32,
    ) -> Result<Option<Run>, RepositoryError> {
        self.write(move |db| {
            let live: u32 = db
                .query_row(
                    "SELECT COUNT(*) FROM agent_run WHERE state IN ('queued','running')",
                    [],
                    |row| row.get(0),
                )
                .map_err(storage)?;
            if live >= limit {
                return Err(RepositoryError::Busy);
            }
            let run_id = uuid::Uuid::new_v4().to_string();
            let inserted = db.execute(
                "INSERT INTO agent_run(id,agent_id,source,root_source,goal,state,created_at,approval)
                 SELECT ?1,agent_id,'schedule','schedule',prompt,'queued',?2,approval
                 FROM agent_trigger WHERE id=?3 AND pending_at=?4 AND pending_until>?2 AND enabled=1 AND approved=1",
                params![run_id, now, id, at],
            ).map_err(storage)?;
            if inserted == 0 {
                return Ok(None);
            }
            db.execute(
                "UPDATE agent_trigger SET pending_at=NULL,pending_until=NULL,pending_reason=NULL,last_run_at=? WHERE id=?",
                params![now, id],
            ).map_err(storage)?;
            db.query_row(&format!("{RUN_SELECT} WHERE r.id=?"), [&run_id], run_row)
                .map(Some)
                .map_err(storage)
        }).await
    }

    /// Anota el motivo del bloqueo del vencimiento `at` (segundos Unix). Si `expired`,
    /// registra la omisión definitiva y libera el pendiente. Devuelve si aún coincidía.
    pub async fn block_schedule(
        &self,
        id: String,
        at: u64,
        reason: String,
        expired: bool,
    ) -> Result<bool, RepositoryError> {
        self.write(move |db| {
            let statement = if expired {
                "UPDATE agent_trigger SET last_skip_at=pending_at,last_skip_reason=?3,
                  pending_at=NULL,pending_until=NULL,pending_reason=NULL WHERE id=?1 AND pending_at=?2"
            } else {
                "UPDATE agent_trigger SET pending_reason=?3 WHERE id=?1 AND pending_at=?2"
            };
            db.execute(statement, params![id, at, reason])
                .map(|changed| changed > 0)
                .map_err(storage)
        })
        .await
    }

    /// Hooks activos y aprobados que escuchan `event`; marca su último disparo.
    pub async fn claim_hooks(
        &self,
        event: String,
        now: u64,
    ) -> Result<Vec<Trigger>, RepositoryError> {
        self.write(move |db| {
            let hooks: Vec<Trigger> = db
                .prepare(&format!(
                    "{TRIGGER_SELECT} WHERE t.kind='hook' AND t.enabled=1 AND t.approved=1 AND t.event=?"
                ))
                .map_err(storage)?
                .query_map([&event], trigger_row)
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)?;
            for t in &hooks {
                db.execute("UPDATE agent_trigger SET last_run_at=? WHERE id=?", params![now, t.id])
                    .map_err(storage)?;
            }
            Ok(hooks)
        })
        .await
    }

    /// Propone una skill. Las de agentes quedan sin aprobar. Devuelve su id.
    /// `InvalidInput` por nombre o texto fuera de límites (mismos de [`install_skill`](Self::install_skill)).
    pub async fn propose_skill(
        &self,
        name: String,
        instructions: String,
        origin: Origin,
        now: u64,
    ) -> Result<String, RepositoryError> {
        let name = name.trim().to_owned();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err(RepositoryError::InvalidInput);
        }
        let id = format!("skill-{}", uuid::Uuid::new_v4());
        let item = CatalogItem {
            id: id.clone(),
            name,
            kind: crate::CatalogKind::Skill,
            version: "1".to_owned(),
            read_only: true,
        };
        self.install_skill(item, instructions, now).await?;
        if origin == Origin::Agent {
            let target = id.clone();
            self.write(move |db| {
                db.execute(
                    "UPDATE skill SET origin='agent',approved=0 WHERE item_id=?",
                    [&target],
                )
                .map_err(storage)?;
                Ok(())
            })
            .await?;
        }
        Ok(id)
    }

    /// Aprueba una skill propuesta por un agente.
    pub async fn approve_skill(&self, id: String) -> Result<(), RepositoryError> {
        self.write(move |db| {
            if db
                .execute("UPDATE skill SET approved=1 WHERE item_id=?", [&id])
                .map_err(storage)?
                == 0
            {
                Err(RepositoryError::NotFound)
            } else {
                Ok(())
            }
        })
        .await
    }

    /// Las skills aprobadas que le tocan a un agente con `profile` como perfil efectivo: las
    /// asignadas a él y las que no están asignadas a ningún perfil.
    pub async fn skills_for(&self, profile: &str) -> Result<Vec<SkillContext>, RepositoryError> {
        let profile = profile.to_owned();
        let elsewhere: std::collections::HashSet<String> = self
            .read(move |db| {
                db.prepare(
                    "SELECT item_id FROM catalog_assignment GROUP BY item_id
                     HAVING sum(profile_id=?)=0",
                )
                .map_err(storage)?
                .query_map([&profile], |r| r.get(0))
                .map_err(storage)?
                .collect::<rusqlite::Result<_>>()
                .map_err(storage)
            })
            .await?;
        let mut skills = self.approved_skills().await?;
        skills.retain(|skill| !elsewhere.contains(&skill.id));
        Ok(skills)
    }

    /// Skills aprobadas.
    pub async fn approved_skills(&self) -> Result<Vec<SkillContext>, RepositoryError> {
        Ok(self
            .skills()
            .await?
            .into_iter()
            .filter(|s| s.approved && !s.archived)
            .collect())
    }
}
