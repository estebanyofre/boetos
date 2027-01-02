//! Lectura y cambios de ajustes solicitados por el agente.

use super::mcp::authority;
use super::*;

/// Pestañas de Ajustes que el agente puede pedir abrir.
const TABS: &[&str] = &[
    "system", "voice", "provider", "web", "agents", "memory", "projects", "triggers", "skills",
    "mcp", "avatar", "review", "profiles",
];

/// Permiso «siempre» de cambiar un ajuste.
pub(super) fn setting_grant(id: &str) -> ActionGrant {
    ActionGrant {
        key: format!("change_setting:{id}"),
        label: cards::grant_setting(english(), settings_registry::spec(id), id),
    }
}

impl DesktopHost {
    fn theme_ids(&self) -> Vec<String> {
        self.app
            .try_state::<ThemeService>()
            .map(|s| s.ids())
            .unwrap_or_default()
    }

    fn choices(&self, id: &str) -> Vec<String> {
        if id == "theme.default" {
            self.theme_ids()
        } else {
            Vec::new()
        }
    }

    /// Valor vigente de un ajuste del registro. `Err` si el servicio que lo guarda falla.
    pub(super) async fn read(&self, id: &str) -> Result<Value, String> {
        let storage = |_| "No pude leer el ajuste.".to_owned();
        Ok(match id {
            "language" => {
                let language = self.db.load().await.map_err(storage)?.language;
                json!(if language.split('-').next() == Some("en") {
                    "en"
                } else {
                    "es"
                })
            }
            "theme.default" => self
                .app
                .try_state::<ThemeService>()
                .and_then(|s| s.default_id())
                .map_or(Value::Null, Value::String),
            "voice.speak_replies" => json!(
                self.app
                    .try_state::<VoiceService>()
                    .is_some_and(|v| v.speak_replies())
            ),
            "chat.kind" | "chat.model" | "chat.base_url" => {
                let config = self
                    .app
                    .state::<ChatService>()
                    .current_config()
                    .await
                    .map_err(|_| "No pude leer el ajuste.".to_owned())?;
                match config {
                    None => Value::Null,
                    Some(config) => match id {
                        "chat.kind" => serde_json::to_value(config.kind).unwrap_or(Value::Null),
                        "chat.model" => json!(config.model),
                        _ => json!(config.base_url),
                    },
                }
            }
            "autostart" => json!(
                self.app
                    .autolaunch()
                    .is_enabled()
                    .map_err(|_| "No pude consultar el inicio automático.".to_owned())?
            ),
            key if ui_settings::KEYS.contains(&key) => self
                .app
                .state::<UiSettings>()
                .get(key)
                .or_else(|| settings_registry::default_value(key))
                .unwrap_or(Value::Null),
            _ => return Err(format!("No existe el ajuste «{id}».")),
        })
    }

    /// Aplica un valor ya validado y avisa al panel para que lo refleje.
    pub(super) async fn apply(&self, id: &str, value: &Value) -> Result<(), String> {
        let msg = format!("No pude aplicar «{id}».");
        match id {
            "language" => {
                self.db
                    .update(&PreferencesPatch {
                        language: value.as_str().map(str::to_owned),
                        ..PreferencesPatch::default()
                    })
                    .await
                    .map_err(|_| msg.clone())?;
                language_changed(&self.app).await;
            }
            "theme.default" => self
                .app
                .state::<ThemeService>()
                .set_default(&self.app, value.as_str().unwrap_or_default())
                .map_err(|_| msg.clone())?,
            "voice.speak_replies" => self
                .app
                .state::<VoiceService>()
                .set_speak_replies(value.as_bool().unwrap_or(false))
                .map_err(|_| msg.clone())?,
            "chat.kind" => {
                let kind = serde_json::from_value(value.clone()).map_err(|_| msg.clone())?;
                self.app
                    .state::<ChatService>()
                    .patch_config(Some(kind), None, None)
                    .await
                    .map_err(|code| {
                        if code == "not_configured" {
                            "Todavía no hay un proveedor del chat configurado; la persona debe elegirlo en Ajustes → Proveedor.".to_owned()
                        } else {
                            msg.clone()
                        }
                    })?;
            }
            "chat.model" | "chat.base_url" => {
                let text = value.as_str().unwrap_or_default().to_owned();
                let (base_url, model) = if id == "chat.model" {
                    (None, Some(text))
                } else {
                    (Some(text.trim_end_matches('/').to_owned()), None)
                };
                self.app
                    .state::<ChatService>()
                    .patch_config(None, base_url, model)
                    .await
                    .map_err(|code| {
                        if code == "not_configured" {
                            "Todavía no hay un proveedor del chat configurado; la persona debe elegirlo en Ajustes → Proveedor.".to_owned()
                        } else {
                            msg.clone()
                        }
                    })?;
            }
            "autostart" => {
                let launcher = self.app.autolaunch();
                let result = if value.as_bool().unwrap_or(false) {
                    launcher.enable()
                } else {
                    launcher.disable()
                };
                result.map_err(|_| msg.clone())?;
            }
            key if ui_settings::KEYS.contains(&key) => {
                self.app.state::<UiSettings>().set(key, value)?;
            }
            _ => return Err(format!("No existe el ajuste «{id}».")),
        }
        self.emit(AGENT_SETTING_EVENT, json!({ "id": id, "value": value }));
        Ok(())
    }

    /// Lo que hay que contar tras cambiar el proveedor si la clave guardada es de otro destino.
    async fn key_note(&self, id: &str) -> &'static str {
        if matches!(id, "chat.kind" | "chat.base_url")
            && self.app.state::<ChatService>().key_withheld().await
        {
            " La clave guardada es de otro destino y no se envía a este: si hace falta una, la persona la escribe en Ajustes → Proveedor."
        } else {
            ""
        }
    }

    pub(super) async fn get_settings(&self, ids: &[String]) -> String {
        let wanted: Vec<&str> = if ids.is_empty() {
            settings_registry::SPECS.iter().map(|s| s.id).collect()
        } else {
            ids.iter().map(String::as_str).collect()
        };
        let mut lines = Vec::new();
        for id in wanted {
            if let Some(why) = settings_registry::refusal(id) {
                lines.push(format!("{id}: {why}"));
                continue;
            }
            let Some(spec) = settings_registry::spec(id) else {
                lines.push(format!("{id}: no existe."));
                continue;
            };
            let value = self.read(id).await;
            lines.push(format!(
                "{id} = {} — {} (admite: {}{})",
                value.map_or_else(|e| format!("({e})"), |v| settings_registry::display(&v)),
                spec.description,
                settings_registry::allowed(spec, &self.choices(id)),
                if spec.sensitivity == Sensitivity::Confirm {
                    "; delicado"
                } else {
                    ""
                }
            ));
        }
        lines.join("\n")
    }

    pub(super) async fn change_setting(
        &self,
        id: &str,
        value: Value,
        level: ApprovalLevel,
    ) -> Result<Outcome, String> {
        if let Some(why) = settings_registry::refusal(id) {
            return Err(why.into());
        }
        let spec = settings_registry::spec(id).ok_or_else(|| {
            format!("No existe el ajuste «{id}»; usá get_settings para ver la lista.")
        })?;
        let value = settings_registry::normalize(spec, &value, &self.choices(id))?;
        if id == "chat.base_url" && !value.as_str().unwrap_or_default().is_empty() {
            let url = value.as_str().unwrap_or_default();
            if !is_remote_url(url) {
                return Err("La URL debe ser https (o http hacia 127.0.0.1 o [::1]), sin usuario, consulta ni fragmento.".into());
            }
        }
        let before = self.read(id).await?;
        if before == value {
            return Ok(Outcome::Done(format!(
                "«{id}» ya vale {}; no cambió nada.",
                settings_registry::display(&value)
            )));
        }
        let grant = setting_grant(id);
        let granted = self
            .db
            .action_granted(grant.key)
            .await
            .map_err(|_| "Error de almacenamiento.".to_owned())?;
        let verdict = approval_for(level, Effect::Write, granted);
        match verdict {
            Verdict::Allow => {
                self.apply(id, &value).await?;
                let change = format!("ch-{}", Uuid::new_v4().simple());
                {
                    let mut undo = self.undo.lock().expect("deshacer");
                    undo.push((change.clone(), id.to_owned(), before.clone()));
                    if undo.len() > MAX_UNDO {
                        undo.remove(0);
                    }
                }
                // Se lee después de aplicar: si cambió el idioma, el aviso ya sale en el nuevo.
                let en = english();
                let block = ChangeBlock {
                    id: change,
                    title: cards::setting_name(en, spec).to_owned(),
                    from: cards::setting_value(en, &before),
                    to: cards::setting_value(en, &value),
                };
                Ok(Outcome::Block {
                    text: format!(
                        "Listo: «{id}» pasó de {} a {}; la persona puede deshacerlo desde el aviso.{}",
                        settings_registry::display(&before),
                        settings_registry::display(&value),
                        self.key_note(id).await
                    ),
                    fence: change_fence(&block),
                    cuts: false,
                })
            }
            Verdict::Ask { can_remember } => {
                // Las conversaciones viajan al destino nuevo: se decide cada vez.
                let can_remember = can_remember && id != "chat.base_url";
                let destination =
                    (id == "chat.base_url").then(|| authority(value.as_str().unwrap_or_default()));
                let card = cards::setting(english(), spec, &before, &value, destination.as_deref());
                Ok(self.proposal(
                    Pending::Setting {
                        id: id.to_owned(),
                        value,
                    },
                    card,
                    Vec::new(),
                    None,
                    permission_buttons(can_remember),
                ))
            }
        }
    }

    pub(super) fn open_settings(&self, tab: &str) -> String {
        if !TABS.contains(&tab) {
            return format!(
                "No existe la pestaña «{tab}». Opciones: {}.",
                TABS.join(", ")
            );
        }
        self.emit(AGENT_OPEN_SETTINGS_EVENT, json!({ "tab": tab }));
        format!("Abrí la pestaña «{tab}» de Ajustes para la persona.")
    }
}
