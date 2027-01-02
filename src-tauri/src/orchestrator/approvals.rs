//! Nivel del chat, permisos y tarjetas de aprobación de acciones.

use super::*;
use super::{actions::BAD_CATEGORY, triggers::BAD_TRIGGER};

const CARD_SHOWN: &str = "Le mostré una tarjeta a la persona; todavía no se hizo. Su decisión llega en un bloque boetos-resolution.";

const CARD_WAITING: &str = "Ya le dejaste una tarjeta a la persona por esto mismo: no lo repitas. Seguí con lo demás y aclaralo en tu resultado.";

const CARD_LEFT: &str = "Todavía no se hizo: necesita el permiso de la persona y le dejé una tarjeta en el chat. Si lo permite, se ejecuta solo. Seguí con lo que no dependa de esto y aclaralo en tu resultado.";

impl Orchestrator {
    /// Nivel vigente: el del chat, el de la ejecución o el de los chats nuevos. Si no se puede
    /// leer, el más estricto.
    pub(super) async fn level(
        &self,
        run_id: Option<&str>,
        conversation: Option<&str>,
    ) -> ApprovalLevel {
        let db = &self.0.db;
        match (conversation, run_id) {
            (Some(chat), _) => db.conversation_approval(chat.to_owned()).await,
            (None, Some(run)) => db.run_approval(run.to_owned()).await,
            (None, None) => db.default_approval().await,
        }
        .unwrap_or(ApprovalLevel::Manual)
    }

    /// Corre una acción o deja su tarjeta, según el nivel vigente.
    ///
    /// Devuelve el texto para el modelo y, si hay, un bloque para el mensaje con si espera a la
    /// persona. Sin un chat delante (`conversation` vacío), la tarjeta va al chat de la
    /// ejecución. `chat_answer` registra efectos antes de despacharlos.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn attempt(
        &self,
        action: Action,
        caller: &Agent,
        run_id: Option<&str>,
        conversation: Option<&str>,
        cancel: &CancellationToken,
        chat_answer: Option<&ChatAnswerRun>,
        brake: Option<&str>,
    ) -> (String, Option<(String, bool)>) {
        let route = action_route(&action);
        if conversation.is_none()
            && (route.needs_chat() || (run_id.is_none() && route.needs_card()))
        {
            return (
                "Esto necesita a la persona: solo se puede dentro de un chat con ella.".into(),
                None,
            );
        }
        // Sin tarjeta para algo que no se va a poder hacer.
        if let Some(why) = self.refusal(&action, caller).await {
            return (why, None);
        }
        let mut level = self.level(run_id, conversation).await;
        // Lo que cambia la app o suma capacidades no se aplica sin que alguien lo vea, aunque la
        // automatización corra en Automático: pudo pedirlo un texto ajeno.
        if conversation.is_none() && route.needs_card() && level == ApprovalLevel::Automatic {
            level = ApprovalLevel::SemiAutomatic;
        }
        // El revisor solo endurece: lo frenado pide permiso como en Manual.
        // Lo que sale hacia otra persona se ve siempre antes, también en Automático.
        // Igual que usar una clave guardada.
        if brake.is_some() || route == ActionRoute::Contact || action == Action::LoginPage {
            level = ApprovalLevel::Manual;
        }
        let title = action_label(english(), &action);
        let reads = source_label(&action);
        let name = action_name(&action);
        let effect = action_effect(&name);
        // Un ensayo con definición propia puede guardar un borrador. Una anotación
        // de solo lectura del servidor MCP no certifica que la herramienta no cambie nada.
        let writes = matches!(effect, Effect::Write | Effect::Send)
            || matches!(
                &action,
                Action::DryRunWorkflow {
                    definition: Some(_),
                    ..
                }
            );
        let tracked = chat_answer.filter(|_| writes);
        let effect_label = format!("{name}: {}", clip(&title, 120));
        let (result, block) = if route.host_decides() {
            let seen = run_id
                .filter(|_| conversation.is_none())
                .map(|run| (run.to_owned(), action.clone()));
            if let Some(seen) = &seen
                && self.0.left.lock().is_ok_and(|left| left.contains(seen))
            {
                return (CARD_WAITING.into(), None);
            }
            let profile = capability_profile(&caller.profile_id);
            let draft = matches!(&action, Action::ProposeWorkflow { .. });
            let ticket = match self.begin_answer_effect(tracked, &effect_label).await {
                Ok(ticket) => ticket,
                Err(why) => return (why.into(), None),
            };
            let mut done = self.perform_host(action, profile, level, cancel).await;
            if let (Some(reason), Some((fence, true))) = (brake, &mut done.1) {
                *fence = risk::with_reason(std::mem::take(fence), reason);
            }
            if let Some((fence, true)) = &done.1 {
                let replace = if draft {
                    if done.0.is_ok() {
                        self.confirm_answer_effect(ticket).await;
                    }
                    None
                } else {
                    ticket
                };
                if let Err(why) = self
                    .track_answer_card(tracked, &effect_label, fence, replace)
                    .await
                {
                    return (why.into(), None);
                }
            } else if done.0.is_ok() {
                self.confirm_answer_effect(ticket).await;
            }
            if let (Some(seen), Some((_, true))) = (seen, &done.1)
                && let Ok(mut left) = self.0.left.lock()
            {
                if left.len() >= MAX_LEFT {
                    left.remove(0);
                }
                left.push(seen);
            }
            done
        } else {
            let grant = self.grant_for(&action).await;
            let remembered = match &grant {
                Some(grant) => self
                    .0
                    .db
                    .action_granted(grant.key.clone())
                    .await
                    .unwrap_or(false),
                None => false,
            };
            match approval_for(level, effect, remembered) {
                Verdict::Allow => {
                    let ticket = match self.begin_answer_effect(tracked, &effect_label).await {
                        Ok(ticket) => ticket,
                        Err(why) => return (why.into(), None),
                    };
                    let done = self
                        .execute(action, caller, run_id, conversation, cancel)
                        .await;
                    if done.0.is_ok() {
                        self.confirm_answer_effect(ticket).await;
                    }
                    done
                }
                Verdict::Ask { can_remember } => {
                    let root = self
                        .chat_project(conversation)
                        .await
                        .filter(|_| route == ActionRoute::ProjectFolder)
                        .map(|project| project.path);
                    let held = Held {
                        root,
                        action,
                        caller: caller.clone(),
                        run_id: run_id.map(str::to_owned),
                        conversation: conversation.map(str::to_owned),
                        chat: None,
                        grant: grant.filter(|_| can_remember),
                        at: Instant::now(),
                        web: None,
                    };
                    match self.hold(held) {
                        Some(fence) => {
                            let fence = match brake {
                                Some(reason) => risk::with_reason(fence, reason),
                                None => fence,
                            };
                            if let Err(why) = self
                                .track_answer_card(tracked, &effect_label, &fence, None)
                                .await
                            {
                                return (why.into(), None);
                            }
                            (Ok(CARD_SHOWN.into()), Some((fence, true)))
                        }
                        None => return (CARD_WAITING.into(), None),
                    }
                }
            }
        };
        match block {
            Some((fence, true)) if conversation.is_none() => {
                (self.leave_card(run_id, &title, &fence).await, None)
            }
            block => {
                let text = match result {
                    Ok(text) if block.is_none() => self.cite(run_id, reads, text),
                    Ok(text) | Err(text) => text,
                };
                (text, block)
            }
        }
    }

    /// Reserva un efecto de `action` antes del despacho. Si una tarjeta anterior
    /// se aprobó durante el reintento, rechaza nuevos efectos de ese reintento.
    pub(super) async fn begin_answer_effect(
        &self,
        attempt: Option<&ChatAnswerRun>,
        action: &str,
    ) -> Result<Option<String>, &'static str> {
        let Some(attempt) = attempt else {
            return Ok(None);
        };
        let id = uuid::Uuid::new_v4().to_string();
        let allowed = self
            .0
            .db
            .begin_chat_effect(
                &attempt.question_id,
                &attempt.attempt_id,
                &id,
                action,
                attempt.repeating,
            )
            .await
            .map_err(|_| "No se pudo registrar el posible efecto; no se ejecutó.")?;
        if !allowed {
            return Err(
                "Otro intento de esta pregunta pudo actuar durante la repetición. No se ejecutó esta acción: avisale a la persona.",
            );
        }
        Ok(Some(id))
    }

    /// Asocia una tarjeta con el intento que la creó, sin contar aún un efecto.
    /// `replace` retira el registro provisional de un anfitrión que solo pidió permiso.
    async fn track_answer_card(
        &self,
        attempt: Option<&ChatAnswerRun>,
        action: &str,
        fence: &str,
        replace: Option<String>,
    ) -> Result<(), &'static str> {
        if let (Some(attempt), Some(id)) = (attempt, proposal_id(fence)) {
            self.0
                .db
                .register_chat_effect_card(
                    &attempt.question_id,
                    &attempt.attempt_id,
                    &id,
                    action,
                    replace,
                )
                .await
                .map_err(|_| "No se pudo registrar la propuesta; no se publicó.")?;
        }
        Ok(())
    }

    /// Confirma un efecto tras el éxito. Si el disco falla, queda registrado como posible.
    pub(crate) async fn confirm_answer_effect(&self, ticket: Option<String>) {
        if let Some(id) = ticket
            && let Err(error) = self.0.db.finish_chat_effect(id).await
        {
            log_warn!("chat: no se pudo confirmar un efecto registrado: {error}");
        }
    }

    /// Corre una acción ya permitida. El texto es para el modelo: `Err` si no se pudo hacer.
    pub(super) async fn execute(
        &self,
        action: Action,
        caller: &Agent,
        run_id: Option<&str>,
        conversation: Option<&str>,
        cancel: &CancellationToken,
    ) -> (Result<String, String>, Option<(String, bool)>) {
        if action_route(&action).is_host() {
            let profile = capability_profile(&caller.profile_id);
            return self
                .perform_host(action, profile, ApprovalLevel::Automatic, cancel)
                .await;
        }
        let result = self
            .perform(action, caller, run_id, conversation, cancel)
            .await;
        (result, None)
    }

    /// Por qué una acción no se puede hacer, antes de molestar a la persona con una tarjeta.
    async fn refusal(&self, action: &Action, caller: &Agent) -> Option<String> {
        if let Action::MessageContact { contact, .. } = action {
            let known = match self.contacts() {
                Some(service) => service.find(contact).await.is_some(),
                None => false,
            };
            if !known {
                return Some(format!(
                    "No hay un contacto vinculado que se llame «{contact}»."
                ));
            }
        }
        let named = match action {
            Action::Delegate { .. } | Action::CancelRun { .. } | Action::CreateAgent { .. }
                if !caller.can_delegate =>
            {
                return Some("No tenés permiso para delegar.".into());
            }
            Action::Delegate {
                task: Some(task), ..
            } if !task.trim().is_empty() && ResultTask::parse(task).is_none() => {
                return Some("task solo puede ser research o project_status.".into());
            }
            Action::Delegate { agent, .. } => Some(agent),
            Action::Schedule { agent, .. } | Action::Hook { agent, .. } => agent.as_ref(),
            _ => None,
        };
        if let Some(name) = named
            && self.find_agent(name).await.is_none()
        {
            return Some(format!("No existe el agente «{name}»; usá list_agents."));
        }
        let draft = match action {
            Action::Schedule {
                name, cron, prompt, ..
            } => trigger_draft(
                TriggerKind::Schedule,
                name.clone(),
                Some(cron.clone()),
                None,
                prompt.clone(),
            ),
            Action::Hook {
                name,
                event,
                prompt,
                ..
            } => trigger_draft(
                TriggerKind::Hook,
                name.clone(),
                None,
                Some(event.clone()),
                prompt.clone(),
            ),
            Action::Remember { category, .. } if MemoryCategory::parse(category).is_none() => {
                return Some(BAD_CATEGORY.into());
            }
            _ => return None,
        };
        (!draft.is_valid()).then(|| BAD_TRIGGER.to_owned())
    }

    /// Qué queda permitido si la persona elige «siempre». `None` si la acción no lo admite.
    async fn grant_for(&self, action: &Action) -> Option<ActionGrant> {
        let (en, name) = (english(), action_name(action));
        let (key, label) = match action {
            Action::Delegate { agent, .. } => {
                let agent = agent.trim();
                (
                    format!("{name}:{}", agent.to_lowercase()),
                    cards::grant_delegate(en, agent),
                )
            }
            // Atado a la versión: si el workflow cambia, se vuelve a preguntar.
            Action::RunWorkflow { id, .. } => {
                let found = WorkflowStore::get(&*self.0.db, id).await.ok().flatten()?;
                (
                    format!("{name}:{id}@{}", found.summary.current_version),
                    cards::grant_run_workflow(en, &found.summary.name),
                )
            }
            Action::PauseWorkflow { id } => {
                (format!("{name}:{id}"), cards::grant_pause_workflow(en, id))
            }
            _ => {
                let label = cards::grant_action(en, &name)?;
                (name, label)
            }
        };
        Some(ActionGrant { key, label })
    }

    /// Guarda una acción a la espera de la persona y devuelve su tarjeta. En un chat reemplaza
    /// a la que hubiera por lo mismo; una ejecución no la repite y recibe `None`.
    pub(super) fn hold(&self, held: Held) -> Option<String> {
        let en = english();
        let mut rows = cards::action_rows(en, &held.action);
        // Se nombra y se señala lo que se va a tocar.
        let on_computer = self.point_at(held.conversation.as_deref(), &held.action, &mut rows);
        self.browser_rows(held.conversation.as_deref(), &held.action, &mut rows);
        if let Some(service) = held.web.as_ref().and_then(|web| web.service.as_ref()) {
            rows.push(cards::row(
                if en {
                    "SearXNG instance"
                } else {
                    "Instancia SearXNG"
                },
                service,
            ));
        }
        if let (Action::WriteFile { path, .. }, Some(root)) = (&held.action, &held.root) {
            let replaced = replaced_lines(std::path::Path::new(root), path);
            rows.insert(0, cards::write_row(en, replaced));
        }
        if let (Action::RunCommand { .. }, Some(root), Some(copies)) =
            (&held.action, &held.root, self.file_copies())
        {
            rows.push(cards::undo_row(
                en,
                copies.uncovered(std::path::Path::new(root)),
            ));
        }
        if held.run_id.is_some() {
            rows.insert(0, cards::asker_row(en, &held.caller.name));
        }
        let mut buttons = vec!["once"];
        if let Some(grant) = &held.grant {
            buttons.push("always");
            rows.push(cards::always_row(en, &grant.label));
        }
        buttons.push("reject");
        let block = ProposalBlock {
            id: format!("pa-{}", uuid::Uuid::new_v4().simple()),
            // Ni `computer` ni `contact` se aprueban desde el teléfono: se deciden en la PC.
            kind: match &held.action {
                Action::MessageContact { .. } => "contact",
                Action::ClickPage { .. }
                | Action::TypeInPage { .. }
                | Action::OpenPage { .. }
                | Action::LoginPage => "browser",
                _ if on_computer => "computer",
                _ => "action",
            }
            .into(),
            title: action_label(en, &held.action),
            rows,
            warning: String::new(),
            secrets: Vec::new(),
            assign: None,
            buttons: buttons.into_iter().map(str::to_owned).collect(),
        };
        let mut all = self.0.held.lock().ok()?;
        all.retain(|_, other| other.at.elapsed() < CARD_TTL);
        let same = all
            .iter()
            .find(|(_, other)| {
                other.action == held.action
                    && other.run_id == held.run_id
                    && other.conversation == held.conversation
            })
            .map(|(id, _)| id.clone());
        if let Some(id) = same {
            if held.run_id.is_some() {
                return None;
            }
            all.remove(&id);
        }
        all.insert(block.id.clone(), held);
        Some(proposal_fence(&block))
    }

    /// La tarjeta donde la persona escribe usuario y clave; solo viajan al anfitrión.
    pub(super) fn login_card(&self, chat: &str) -> Result<String, String> {
        let browser = self.browser().ok_or("El navegador no está disponible.")?;
        let (id, origin) = browser.save_card(chat)?;
        let en = english();
        let block = ProposalBlock {
            id,
            kind: "login".into(),
            title: if en {
                "Save the password of this site"
            } else {
                "Guardar la clave de este sitio"
            }
            .into(),
            rows: vec![cards::row(if en { "Site" } else { "Sitio" }, &origin)],
            warning: String::new(),
            secrets: if en {
                vec!["user".into(), "password".into()]
            } else {
                vec!["usuario".into(), "contraseña".into()]
            },
            assign: None,
            buttons: vec!["apply".into(), "reject".into()],
        };
        Ok(proposal_fence(&block))
    }

    /// Lo que la tarjeta de una acción del navegador tiene que nombrar.
    fn browser_rows(
        &self,
        conversation: Option<&str>,
        action: &Action,
        rows: &mut Vec<boetos_tasks::ProposalRow>,
    ) {
        let Some(browser) = self.browser() else {
            return;
        };
        let chat = conversation.unwrap_or_default();
        let en = english();
        match action {
            Action::ClickPage { element } | Action::TypeInPage { element, .. } => {
                let found = browser.describe(chat, *element);
                let label = if en { "Element" } else { "Elemento" };
                rows.insert(0, cards::row(label, found.as_deref().unwrap_or("?")));
            }
            Action::LoginPage => {
                if let Ok(login) = browser.pending_login(chat) {
                    rows.push(cards::row(if en { "Site" } else { "Sitio" }, &login.origin));
                    rows.push(cards::row(if en { "User" } else { "Usuario" }, &login.user));
                }
            }
            _ => {}
        }
    }

    /// Para un clic o una escritura: agrega a la tarjeta qué elemento es y lo señala.
    fn point_at(
        &self,
        conversation: Option<&str>,
        action: &Action,
        rows: &mut Vec<boetos_tasks::ProposalRow>,
    ) -> bool {
        let (Action::ClickElement { look, element } | Action::TypeText { look, element, .. }) =
            action
        else {
            return false;
        };
        let found = self.computer().and_then(|computer| {
            let found = computer.describe(conversation.unwrap_or_default(), look, *element)?;
            computer.point(Some(found.1));
            Some(found.0)
        });
        let label = if english() { "Element" } else { "Elemento" };
        rows.insert(0, cards::row(label, found.as_deref().unwrap_or("?")));
        true
    }

    /// Deja la tarjeta de una ejecución en su chat (lo crea si no tiene) y avisa. Devuelve lo
    /// que se le dice al agente.
    async fn leave_card(&self, run_id: Option<&str>, title: &str, fence: &str) -> String {
        const NOBODY: &str =
            "Necesita el permiso de la persona y no hay un chat donde pedírselo: no se ejecutó.";
        let db = &self.0.db;
        let Some(id) = run_id else {
            return NOBODY.into();
        };
        let Ok(run) = db.run(id.to_owned()).await else {
            return NOBODY.into();
        };
        let chat = match &run.conversation_id {
            Some(chat) => chat.clone(),
            None => {
                let level = self.level(Some(id), None).await;
                let name = format!("{}: {}", run.agent_name, clip(&run.goal, 40));
                let Ok(chat) = db.create_conversation(&name).await else {
                    return NOBODY.into();
                };
                let _ = db.set_conversation_approval(&chat.id, level).await;
                let _ = db
                    .set_run_conversation(id.to_owned(), chat.id.clone())
                    .await;
                (self.0.inbox)(Some(chat.id.clone()), None);
                chat.id
            }
        };
        let text = format!(
            "{}\n\n{fence}",
            neutralize_reserved_fences(&cards::needs_permission(english(), &run.agent_name))
        );
        self.place_card(fence, &chat);
        if !self.post(&chat, &text).await {
            return NOBODY.into();
        }
        (self.0.alert)(
            Text::AgentNeedsPermission.get(),
            &format!("{}: {}", run.agent_name, clip(title, 120)),
        );
        CARD_LEFT.into()
    }

    /// Ata la propuesta de `fence` al chat donde se va a mostrar, sea una acción retenida acá o
    /// una del anfitrión. Sin esto no se puede decidir. Otros bloques se ignoran.
    pub(super) fn place_card(&self, fence: &str, chat: &str) {
        let Some(id) = proposal_id(fence) else {
            return;
        };
        if let Ok(mut all) = self.0.held.lock()
            && let Some(held) = all.get_mut(&id)
        {
            held.chat = Some(chat.to_owned());
            return;
        }
        if let Some(host) = self.0.host.get() {
            host.place_card(&id, chat);
        }
    }

    /// [`resolve_held_under`](Self::resolve_held_under) sin dueño, como desde el panel.
    #[cfg(test)]
    pub async fn resolve_held(
        &self,
        id: &str,
        decision: &str,
        chat: &str,
    ) -> Option<Result<Result<String, String>, &'static str>> {
        self.resolve_held_under(id, decision, chat, None).await
    }

    /// Aplica la decisión de la persona sobre la tarjeta de una acción. `None` si la tarjeta no
    /// es de acá. `decision` es `once`, `always` o `reject`; `chat`, la conversación desde la
    /// que se decide.
    ///
    /// # Errores
    /// `expired` si venció; `invalid` si la tarjeta no ofrecía «siempre» o no se mostró en ese
    /// chat (sigue pendiente); `storage` si no se pudo guardar el permiso (no se ejecuta).
    /// Lo aprobado, y lo que delegue, se detiene al cancelar `owner`, si viene.
    pub async fn resolve_held_under(
        &self,
        id: &str,
        decision: &str,
        chat: &str,
        owner: Option<&CancellationToken>,
    ) -> Option<Result<Result<String, String>, &'static str>> {
        let held = {
            let mut all = self.0.held.lock().ok()?;
            let shown = all.get(id)?;
            if shown.chat.as_deref() != Some(chat) {
                return Some(Err("invalid"));
            }
            let grant = &shown.grant;
            if decision == "apply" || (decision == "always" && grant.is_none()) {
                return Some(Err("invalid"));
            }
            all.remove(id)?
        };
        if held.at.elapsed() >= CARD_TTL {
            return Some(Err("expired"));
        }
        if decision == "reject" && held.web.is_none() {
            return Some(Ok(Ok(format!(
                "La persona rechazó «{}»: no se hizo nada. No lo vuelvas a pedir salvo que ella lo diga.",
                action_label(false, &held.action)
            ))));
        }
        // Si el chat cambió de proyecto, lo mostrado ya no es lo que se haría.
        if let Some(root) = &held.root
            && self
                .chat_project(held.conversation.as_deref())
                .await
                .is_none_or(|project| &project.path != root)
        {
            return Some(Err("expired"));
        }
        if decision == "always"
            && let Some(grant) = held.grant
        {
            if self.0.db.grant_action(grant, unix_now()).await.is_err() {
                return Some(Err("storage"));
            }
            self.changed();
        }
        // Lo aprobado depende de la ejecución que lo pidió, si sigue viva.
        // Si viene de un teléfono cuelga de él: olvidarlo lo detiene.
        let cancel = owner.map_or_else(
            || {
                held.run_id
                    .as_deref()
                    .and_then(|run| self.live_token(run))
                    .unwrap_or_else(|| self.token())
            },
            CancellationToken::child_token,
        );
        if let Some(web) = held.web {
            return Some(Ok(self
                .resolve_web(id, chat, decision, &held.action, web, &cancel)
                .await));
        }
        let tracked = match self.0.db.begin_chat_card(chat, id).await {
            Ok(tracked) => tracked,
            Err(_) => return Some(Err("storage")),
        };
        let (result, _) = self
            .execute(
                held.action,
                &held.caller,
                held.run_id.as_deref(),
                held.conversation.as_deref(),
                &cancel,
            )
            .await;
        if tracked && result.is_ok() {
            self.confirm_answer_effect(Some(id.to_owned())).await;
        }
        let short = |text: String| clip(&text, MAX_HOST_RESULT_CHARS);
        Some(Ok(result.map(short).map_err(short)))
    }
}
