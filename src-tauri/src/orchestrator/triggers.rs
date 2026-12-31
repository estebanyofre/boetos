//! Disparadores automáticos: horarios, eventos y recordatorios.

use super::*;

/// Disparos automáticos (schedules y hooks) por hora.
pub(super) const AUTOMATIC_PER_HOUR: usize = 30;

/// Segundos entre revisiones de schedules.
pub(super) const TICK_SECS: u64 = 30;

pub(super) const BAD_TRIGGER: &str =
    "Datos inválidos (intervalo mínimo 60 s, evento conocido, texto no vacío).";

pub(super) fn trigger_draft(
    kind: TriggerKind,
    name: String,
    cron: Option<String>,
    event: Option<String>,
    prompt: String,
) -> TriggerDraft {
    TriggerDraft {
        kind,
        name,
        agent_id: None,
        prompt,
        cron,
        event,
        approval: ApprovalLevel::Manual,
    }
}

impl Orchestrator {
    /// Reserva un disparo en la ventana de una hora hasta `at` (segundos Unix).
    /// Devuelve `false` si no hay lugar.
    pub(super) fn allow_automatic(&self, at: u64) -> bool {
        let Ok(mut window) = self.0.automatic.lock() else {
            return false;
        };
        window.retain(|&s| at.saturating_sub(s) < 3600);
        if window.len() >= AUTOMATIC_PER_HOUR {
            return false;
        }
        window.push_back(at);
        true
    }

    /// Avisa de a uno los vencidos a `now` (segundos Unix): cada uno queda avisado recién después
    /// de mostrarlo. Uno atrasado lleva su hora original.
    pub(super) async fn ring_due_reminders(&self, now: u64) {
        loop {
            let (due, lost) = match self.0.db.claim_due_reminder(now).await {
                Ok(claim) => claim,
                Err(error) => {
                    log_warn!("recordatorios: no se pudieron leer: {error}");
                    return;
                }
            };
            if lost > 0 {
                self.changed();
            }
            let Some(reminder) = due else { return };
            let body = if now.saturating_sub(reminder.at) < 60 {
                reminder.text
            } else {
                format!(
                    "{} · {}",
                    boetos_tasks::local_time(reminder.at),
                    reminder.text
                )
            };
            let shown = (self.0.alert)("Recordatorio", &body);
            if let Err(error) = self.0.db.finish_reminder(reminder.id, shown, now).await {
                log_warn!("recordatorios: no se pudo anotar el aviso: {error}");
                return;
            }
            self.changed();
        }
    }

    /// Pendientes y perdidos, para el panel y el teléfono.
    pub async fn reminders(&self) -> Result<Vec<boetos_tasks::Reminder>, &'static str> {
        self.0.db.open_reminders().await.map_err(|_| "storage")
    }

    /// Cancela un pendiente o descarta un perdido; `not_found` si ya no está.
    pub async fn remove_reminder(&self, id: u32) -> Result<(), &'static str> {
        match self.0.db.cancel_reminder(id).await {
            Ok(()) => {
                self.changed();
                Ok(())
            }
            Err(RepositoryError::NotFound) => Err("not_found"),
            Err(_) => Err("storage"),
        }
    }

    /// Hace sonar los recordatorios a su hora. Duerme hasta el próximo, como mucho una vuelta del
    /// reloj (así alcanza los que vencieron con la PC suspendida).
    pub(super) async fn run_reminders(&self) {
        loop {
            self.ring_due_reminders(unix_now()).await;
            let next = self.0.db.pending_reminders().await.ok();
            let wait = next
                .and_then(|pending| pending.first().map(|r| r.at))
                .map_or(TICK_SECS, |at| {
                    at.saturating_sub(unix_now()).clamp(1, TICK_SECS)
                });
            tokio::select! {
                () = self.0.root.cancelled() => return,
                () = self.0.reminders.notified() => {}
                () = tokio::time::sleep(Duration::from_secs(wait)) => {}
            }
        }
    }

    /// Atiende los schedules observados antes de `at` desde `opened_at` (segundos Unix).
    /// Conserva los bloqueados hasta su plazo; al agotarlo registra y avisa la omisión.
    pub(super) async fn tick(&self, at: u64, opened_at: u64) {
        if self.0.root.is_cancelled() {
            return;
        }
        let due = match self.0.db.due_schedules(at, opened_at).await {
            Ok(due) => due,
            Err(error) => {
                log_warn!("orquestación: no se pudieron leer los schedules: {error}");
                return;
            }
        };
        for trigger in due {
            let (Some(scheduled_at), Some(until)) = (trigger.pending_at, trigger.pending_until)
            else {
                continue;
            };
            let expired = at >= until;
            let reason = if expired {
                trigger.pending_reason.as_deref().unwrap_or("deadline")
            } else if !self.allow_automatic(at) {
                "hour_limit"
            } else {
                let admitted = self
                    .0
                    .db
                    .admit_schedule(trigger.id.clone(), scheduled_at, at, MAX_LIVE_RUNS)
                    .await;
                if let Ok(Some(run)) = admitted {
                    self.queue_run(&run, &self.0.root);
                    continue;
                }
                if let Ok(mut window) = self.0.automatic.lock()
                    && let Some(index) = window.iter().rposition(|&slot| slot == at)
                {
                    window.remove(index);
                }
                match admitted {
                    Ok(_) => continue,
                    Err(RepositoryError::Busy) => "busy",
                    Err(error) => {
                        log_warn!("orquestación: no se pudo admitir un schedule: {error}");
                        "storage"
                    }
                }
            };
            match self
                .0
                .db
                .block_schedule(trigger.id, scheduled_at, reason.to_owned(), expired)
                .await
            {
                Ok(true) if expired => {
                    (self.0.alert)(
                        Text::ScheduleMissed.get(),
                        &crate::host_text::schedule_miss(&trigger.name, scheduled_at, reason),
                    );
                    self.changed();
                }
                Err(error) => {
                    log_warn!("orquestación: no se pudo anotar el estado del schedule: {error}")
                }
                _ => {}
            }
        }
    }

    /// Despacha un `event` de la app con su `detail` a los hooks aprobados de agentes y de
    /// workflows (`trigger.hook`). El llamador filtra los cierres originados por hooks antes
    /// de llegar acá. Si falla el almacenamiento, lo registra y omite los hooks de agentes.
    pub(super) async fn fire_event(&self, event: &str, detail: &str) {
        (self.0.forward_hook)(event, detail);
        let hooks = match self.0.db.claim_hooks(event.to_owned(), unix_now()).await {
            Ok(hooks) => hooks,
            Err(error) => {
                log_warn!("orquestación: no se pudieron leer los hooks: {error}");
                return;
            }
        };
        for hook in hooks {
            if !self.allow_automatic(unix_now()) {
                log_warn!(
                    "orquestación: tope horario alcanzado; se omite el hook «{}»",
                    hook.name
                );
                continue;
            }
            log_info!("orquestación: hook «{}» por {event}", hook.name);
            let goal = clip(
                &format!("{}\n\nEvento: {event}\n{detail}", hook.prompt),
                MAX_GOAL_CHARS,
            );
            let authority = RunAuthority {
                conversation_id: None,
                approval: hook.approval,
            };
            self.start(
                hook.agent_id,
                None,
                RunSource::Hook,
                goal,
                authority,
                &self.0.root,
            )
            .await
            .ok();
        }
    }

    /// Avisa de un mensaje de la persona a los hooks `conversation_message`.
    pub async fn notify_message(&self, content: &str) {
        self.fire_event("conversation_message", &clip(content, 500))
            .await;
    }

    /// Un schedule que terminó bien le deja su resultado a la persona, con un aviso del sistema:
    /// en el chat donde dejó sus tarjetas o, si no pidió permisos, en uno nuevo. Esto último se
    /// omite si el propio agente ya avisó o abrió un chat con una acción.
    pub(super) async fn deliver_schedule_result(&self, run: &Run) {
        let text = run.result.as_deref().unwrap_or("").trim();
        if let Some(chat) = &run.conversation_id
            && !text.is_empty()
        {
            self.post(chat, text).await;
            (self.0.alert)(&run.agent_name, &clip(text, 160));
            return;
        }
        let steps = self
            .0
            .db
            .run_steps(run.id.clone())
            .await
            .unwrap_or_default();
        let already = steps.iter().any(|s| {
            s.kind == StepKind::Action
                && (s.text.starts_with("Notify") || s.text.starts_with("NewChat"))
        });
        if already || text.is_empty() {
            return;
        }
        let title = format!("{}: {}", run.agent_name, clip(&run.goal, 40));
        // El resultado ya viene desarmado por `converse`, con los bloques que armó el anfitrión.
        self.open_chat_as_is(&title, text, false).await;
        (self.0.alert)(&run.agent_name, &clip(text, 160));
    }

    /// Crea un schedule o hook ya aprobado, que va a correr con el nivel `level`.
    pub(super) async fn add_trigger(
        &self,
        mut draft: TriggerDraft,
        agent: Option<String>,
        level: ApprovalLevel,
    ) -> Result<String, String> {
        draft.approval = level;
        if let Some(name) = agent {
            match self.find_agent(&name).await {
                Some(found) => draft.agent_id = Some(found.id),
                None => return Err(format!("No existe el agente «{name}».")),
            }
        }
        match self
            .0
            .db
            .create_trigger(draft, Origin::Agent, unix_now())
            .await
        {
            Ok(trigger) => {
                let _ = self
                    .0
                    .db
                    .set_trigger(trigger.id, true, true, unix_now())
                    .await;
                self.changed();
                Ok("Creado y activo.".into())
            }
            Err(_) => Err(BAD_TRIGGER.into()),
        }
    }
}
