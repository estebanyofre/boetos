//! Catálogo, propuestas y ejecución de workflows solicitados por el agente.

use super::mcp::param_names;
use super::*;

/// Lee una definición de workflow desde el JSON que escribió el modelo.
fn parse_workflow(value: &Value) -> Result<Workflow, String> {
    serde_json::from_value(value.clone()).map_err(|error| {
        format!("{error} (revisá el JSON: falta el esquema boetos.workflow/v1 o alguna clave)")
    })
}

/// Etiqueta breve de un riesgo, en lenguaje llano.
/// Los permisos que un componente exige, con el nombre que llevan en la definición.
fn needs_label(needs: &[PermissionNeed]) -> String {
    if needs.is_empty() {
        return "ninguno".into();
    }
    needs
        .iter()
        .map(|need| match need {
            PermissionNeed::Llm => "permissions.llm.max_tokens_per_run",
            PermissionNeed::Fs => "permissions.fs",
            PermissionNeed::Net => "permissions.net",
            PermissionNeed::Mcp => "permissions.mcp",
            PermissionNeed::McpResources => "permissions.mcp_resources",
            PermissionNeed::ClipboardRead => "permissions.clipboard.read",
            PermissionNeed::ClipboardWrite => "permissions.clipboard.write",
            PermissionNeed::Apps => "permissions.apps",
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn risk_label(risk: Risk) -> &'static str {
    match risk {
        Risk::Read => "solo lee",
        Risk::Notify => "solo avisa",
        Risk::LocalWrite => "escribe en el equipo",
        Risk::External => "envía datos fuera",
        Risk::Destructive => "puede borrar",
    }
}

impl DesktopHost {
    /// Cambio propuesto y sin decidir sobre un workflow en uso, si parte de su versión `current`.
    /// Con varios, el último.
    pub(crate) fn proposed(&self, workflow: &str, current: u32) -> Option<Workflow> {
        let map = self.pending.lock().ok()?;
        map.values()
            .filter(|entry| entry.at.elapsed() < CARD_TTL)
            .filter_map(|entry| match &entry.pending {
                Pending::Workflow {
                    id,
                    version,
                    change: Some(change),
                } if id == workflow && *version == current => Some((entry.at, change)),
                _ => None,
            })
            .max_by_key(|(at, _)| *at)
            .map(|(_, change)| (**change).clone())
    }

    /// El motor de workflows, ya registrado por el shell.
    pub(super) fn engine(&self) -> Result<boetos_workflows::Engine, String> {
        Ok(self
            .app
            .state::<crate::workflow_ipc::WorkflowService>()
            .engine())
    }

    /// El planificador de workflows, ya registrado por el shell.
    fn workflow_scheduler(&self) -> Scheduler {
        self.app
            .state::<crate::workflow_ipc::WorkflowService>()
            .scheduler()
    }

    /// Valida una definición, incluidos los sub-workflows que referencia.
    async fn validate_full(&self, def: &Workflow) -> Vec<boetos_workflows::Issue> {
        let mut issues = validate(def, &Catalog::builtin());
        issues.extend(validate_sub_workflows(
            def,
            &workflow_grants::sub_workflows(&self.db, def).await,
        ));
        issues
    }

    /// Busca plantillas por palabras simples (sin tildes, en minúsculas).
    fn find_templates(&self, query: &str, limit: usize) -> String {
        fn fold(text: &str) -> String {
            text.chars()
                .map(|c| match c {
                    'á' | 'à' | 'ä' => 'a',
                    'é' | 'è' | 'ë' => 'e',
                    'í' | 'ì' | 'ï' => 'i',
                    'ó' | 'ò' | 'ö' => 'o',
                    'ú' | 'ù' | 'ü' => 'u',
                    'ñ' => 'n',
                    other => other.to_ascii_lowercase(),
                })
                .collect()
        }
        let words: Vec<String> = fold(query).split_whitespace().map(str::to_owned).collect();
        let mut lines = Vec::new();
        for template in templates() {
            let haystack = fold(&format!(
                "{} {} {}",
                template.id, template.name, template.description
            ));
            if words.iter().all(|word| haystack.contains(word.as_str())) {
                let definition = serde_json::to_string(&template).unwrap_or_default();
                lines.push(format!(
                    "Plantilla «{}» ({})\n{}",
                    template.name,
                    clip(&template.description, 200),
                    definition,
                ));
                if lines.len() >= limit {
                    break;
                }
            }
        }
        if lines.is_empty() {
            "No hay una plantilla para eso. Las que hay: aviso cuando cambia un valor, resumen diario a las 9. Pedilas con find_components {\"category\":\"template\"} sin consulta.".into()
        } else {
            lines.join("\n\n")
        }
    }

    /// Aprueba y activa un workflow si sigue en `version`, guardando antes `change` si lo hay.
    /// Le permite usar sus herramientas MCP solo a él.
    pub(super) async fn approve_workflow(
        &self,
        id: &str,
        version: u32,
        change: Option<Workflow>,
    ) -> Result<(), String> {
        let record = self
            .db
            .get(id)
            .await
            .map_err(|error| format!("No pude leer el workflow: {error}"))?
            .ok_or_else(|| "El workflow ya no existe.".to_owned())?;
        if record.summary.current_version != version {
            return Err(format!(
                "El workflow cambió desde la propuesta (ahora va por la versión {}): pedí una propuesta nueva.",
                record.summary.current_version,
            ));
        }
        let all =
            workflow_grants::whole(&self.db, change.as_ref().unwrap_or(&record.definition)).await;
        let grants = workflow_grants::check(&self.db, &self.gateway, &all).await?;
        if !grants.unavailable.is_empty() {
            return Err(workflow_grants::unavailable_message(&grants.unavailable));
        }
        if let Some(definition) = change {
            self.save_workflow(definition).await?;
        }
        workflow_grants::grant(&self.db, id, grants).await?;
        self.workflow_scheduler()
            .set_status(id, WorkflowStatus::Active, unix_now())
            .await
            .map(|_| ())
            .map_err(|error| format!("No pude activarlo: {error}"))
    }

    /// Guarda una versión escrita por el agente, invalida sus carpetas y devuelve su número
    /// o el error de almacenamiento para el agente.
    async fn save_workflow(&self, definition: Workflow) -> Result<u32, String> {
        let saved = self
            .db
            .save(SaveWorkflow {
                definition,
                author: WorkflowOrigin::Agent,
                now: unix_now(),
            })
            .await
            .map_err(|error| format!("No pude guardar el workflow: {error}"))?;
        crate::workflow_ipc::definition_changed(&self.app, &saved.summary.id);
        Ok(saved.summary.current_version)
    }

    pub(super) async fn find_components(
        &self,
        query: &str,
        category: Option<&str>,
        limit: u32,
    ) -> String {
        let limit = if limit == 0 { 8 } else { limit.clamp(1, 20) } as usize;
        if category == Some("template") {
            return self.find_templates(query, limit);
        }
        let catalog = Catalog::builtin();
        let hits = if query.trim().is_empty() {
            // Sin consulta: el núcleo de siempre visible, nada más.
            catalog
                .core()
                .iter()
                .map(|spec| spec.summary())
                .take(limit)
                .collect::<Vec<_>>()
        } else {
            let wanted = category.and_then(boetos_workflows::Category::parse);
            search(&catalog, query, wanted, limit)
        };
        if hits.is_empty() {
            return "Nada coincide con eso. Probá otras palabras («avisar», «horario», «si se cumple»), o pedí el núcleo con find_components sin consulta.".into();
        }
        let mut lines: Vec<String> = hits
            .iter()
            .map(|hit| {
                let line = format!(
                    "{}@{} - {}: {} (riesgo: {})",
                    hit.type_id,
                    hit.version,
                    hit.title,
                    clip(&hit.description, 160),
                    risk_label(hit.risk),
                );
                match describe(&catalog, &hit.type_id) {
                    Some(spec) => format!(
                        "{line}\n  Permisos: {} · Parámetros: {} · Ejemplo: {}",
                        needs_label(&spec.needs),
                        param_names(&spec.params_schema),
                        clip(
                            &spec
                                .examples
                                .first()
                                .map_or_else(|| "{}".into(), ToString::to_string),
                            200,
                        ),
                    ),
                    None => line,
                }
            })
            .collect();
        lines.push("Pedí describe_component {\"type\"} para la ficha completa de uno.".into());
        lines.join("\n")
    }

    pub(super) async fn describe_component(&self, type_id: &str) -> String {
        let catalog = Catalog::builtin();
        let Some(spec) = describe(&catalog, type_id) else {
            return format!(
                "No existe el componente «{type_id}». Buscá con find_components; el núcleo es: {}.",
                catalog
                    .core()
                    .iter()
                    .map(|spec| spec.type_id.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        };
        format!(
            "{}@{} — {}\n{}\nRiesgo: {} · Puertos de salida: {}\nPermisos: {}\nParámetros: {}\nSalida: {}\nEjemplo: {}",
            spec.type_id,
            spec.version,
            spec.title,
            clip(&spec.description, 400),
            risk_label(spec.risk),
            spec.output_ports(&Value::Null).join(", "),
            needs_label(&spec.needs),
            clip(&spec.params_schema.to_string(), 1400),
            clip(&spec.outputs_schema.to_string(), 700),
            clip(
                &spec
                    .examples
                    .first()
                    .map_or_else(|| "null".into(), |example| example.to_string()),
                700,
            ),
        )
    }

    pub(super) async fn validate_workflow(&self, definition: Value) -> String {
        let def = match parse_workflow(&definition) {
            Ok(def) => def,
            Err(error) => return format!("La definición no se puede leer: {error}"),
        };
        let issues = self.validate_full(&def).await;
        if issues.is_empty() {
            format!(
                "La definición de «{}» es válida ({} nodos, riesgo máximo {}).",
                def.id,
                def.nodes.len(),
                risk_label(max_risk(&def, &Catalog::builtin())),
            )
        } else {
            let mut lines = vec![format!("La definición tiene {} problema(s):", issues.len())];
            for issue in issues.iter().take(20) {
                lines.push(format!(
                    "- {} ({}): {}",
                    issue.path, issue.code, issue.message
                ));
            }
            if issues.len() > 20 {
                lines.push(format!("… y {} más.", issues.len() - 20));
            }
            lines.join("\n")
        }
    }

    pub(super) async fn dry_run_workflow(
        &self,
        id: Option<String>,
        definition: Option<Value>,
        inputs: Option<Value>,
        mocks: BTreeMap<String, Value>,
        cancel: &CancellationToken,
    ) -> String {
        let mut temporary = None;
        let id = match (id, definition) {
            (Some(id), _) => id,
            (None, Some(value)) => {
                let def = match parse_workflow(&value) {
                    Ok(def) => def,
                    Err(error) => return format!("La definición no se puede leer: {error}"),
                };
                let issues = self.validate_full(&def).await;
                if !issues.is_empty() {
                    return format!(
                        "No lo ensayé porque no es válido. Corregí:\n{}",
                        issues
                            .iter()
                            .take(10)
                            .map(|issue| format!(
                                "- {} ({}): {}",
                                issue.path, issue.code, issue.message
                            ))
                            .collect::<Vec<_>>()
                            .join("\n")
                    );
                }
                // Guardar sobre un workflow ya aprobado lo devolvería a borrador:
                // en ese caso se ensaya una copia que después se borra.
                let mut draft = def.clone();
                if self
                    .db
                    .get(&def.id)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|record| record.summary.status != WorkflowStatus::Draft)
                {
                    draft.id = format!("ensayo_{}", uuid::Uuid::new_v4().simple());
                    temporary = Some(draft.id.clone());
                }
                match self
                    .db
                    .save(SaveWorkflow {
                        definition: draft.clone(),
                        author: WorkflowOrigin::Agent,
                        now: unix_now(),
                    })
                    .await
                {
                    Ok(_) => draft.id,
                    Err(error) => return format!("No pude guardar el borrador: {error}"),
                }
            }
            (None, None) => {
                return "Falta \"id\" (guardado) o \"definition\" (en el pedido).".into();
            }
        };
        let Some(record) = self.db.get(&id).await.ok().flatten() else {
            return format!("No existe el workflow «{id}».");
        };
        let engine = match self.engine() {
            Ok(engine) => engine,
            Err(error) => return error,
        };
        let run = engine
            .run_to_end(StartRequest {
                workflow_id: id.clone(),
                inputs: inputs.unwrap_or(Value::Null),
                dry_run: true,
                pinned: mocks,
                cancel: cancel.clone(),
                ..Default::default()
            })
            .await;
        let steps = match &run {
            Ok(run) => self.db.steps(&run.id).await.unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        if let Some(copy) = &temporary {
            let _ = self.db.delete(copy).await;
        }
        let run = match run {
            Ok(run) => run,
            Err(error) => return format!("El ensayo no arrancó: {error}"),
        };
        let mut lines = vec![format!(
            "Ensayo en seco de «{id}» (versión {}): terminó {}. No tuvo ningún efecto.",
            record.summary.current_version,
            run.state.as_str(),
        )];
        for step in &steps {
            let detail = step
                .note
                .clone()
                .or_else(|| step.error.clone())
                .unwrap_or_else(|| clip(&step.output.to_string(), 200));
            lines.push(format!(
                "- {} ({}) [{}]: {}",
                step.path,
                step.node_type,
                step.state.as_str(),
                clip(&detail, 200),
            ));
        }
        lines.join("\n")
    }

    pub(super) async fn propose_workflow(
        &self,
        profile: &str,
        definition: Value,
        summary: &str,
        level: ApprovalLevel,
    ) -> Result<Outcome, String> {
        let def = parse_workflow(&definition)?;
        let issues = self.validate_full(&def).await;
        if !issues.is_empty() {
            let list = issues
                .iter()
                .take(10)
                .map(|issue| format!("{} ({}): {}", issue.path, issue.code, issue.message))
                .collect::<Vec<_>>()
                .join("\n");
            return Err(format!(
                "La definición no es válida; corregila y proponela de nuevo:\n{list}"
            ));
        }
        // Un workflow corre con las herramientas de siempre: un agente con otro perfil solo puede
        // proponer los que no salen de las suyas.
        if profile != AGENT_PROFILE_ID {
            let outside = workflow_grants::outside(&self.db, &self.gateway, &def, profile).await?;
            if !outside.is_empty() {
                return Err(format!(
                    "Tu perfil no incluye esto, así que no podés ponerlo en un workflow: {}.",
                    outside.join(", ")
                ));
            }
        }
        let all = workflow_grants::whole(&self.db, &def).await;
        let grants = workflow_grants::check(&self.db, &self.gateway, &all).await?;
        if !grants.unavailable.is_empty() {
            return Err(workflow_grants::unavailable_message(&grants.unavailable));
        }
        let catalog = Catalog::builtin();
        let risk = max_risk(&all, &catalog);
        if allows(level) {
            let version = self.save_workflow(def.clone()).await?;
            self.approve_workflow(&def.id, version, None).await?;
            return Ok(Outcome::Done(format!(
                "Workflow «{}» guardado y activo (versión {version}; riesgo: {}).",
                def.name,
                risk_label(risk),
            )));
        }
        let previous = self.db.get(&def.id).await.ok().flatten();
        let mut earlier = Vec::new();
        if let Some(record) = previous.as_ref() {
            for info in self
                .db
                .versions(&record.summary.id)
                .await
                .map_err(|error| format!("No pude leer las versiones: {error}"))?
            {
                earlier.extend(
                    self.db
                        .get_version(&record.summary.id, info.version)
                        .await
                        .map_err(|error| format!("No pude leer las versiones: {error}"))?,
                );
            }
        }
        let widens = widens_any(&earlier, &def);
        // Guardar una versión devuelve el workflow a borrador: si ya corre, el cambio espera en la
        // tarjeta y la versión actual sigue funcionando hasta que la persona lo apruebe.
        let running = previous
            .as_ref()
            .filter(|record| record.summary.status != WorkflowStatus::Draft)
            .map(|record| record.summary.current_version);
        let (version, change) = match running {
            Some(version) => (version, Some(Box::new(def.clone()))),
            None => (self.save_workflow(def.clone()).await?, None),
        };
        let en = english();
        let card = cards::workflow(
            en,
            &cards::WorkflowCard {
                id: &def.id,
                name: &def.name,
                summary,
                text: &summarize(&all, &catalog, en),
                risk,
                widens: widens && previous.is_some(),
                tools: &grants.missing,
                running,
            },
        );
        let outcome = self.proposal(
            Pending::Workflow {
                id: def.id.clone(),
                version,
                change,
            },
            card,
            Vec::new(),
            None,
            &["apply", "reject"],
        );
        // Si su ventana está abierta, ofrece ver el cambio.
        crate::workflow_ipc::changed(&self.app);
        Ok(outcome)
    }

    pub(super) async fn list_workflows(&self) -> String {
        match self.db.list().await {
            Ok(workflows) if workflows.is_empty() => {
                "No hay workflows guardados. Creá uno con propose_workflow (buscá componentes con find_components).".into()
            }
            Ok(workflows) => workflows
                .iter()
                .map(|w| {
                    format!(
                        "{} [{}] {} (versión {})",
                        w.id,
                        w.status.as_str(),
                        w.name,
                        w.current_version,
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Err(error) => format!("No pude listar los workflows: {error}"),
        }
    }

    pub(super) async fn run_workflow(
        &self,
        id: &str,
        inputs: Option<Value>,
        cancel: &CancellationToken,
    ) -> Result<String, String> {
        let Some(record) = self.db.get(id).await.ok().flatten() else {
            return Err(format!("No existe el workflow «{id}»."));
        };
        if record.summary.status != WorkflowStatus::Active {
            return Err(format!(
                "«{id}» está en {}, no activo: solo puedo ejecutar workflows activos. La persona puede activarlo desde la ventana de workflows.",
                record.summary.status.as_str(),
            ));
        }
        let engine = self.engine()?;
        match engine
            .run_until_blocked(StartRequest {
                workflow_id: id.to_owned(),
                inputs: inputs.unwrap_or(Value::Null),
                trigger: json!({"kind": "agent"}),
                cancel: cancel.clone(),
                ..Default::default()
            })
            .await
        {
            Ok(run) => {
                let detail = run.error.clone().unwrap_or_else(|| match &run.output {
                    Value::Null => "sin salida".to_owned(),
                    Value::String(text) => clip(text, 500),
                    other => clip(&other.to_string(), 500),
                });
                if run.state == boetos_workflows::engine::RunState::WaitingForHuman {
                    return Ok(format!(
                        "Workflow «{id}» está esperando una respuesta de la persona en la ventana de workflows; va a seguir solo cuando responda."
                    ));
                }
                let text = format!(
                    "Workflow «{id}» terminó {} en {} ms ({} tokens). {detail}",
                    run.state.as_str(),
                    run.duration_ms,
                    run.tokens,
                );
                if run.state == boetos_workflows::engine::RunState::Completed {
                    Ok(text)
                } else {
                    Err(text)
                }
            }
            Err(error) => Err(format!("El workflow no arrancó: {error}")),
        }
    }

    pub(super) async fn workflow_runs(&self, id: &str, limit: u32) -> String {
        let limit = if limit == 0 { 5 } else { limit.clamp(1, 20) };
        match self.db.list_runs(id, limit).await {
            Ok(runs) if runs.is_empty() => format!("«{id}» todavía no corrió."),
            Ok(runs) => runs
                .iter()
                .map(|run| {
                    let detail = run.error.clone().unwrap_or_else(|| "ok".to_owned());
                    format!(
                        "{} [{}] por {} · {} ms · {} tokens · {}",
                        run.id,
                        run.state.as_str(),
                        run.trigger_kind,
                        run.duration_ms,
                        run.tokens,
                        clip(&detail, 160),
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Err(error) => format!("No pude leer el historial: {error}"),
        }
    }

    pub(super) async fn pause_workflow(&self, id: &str) -> Result<String, String> {
        let Some(record) = self.db.get(id).await.ok().flatten() else {
            return Err(format!("No existe el workflow «{id}»."));
        };
        if !matches!(
            record.summary.status,
            WorkflowStatus::Active | WorkflowStatus::Approved
        ) {
            return Err(format!(
                "«{id}» está en {}: no hay nada que pausar (pausar vale para los activos).",
                record.summary.status.as_str(),
            ));
        }
        match self
            .workflow_scheduler()
            .set_status(id, WorkflowStatus::Paused, unix_now())
            .await
        {
            Ok(_) => Ok(format!("«{id}» quedó pausado: ya no se dispara solo.")),
            Err(error) => Err(format!("No pude pausarlo: {error}")),
        }
    }
}
