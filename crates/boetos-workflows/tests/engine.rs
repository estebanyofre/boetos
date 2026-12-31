//! Motor de ejecución: recorrido, ramas, bucles, errores, permisos y límites.
//! Todo con almacenes en memoria y un host falso; el tiempo va pausado.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use boetos_workflows::{
    Catalog, Engine, EngineError, EngineLimits, SaveWorkflow, StartOutcome, StartRequest,
    WorkflowOrigin, WorkflowStatus, WorkflowStore,
    engine::{
        HttpReply, HttpRequest, LlmFailure, LlmReply, LlmRequest, McpReply, MemoryRunStore,
        NodeHost, RunRecord, RunState, RunStore, StepState,
    },
};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, mpsc};

#[derive(Default)]
struct FakeHost {
    notified: Mutex<Vec<(String, String)>>,
    /// Título → cuántas veces más debe fallar.
    failures: Mutex<std::collections::HashMap<String, u32>>,
    llm_tokens: Mutex<u64>,
    llm_gate: Mutex<Option<Arc<ModelGate>>>,
    /// Vía sin tope de salida, respuesta sin datos de consumo y salida que informa.
    llm_uncapped: Mutex<bool>,
    llm_silent: Mutex<bool>,
    llm_output: Mutex<Option<u64>>,
    /// Lo que respondió el servidor MCP de prueba, en orden de llamada.
    mcp_calls: Mutex<Vec<(String, String, bool)>>,
    mcp_text: Mutex<String>,
    http_calls: Mutex<Vec<String>>,
    /// Lo copiado y lo abierto, en orden.
    desktop: Mutex<Vec<String>>,
}

struct ModelGate {
    entered: mpsc::UnboundedSender<(String, u32)>,
    release: Semaphore,
}

impl FakeHost {
    fn titles(&self) -> Vec<String> {
        self.notified
            .lock()
            .unwrap()
            .iter()
            .map(|(_, t)| t.clone())
            .collect()
    }

    fn fail_times(&self, title: &str, times: u32) {
        self.failures.lock().unwrap().insert(title.into(), times);
    }

    /// Makes model calls wait until the test explicitly lets them finish.
    fn gate_model(&self) -> (Arc<ModelGate>, mpsc::UnboundedReceiver<(String, u32)>) {
        let (entered, calls) = mpsc::unbounded_channel();
        let gate = Arc::new(ModelGate {
            entered,
            release: Semaphore::new(0),
        });
        *self.llm_gate.lock().unwrap() = Some(Arc::clone(&gate));
        (gate, calls)
    }
}

#[async_trait]
impl NodeHost for FakeHost {
    async fn notify(&self, key: &str, title: &str, _body: &str) -> Result<(), String> {
        if title == "efecto pendiente" {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        let mut failures = self.failures.lock().unwrap();
        if let Some(left) = failures.get_mut(title)
            && *left > 0
        {
            *left -= 1;
            return Err("el sistema rechazó el aviso".into());
        }
        self.notified
            .lock()
            .unwrap()
            .push((key.into(), title.into()));
        Ok(())
    }

    async fn speak(&self, _key: &str, _text: &str) -> Result<(), String> {
        Ok(())
    }

    async fn show_in_panel(&self, _key: &str, _title: &str, _body: &str) -> Result<(), String> {
        Ok(())
    }

    fn llm_input_bound(&self, _request: &LlmRequest) -> u64 {
        *self.llm_tokens.lock().unwrap()
    }

    async fn llm_caps_output(&self) -> bool {
        !*self.llm_uncapped.lock().unwrap()
    }

    async fn llm(&self, _key: &str, request: LlmRequest) -> Result<LlmReply, LlmFailure> {
        let gate = self.llm_gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.entered
                .send((request.prompt.clone(), request.max_tokens.unwrap()))
                .unwrap();
            gate.release.acquire().await.unwrap().forget();
        }
        match request.prompt.as_str() {
            "not sent" => return Err(LlmFailure::NotSent("bad configuration".into())),
            "network error" => return Err(LlmFailure::UnknownUsage("lost response".into())),
            _ => {}
        }
        Ok(LlmReply {
            text: "hola".into(),
            usage: (!*self.llm_silent.lock().unwrap()).then(|| {
                (
                    *self.llm_tokens.lock().unwrap(),
                    self.llm_output
                        .lock()
                        .unwrap()
                        .unwrap_or(u64::from(request.max_tokens.unwrap().min(1))),
                )
            }),
        })
    }

    async fn mcp_read_resource(
        &self,
        _key: &str,
        server: &str,
        uri: &str,
    ) -> Result<McpReply, String> {
        self.desktop
            .lock()
            .unwrap()
            .push(format!("leer {server} {uri}"));
        Ok(McpReply {
            text: "contenido".into(),
            is_error: false,
        })
    }

    async fn clipboard_read(&self, _key: &str) -> Result<String, String> {
        Ok("copiado".into())
    }

    async fn clipboard_write(&self, _key: &str, text: &str) -> Result<(), String> {
        self.desktop.lock().unwrap().push(format!("copiar {text}"));
        Ok(())
    }

    async fn open_url(&self, _key: &str, url: &str) -> Result<(), String> {
        self.desktop.lock().unwrap().push(format!("url {url}"));
        Ok(())
    }

    async fn open_app(&self, _key: &str, path: &str) -> Result<(), String> {
        self.desktop.lock().unwrap().push(format!("app {path}"));
        Ok(())
    }

    async fn mcp_call(
        &self,
        _key: &str,
        server: &str,
        tool: &str,
        _arguments: Value,
        read_only: bool,
    ) -> Result<McpReply, String> {
        self.mcp_calls
            .lock()
            .unwrap()
            .push((server.into(), tool.into(), read_only));
        Ok(McpReply {
            text: self.mcp_text.lock().unwrap().clone(),
            is_error: false,
        })
    }

    async fn http(&self, _key: &str, request: HttpRequest) -> Result<HttpReply, String> {
        self.http_calls.lock().unwrap().push(request.url);
        Ok(HttpReply {
            status: 200,
            body: "<rss><channel><item><title>Uno &amp; dos</title><link>https://a.com/1</link></item></channel></rss>".into(),
            truncated: false,
        })
    }
}

struct Harness {
    engine: Engine,
    runs: Arc<MemoryRunStore>,
    workflows: Arc<dyn WorkflowStore>,
    host: Arc<FakeHost>,
}

impl Harness {
    fn new() -> Self {
        Self::with_limits(EngineLimits::default())
    }

    fn with_limits(limits: EngineLimits) -> Self {
        let runs = Arc::new(MemoryRunStore::new());
        let workflows: Arc<dyn WorkflowStore> =
            Arc::new(boetos_workflows::MemoryWorkflowStore::new());
        let host = Arc::new(FakeHost::default());
        let engine = Engine::new(
            Arc::clone(&workflows),
            Arc::clone(&runs) as Arc<dyn RunStore>,
            Arc::clone(&host) as Arc<dyn NodeHost>,
            Catalog::builtin(),
            limits,
        );
        Self {
            engine,
            runs,
            workflows,
            host,
        }
    }

    /// Guarda un workflow; con `approve` queda aprobado.
    async fn add(&self, body: Value, approve: bool) -> String {
        let mut definition = json!({
            "schema": "boetos.workflow/v1",
            "id": "prueba",
            "name": "Prueba",
            "triggers": [{"id": "t", "type": "trigger.manual", "params": {}}],
        });
        for (key, value) in body.as_object().unwrap() {
            definition[key] = value.clone();
        }
        let definition = common::parse(definition);
        let id = definition.id.clone();
        self.workflows
            .save(SaveWorkflow {
                definition,
                author: WorkflowOrigin::User,
                now: 1,
            })
            .await
            .expect("se guarda");
        if approve {
            self.workflows
                .set_status(&id, WorkflowStatus::Approved, 2)
                .await
                .unwrap();
        }
        id
    }

    async fn run(&self, id: &str) -> RunRecord {
        self.engine
            .run_to_end(StartRequest {
                workflow_id: id.into(),
                ..Default::default()
            })
            .await
            .expect("el pedido es válido")
    }

    async fn steps(&self, run: &RunRecord) -> Vec<(String, StepState)> {
        self.runs
            .steps(&run.id)
            .await
            .unwrap()
            .into_iter()
            .map(|step| (step.path, step.state))
            .collect()
    }
}

fn notify(id: &str, title: &str) -> Value {
    json!({"id": id, "type": "notify.toast", "params": {"title": title, "body": "x"}})
}

#[tokio::test]
async fn a_linear_workflow_runs_every_node_in_order_and_records_steps() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "a", "type": "const", "params": {"value": 4}},
                    {"id": "b", "type": "var.set", "params": {"name": "doble", "value": "{{ nodes.a.output * 2 }}"}},
                    notify("c", "listo")
                ],
                "edges": [{"from": "a", "to": "b"}, {"from": "b", "to": "c"}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(h.host.titles(), ["listo"]);
    let steps = h.steps(&run).await;
    assert_eq!(
        steps.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    let stored = h.runs.get_run(&run.id).await.unwrap().unwrap();
    assert_eq!(stored.state, RunState::Completed);
    assert!(stored.ended_at.is_some());
}

#[tokio::test]
async fn expressions_keep_json_types_between_nodes() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "a", "type": "const", "params": {"value": {"n": 7}}},
                    {"id": "b", "type": "var.set", "params": {"name": "x", "value": "{{ nodes.a.output.n + 1 }}"}}
                ],
                "edges": [{"from": "a", "to": "b"}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(
        run.output,
        json!(8),
        "un número sigue siendo número, no el texto «8»"
    );
}

#[tokio::test]
async fn an_if_follows_one_port_and_skips_the_other_branch() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "inputs": {"type": "object"},
                "nodes": [
                    {"id": "c", "type": "flow.if", "params": {"cond": "1 > 2"}},
                    notify("si", "verdadero"),
                    notify("no", "falso")
                ],
                "edges": [
                    {"from": "c", "to": "si", "port": "true"},
                    {"from": "c", "to": "no", "port": "false"}
                ]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(h.host.titles(), ["falso"]);
    let steps = h.steps(&run).await;
    assert!(
        steps.contains(&("si".into(), StepState::Skipped)),
        "{steps:?}"
    );
}

#[tokio::test]
async fn for_each_runs_its_body_once_per_item_with_loop_variables() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "lista", "type": "const", "params": {"value": ["a", "b", "c"]}},
                    {"id": "cada", "type": "flow.for_each", "params": {"items": "nodes.lista.output"}},
                    {"id": "dec", "type": "notify.toast", "params": {"title": "{{ loop.index }}-{{ loop.item }}", "body": "x"}},
                    notify("fin", "fin")
                ],
                "edges": [
                    {"from": "lista", "to": "cada"},
                    {"from": "cada", "to": "dec", "port": "each"},
                    {"from": "cada", "to": "fin", "port": "done"}
                ]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(h.host.titles(), ["0-a", "1-b", "2-c", "fin"]);
    let paths: Vec<String> = h.steps(&run).await.into_iter().map(|(p, _)| p).collect();
    assert!(paths.contains(&"cada[2]/dec".to_owned()), "{paths:?}");
}

#[tokio::test]
async fn a_while_that_never_ends_fails_at_its_cap_instead_of_looping_forever() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "w", "type": "flow.while", "params": {"cond": "true", "max_iterations": 3}},
                    {"id": "paso", "type": "log", "params": {"message": "vuelta {{ loop.index }}"}}
                ],
                "edges": [{"from": "w", "to": "paso", "port": "body"}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(run.error.unwrap().contains("3 iteraciones"));
}

#[tokio::test]
async fn try_catch_turns_a_failure_into_a_handled_branch() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "tr", "type": "flow.try", "params": {}},
                    {"id": "mal", "type": "json.parse", "params": {"text": "esto no es json"}},
                    {"id": "arreglo", "type": "notify.toast", "params": {"title": "capturado: {{ nodes.tr.output.error }}", "body": "x"}},
                    notify("fin", "fin")
                ],
                "edges": [
                    {"from": "tr", "to": "mal", "port": "try"},
                    {"from": "tr", "to": "arreglo", "port": "catch"},
                    {"from": "tr", "to": "fin", "port": "done"}
                ]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    let titles = h.host.titles();
    assert!(titles[0].starts_with("capturado: «mal»"), "{titles:?}");
    assert_eq!(titles[1], "fin");
}

#[tokio::test(start_paused = true)]
async fn a_failing_node_is_retried_and_every_attempt_is_recorded() {
    let h = Harness::new();
    h.host.fail_times("flaky", 2);
    let id = h
        .add(
            json!({
                "nodes": [{
                    "id": "n", "type": "notify.toast", "params": {"title": "flaky", "body": "x"},
                    "retry": {"max": 3, "backoff": "fixed", "initial": "5s"}
                }]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    let steps = h.runs.steps(&run.id).await.unwrap();
    let attempts: Vec<(u32, StepState)> = steps.iter().map(|s| (s.attempt, s.state)).collect();
    assert_eq!(
        attempts,
        [
            (1, StepState::Failed),
            (2, StepState::Failed),
            (3, StepState::Completed)
        ]
    );
    let keys: std::collections::HashSet<_> =
        steps.iter().map(|s| s.idempotency_key.clone()).collect();
    assert_eq!(keys.len(), 3, "cada intento tiene su clave de idempotencia");
}

#[tokio::test]
async fn on_error_continue_keeps_going_and_route_follows_only_error_edges() {
    let h = Harness::new();
    h.host.fail_times("roto", 99);
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "n", "type": "notify.toast", "params": {"title": "roto", "body": "x"}, "on_error": "route"},
                    notify("bien", "ok"),
                    notify("mal", "manejo")
                ],
                "edges": [
                    {"from": "n", "to": "bien"},
                    {"from": "n", "to": "mal", "when": "error"}
                ]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(h.host.titles(), ["manejo"]);
}

#[tokio::test]
async fn a_dry_run_simulates_effects_and_may_use_a_draft() {
    let h = Harness::new();
    let id = h
        .add(json!({"nodes": [notify("n", "no debe salir")]}), false)
        .await;
    let run = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id,
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert!(
        h.host.titles().is_empty(),
        "una ejecución en seco no puede notificar"
    );
    assert_eq!(h.steps(&run).await, [("n".into(), StepState::Simulated)]);
}

#[tokio::test]
async fn until_stops_the_run_right_after_that_node_and_skips_the_rest() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "a", "type": "const", "params": {"value": 4}},
                    {"id": "b", "type": "const", "params": {"value": 5}},
                    notify("c", "no debe salir")
                ],
                "edges": [{"from": "a", "to": "b"}, {"from": "b", "to": "c"}]
            }),
            false,
        )
        .await;
    let run = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id,
            dry_run: true,
            until: Some("b".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(
        run.output,
        json!(5),
        "la salida del run es la del nodo elegido"
    );
    let steps: Vec<String> = h
        .steps(&run)
        .await
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    assert_eq!(steps, ["a", "b"], "el nodo siguiente no corre");
    assert!(h.host.titles().is_empty());
}

#[tokio::test]
async fn a_pinned_output_replaces_the_node_and_feeds_the_next_one_in_a_dry_run() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "a", "type": "const", "params": {"value": 1}},
                    {"id": "b", "type": "var.set", "params": {"name": "x", "value": "{{ nodes.a.output.n }}"}}
                ],
                "edges": [{"from": "a", "to": "b"}]
            }),
            false,
        )
        .await;
    let run = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id,
            dry_run: true,
            pinned: [("a".to_owned(), json!({"n": 42}))].into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    let stored = h.runs.steps(&run.id).await.unwrap();
    let a = stored.iter().find(|step| step.node_id == "a").unwrap();
    assert_eq!(a.output, json!({"n": 42}));
    assert_eq!(a.state, StepState::Simulated);
    assert_eq!(a.note.as_deref(), Some("salida fijada"));
}
#[tokio::test]
async fn a_real_run_of_a_draft_is_refused() {
    let h = Harness::new();
    let id = h.add(json!({"nodes": [notify("n", "x")]}), false).await;
    let error = h
        .engine
        .start(StartRequest {
            workflow_id: id,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::NotApproved), "{error}");
    assert!(h.host.titles().is_empty());
}

#[tokio::test]
async fn invalid_inputs_are_rejected_before_anything_runs() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "inputs": {"type": "object", "required": ["carpeta"], "properties": {"carpeta": {"type": "string"}}},
                "nodes": [notify("n", "x")]
            }),
            true,
        )
        .await;
    let error = h
        .engine
        .start(StartRequest {
            workflow_id: id,
            inputs: json!({}),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::InvalidInputs(_)), "{error}");
}

#[tokio::test(start_paused = true)]
async fn single_concurrency_ignores_a_second_run_and_cancel_stops_the_first() {
    let h = Harness::new();
    let id = h
        .add(
            json!({"nodes": [{"id": "w", "type": "flow.wait", "params": {"duration": "1h"}}]}),
            true,
        )
        .await;
    let first = h
        .engine
        .start(StartRequest {
            workflow_id: id.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    let StartOutcome::Started { run_id } = first else {
        panic!("{first:?}")
    };
    let second = h
        .engine
        .start(StartRequest {
            workflow_id: id.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(matches!(second, StartOutcome::Ignored { .. }), "{second:?}");

    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(h.engine.cancel(&run_id).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let run = h.runs.get_run(&run_id).await.unwrap().unwrap();
    assert_eq!(run.state, RunState::Cancelled);
}

#[tokio::test(start_paused = true)]
async fn queued_runs_start_in_order_and_cancelled_waiters_never_run() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "concurrency": {"mode": "queued", "max": 2},
                "nodes": [{"id": "w", "type": "flow.wait", "params": {"duration": "5s"}}]
            }),
            true,
        )
        .await;
    let request = StartRequest {
        workflow_id: id,
        ..Default::default()
    };
    let first = h.engine.start(request.clone()).await.unwrap();
    assert!(matches!(first, StartOutcome::Started { .. }));
    let queued = h.engine.start(request.clone()).await.unwrap();
    let StartOutcome::Queued { run_id: cancelled } = queued else {
        panic!("{queued:?}")
    };
    let queued = h.engine.start(request.clone()).await.unwrap();
    let StartOutcome::Queued { run_id: last } = queued else {
        panic!("{queued:?}")
    };
    assert!(matches!(
        h.engine.start(request).await.unwrap(),
        StartOutcome::Ignored { .. }
    ));
    assert!(h.engine.cancel(&cancelled).await);
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(
        h.runs.get_run(&last).await.unwrap().unwrap().state,
        RunState::Completed
    );
    assert_eq!(
        h.runs.get_run(&cancelled).await.unwrap().unwrap().state,
        RunState::Cancelled
    );
    assert!(h.runs.steps(&cancelled).await.unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn parallel_branches_reach_the_join_once_within_one_wait() {
    let h = Harness::with_limits(EngineLimits {
        run_timeout: Duration::from_secs(8),
        ..EngineLimits::default()
    });
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "fork", "type": "flow.parallel", "params": {"max_concurrency": 2}},
                    {"id": "a", "type": "flow.wait", "params": {"duration": "5s"}},
                    {"id": "b", "type": "flow.wait", "params": {"duration": "5s"}},
                    {"id": "join", "type": "flow.join", "params": {"mode": "all"}},
                    notify("finish", "juntas")
                ],
                "edges": [
                    {"from": "fork", "to": "a"}, {"from": "fork", "to": "b"},
                    {"from": "a", "to": "join"}, {"from": "b", "to": "join"},
                    {"from": "join", "to": "finish"}
                ]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(h.host.titles(), ["juntas"]);
}

#[tokio::test(start_paused = true)]
async fn a_run_past_its_deadline_fails_instead_of_hanging() {
    let h = Harness::with_limits(EngineLimits {
        run_timeout: Duration::from_secs(10),
        ..EngineLimits::default()
    });
    let id = h
        .add(
            json!({"nodes": [{"id": "w", "type": "flow.wait", "params": {"duration": "1h"}}]}),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(run.error.unwrap().contains("plazo máximo"));
}

#[tokio::test]
async fn the_step_cap_stops_a_runaway_loop() {
    let h = Harness::with_limits(EngineLimits {
        max_steps: 20,
        ..EngineLimits::default()
    });
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "lista", "type": "const", "params": {"value": [1,2,3,4,5,6,7,8,9,10]}},
                    {"id": "cada", "type": "flow.for_each", "params": {"items": "nodes.lista.output"}},
                    {"id": "a", "type": "log", "params": {"message": "a"}},
                    {"id": "b", "type": "log", "params": {"message": "b"}}
                ],
                "edges": [
                    {"from": "lista", "to": "cada"},
                    {"from": "cada", "to": "a", "port": "each"},
                    {"from": "a", "to": "b"}
                ]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(run.error.unwrap().contains("máximo de 20 pasos"));
}

#[tokio::test]
async fn the_llm_budget_is_enforced_and_tokens_are_counted() {
    let h = Harness::new();
    *h.host.llm_tokens.lock().unwrap() = 60;
    let id = h
        .add(
            json!({
                "permissions": {"llm": {"max_tokens_per_run": 100}},
                "nodes": [
                    {"id": "a", "type": "llm.call", "params": {"prompt": "hola"}},
                    {"id": "b", "type": "llm.call", "params": {"prompt": "otra vez"}}
                ],
                "edges": [{"from": "a", "to": "b"}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed, "{:?}", run.error);
    assert!(run.error.unwrap().contains("presupuesto"));
    assert_eq!(run.tokens, 61);
    let steps = h.runs.steps(&run.id).await.unwrap();
    assert!(
        steps
            .iter()
            .all(|s| s.untrusted || s.state != StepState::Completed)
    );
}

/// One model node, with explicit output cap and parallel admission for repeated runs.
fn model_workflow(id: &str, prompt: &str, limit: u64, timeout: &str) -> Value {
    json!({
        "id": id,
        "concurrency": {"mode": "parallel", "max": 4},
        "permissions": {"llm": {"max_tokens_per_run": limit}},
        "nodes": [{"id": "model", "type": "llm.call", "timeout": timeout,
                   "params": {"prompt": prompt, "max_tokens": 100}}]
    })
}

/// Times out on regressions instead of leaving a test waiting indefinitely.
async fn model_call(calls: &mut mpsc::UnboundedReceiver<(String, u32)>) -> (String, u32) {
    tokio::time::timeout(Duration::from_secs(5), calls.recv())
        .await
        .expect("the next model call was blocked")
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn different_workflows_reach_the_model_before_either_finishes() {
    let h = Harness::new();
    let (gate, mut calls) = h.host.gate_model();
    let a = h.add(model_workflow("uno", "uno", 50, "10s"), true).await;
    let b = h.add(model_workflow("dos", "dos", 50, "10s"), true).await;
    let verify = async {
        let first = model_call(&mut calls).await;
        let second = model_call(&mut calls).await;
        assert_ne!(first.0, second.0);
        assert_eq!([first.1, second.1], [50, 50]);
        gate.release.add_permits(2);
    };
    let (a, b, ()) = tokio::join!(h.run(&a), h.run(&b), verify);
    assert_eq!([a.state, b.state], [RunState::Completed; 2]);
}

#[tokio::test(start_paused = true)]
async fn waiting_for_a_model_slot_does_not_use_the_node_timeout() {
    let h = Harness::with_limits(EngineLimits {
        max_parallel_llm: 1,
        ..EngineLimits::default()
    });
    let (gate, mut calls) = h.host.gate_model();
    let first = h.add(model_workflow("uno", "uno", 50, "10s"), true).await;
    let next = h.add(model_workflow("dos", "dos", 50, "1s"), true).await;
    let (first_result, next_result) = tokio::join!(h.run(&first), async {
        assert_eq!(model_call(&mut calls).await.0, "uno");
        let (run, ()) = tokio::join!(h.run(&next), async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert!(calls.try_recv().is_err());
            gate.release.add_permits(1);
            assert_eq!(model_call(&mut calls).await.0, "dos");
            gate.release.add_permits(1);
        });
        run
    });
    assert_eq!(
        [first_result.state, next_result.state],
        [RunState::Completed; 2]
    );
}

/// Dos ramas `llm.call` del mismo run, con `limit` tokens y, si se indica, `max_tokens` cada una.
async fn branches(h: &Harness, limit: u64, max_tokens: Option<u32>) -> String {
    let mut params = json!({"prompt": "branch"});
    if let Some(max) = max_tokens {
        params["max_tokens"] = json!(max);
    }
    h.add(json!({
        "permissions": {"llm": {"max_tokens_per_run": limit}},
        "nodes": [
            {"id": "list", "type": "const", "params": {"value": [1, 2]}},
            {"id": "loop", "type": "flow.for_each", "params": {"items": "nodes.list.output", "concurrency": 2}},
            {"id": "model", "type": "llm.call", "params": params}
        ],
        "edges": [{"from": "list", "to": "loop"}, {"from": "loop", "to": "model", "port": "each"}]
    }), true).await
}

/// Corre las dos ramas y devuelve el tope de cada llamada; `together` exige que ambas estén en
/// vuelo a la vez, y si no, que la segunda espere a la primera.
async fn branch_caps(h: &Harness, id: &str, together: bool) -> (RunRecord, [u32; 2]) {
    let (gate, mut calls) = h.host.gate_model();
    tokio::join!(h.run(id), async {
        let first = model_call(&mut calls).await.1;
        if !together {
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(calls.try_recv().is_err(), "la segunda no esperó");
            gate.release.add_permits(1);
        }
        let second = model_call(&mut calls).await.1;
        gate.release.add_permits(2);
        [first, second]
    })
}

#[tokio::test(start_paused = true)]
async fn branches_that_fit_the_run_budget_call_the_model_together() {
    let h = Harness::new();
    *h.host.llm_tokens.lock().unwrap() = 5;
    let id = branches(&h, 100, Some(30)).await;
    let (run, caps) = branch_caps(&h, &id, true).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!((caps, run.tokens), ([30, 30], 12));
}

#[tokio::test(start_paused = true)]
async fn a_branch_that_does_not_fit_waits_instead_of_failing_or_being_cut() {
    for max_tokens in [Some(30), None] {
        let h = Harness::new();
        *h.host.llm_tokens.lock().unwrap() = 5;
        let id = branches(&h, 50, max_tokens).await;
        let (run, caps) = branch_caps(&h, &id, false).await;
        assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
        // La segunda parte de lo que la primera no usó.
        assert_eq!(caps, max_tokens.map_or([45, 39], |max| [max, max]));
        assert_eq!(run.tokens, 12);
    }
}

#[tokio::test(start_paused = true)]
async fn without_an_output_cap_a_call_runs_alone_and_is_charged_what_it_used() {
    let h = Harness::new();
    *h.host.llm_tokens.lock().unwrap() = 5;
    *h.host.llm_uncapped.lock().unwrap() = true;
    let id = branches(&h, 100, Some(10)).await;
    let (run, caps) = branch_caps(&h, &id, false).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!((caps, run.tokens), ([95, 89], 12));

    // Si se pasa, el run falla y queda anotado todo lo que consumió.
    *h.host.llm_gate.lock().unwrap() = None;
    *h.host.llm_output.lock().unwrap() = Some(500);
    let id = h.add(model_workflow("mucho", "x", 50, "10s"), true).await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert_eq!(run.tokens, 505);
}

#[tokio::test]
async fn a_reply_without_usage_is_estimated_instead_of_taking_the_whole_budget() {
    let h = Harness::new();
    *h.host.llm_tokens.lock().unwrap() = 5;
    *h.host.llm_silent.lock().unwrap() = true;
    let id = h
        .add(
            json!({
                "permissions": {"llm": {"max_tokens_per_run": 100}},
                "nodes": [
                    {"id": "a", "type": "llm.call", "params": {"prompt": "uno"}},
                    {"id": "b", "type": "llm.call", "params": {"prompt": "dos"}}
                ],
                "edges": [{"from": "a", "to": "b"}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(run.tokens, 18);
}

#[tokio::test(start_paused = true)]
async fn daily_budget_reserves_concurrent_calls_and_refunds_only_confirmed_unused_tokens() {
    let h = Harness::with_limits(EngineLimits {
        max_tokens_per_day: 60,
        ..EngineLimits::default()
    });
    *h.host.llm_tokens.lock().unwrap() = 5;
    let (gate, mut calls) = h.host.gate_model();
    let mut def = model_workflow("prueba", "{{ inputs.prompt }}", 50, "10s");
    def["inputs"] =
        json!({"type":"object","properties":{"prompt":{"type":"string"}},"required":["prompt"]});
    def["nodes"][0]["params"]["max_tokens"] = json!(25);
    let id = h.add(def, true).await;
    let run = |prompt: &str| {
        h.engine.run_to_end(StartRequest {
            workflow_id: id.clone(),
            inputs: json!({"prompt": prompt}),
            ..Default::default()
        })
    };
    let (refused, failed, ()) = tokio::join!(run("not sent"), run("network error"), async {
        assert_eq!(model_call(&mut calls).await.1, 25);
        assert_eq!(model_call(&mut calls).await.1, 25);
        assert_eq!(h.runs.usage_since(&id, 0).await.unwrap().tokens, 60);
        // Sin saldo mientras las otras estén en vuelo: espera, y se puede cancelar sin costo.
        let waiting = tokio_util::sync::CancellationToken::new();
        let (queued, ()) = tokio::join!(
            h.engine.run_to_end(StartRequest {
                workflow_id: id.clone(),
                inputs: json!({"prompt": "must not reach model"}),
                cancel: waiting.clone(),
                ..Default::default()
            }),
            async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                assert!(calls.try_recv().is_err());
                waiting.cancel();
            }
        );
        assert_eq!(queued.unwrap().tokens, 0);
        gate.release.add_permits(2);
    });
    assert_eq!(refused.unwrap().tokens, 0, "no enviado: se devuelve todo");
    assert_eq!(failed.unwrap().tokens, 30, "error remoto: queda cobrado");

    let cancel = tokio_util::sync::CancellationToken::new();
    let (cancelled, ()) = tokio::join!(
        h.engine.run_to_end(StartRequest {
            workflow_id: id.clone(),
            inputs: json!({"prompt": "cancelled"}),
            cancel: cancel.clone(),
            ..Default::default()
        }),
        async {
            assert_eq!(model_call(&mut calls).await, ("cancelled".into(), 25));
            cancel.cancel();
        }
    );
    let cancelled = cancelled.unwrap();
    assert_eq!(
        (cancelled.state, cancelled.tokens),
        (RunState::Cancelled, 30)
    );
    assert_eq!(h.runs.usage_since(&id, 0).await.unwrap().tokens, 60);
    assert_eq!(run("cannot enter").await.unwrap().state, RunState::Ignored);
    assert!(calls.try_recv().is_err());
}

#[tokio::test]
async fn persistent_state_survives_between_runs() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "antes", "type": "state.get", "params": {"key": "n", "default": 0}},
                    {"id": "set", "type": "state.set", "params": {"key": "n", "value": "{{ nodes.antes.output + 1 }}"}}
                ],
                "edges": [{"from": "antes", "to": "set"}]
            }),
            true,
        )
        .await;
    h.run(&id).await;
    let second = h.run(&id).await;
    assert_eq!(second.output, json!(2));
}

#[tokio::test]
async fn a_retry_of_an_interrupted_run_does_not_repeat_finished_effects() {
    let h = Harness::new();
    h.host.fail_times("segundo", 1);
    let id = h
        .add(
            json!({
                "nodes": [notify("a", "primero"), notify("b", "segundo")],
                "edges": [{"from": "a", "to": "b"}]
            }),
            true,
        )
        .await;
    let failed = h.run(&id).await;
    assert_eq!(failed.state, RunState::Failed);
    assert_eq!(h.host.titles(), ["primero"]);

    let retried = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id,
            resume_from: Some(failed.id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(retried.state, RunState::Completed, "{:?}", retried.error);
    assert_eq!(
        h.host.titles(),
        ["primero", "segundo"],
        "«primero» no se repite"
    );
    assert_eq!(retried.resumed_from.as_deref(), Some(failed.id.as_str()));
    assert!(
        h.steps(&retried)
            .await
            .contains(&("a".into(), StepState::Reused))
    );
}

#[tokio::test]
async fn recover_marks_live_runs_as_interrupted() {
    let h = Harness::new();
    let id = h.add(json!({"nodes": [notify("n", "x")]}), true).await;
    let mut run = h.run(&id).await;
    run.state = RunState::Running;
    run.ended_at = None;
    h.runs.update_run(&run).await.unwrap();
    assert_eq!(h.engine.recover().await.unwrap(), 1);
    let stored = h.runs.get_run(&run.id).await.unwrap().unwrap();
    assert_eq!(stored.state, RunState::Interrupted);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_effect_without_confirmation_cannot_be_replayed() {
    let h = Harness::new();
    let id = h
        .add(json!({"nodes": [notify("n", "efecto pendiente")]}), true)
        .await;
    let started = h
        .engine
        .start(StartRequest {
            workflow_id: id.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    let StartOutcome::Started { run_id } = started else {
        panic!("{started:?}")
    };
    tokio::time::sleep(Duration::from_secs(1)).await;
    let steps = h.runs.steps(&run_id).await.unwrap();
    assert_eq!(steps[0].state, StepState::Running);
    assert!(h.engine.cancel(&run_id).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let error = h
        .engine
        .start(StartRequest {
            workflow_id: id,
            resume_from: Some(run_id),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::UnconfirmedEffect(path) if path == "n"));
}

#[tokio::test]
async fn flow_stop_with_error_fails_the_run_with_its_message() {
    let h = Harness::new();
    let id = h
        .add(
            json!({"nodes": [{"id": "s", "type": "flow.stop", "params": {"status": "error", "message": "sin datos"}}]}),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert_eq!(run.error.as_deref(), Some("sin datos"));
}

#[tokio::test]
async fn a_sub_workflow_returns_its_result_to_the_caller() {
    let h = Harness::new();
    h.add(
        json!({
            "id": "doblar",
            "inputs": {"type": "object", "properties": {"n": {"type": "number"}}},
            "nodes": [{"id": "p", "type": "param", "params": {"name": "n"}},
                      {"id": "r", "type": "var.set", "params": {"name": "r", "value": "{{ nodes.p.output * 2 }}"}}],
            "edges": [{"from": "p", "to": "r"}]
        }),
        true,
    )
    .await;
    let caller = h
        .add(
            json!({
                "id": "principal",
                "nodes": [{"id": "llamar", "type": "flow.sub_workflow", "params": {"workflow": "doblar", "inputs": {"n": 21}}}]
            }),
            true,
        )
        .await;
    let run = h.run(&caller).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(run.output, json!(42));
    let paths: Vec<String> = h.steps(&run).await.into_iter().map(|(p, _)| p).collect();
    assert!(paths.contains(&"llamar/p".to_owned()), "{paths:?}");
}

fn mcp_workflow(node_type: &str, server: &str, tool: &str, declared: &[&str]) -> Value {
    json!({
        "permissions": {"mcp": declared},
        "nodes": [{"id": "m", "type": node_type, "params": {"server": server, "tool": tool}}],
        "edges": []
    })
}

#[tokio::test]
async fn an_mcp_node_calls_only_the_declared_pair_and_marks_its_output_untrusted() {
    let h = Harness::new();
    *h.host.mcp_text.lock().unwrap() = "7".into();
    let id = h
        .add(
            mcp_workflow("mcp.query", "correo", "contar", &["correo:contar"]),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(
        h.host.mcp_calls.lock().unwrap().as_slice(),
        [("correo".to_owned(), "contar".to_owned(), true)],
        "mcp.query pide solo lectura"
    );
    let step = &h.runs.steps(&run.id).await.unwrap()[0];
    assert!(step.untrusted);
    assert_eq!(step.output["json"], 7);
}

#[tokio::test]
async fn an_mcp_pair_that_is_not_declared_is_refused_before_running() {
    let h = Harness::new();
    let id = h
        .add(
            mcp_workflow("mcp.call", "correo", "borrar", &["correo:contar"]),
            true,
        )
        .await;
    let refused = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("permissions.mcp"), "{refused}");
    assert!(h.host.mcp_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_mcp_server_chosen_by_an_expression_is_never_called() {
    let h = Harness::new();
    let id = h
        .add(
            mcp_workflow(
                "mcp.call",
                "{{ inputs.s }}",
                "contar",
                &["{{ inputs.s }}:contar"],
            ),
            true,
        )
        .await;
    let refused = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id,
            ..Default::default()
        })
        .await;
    assert!(refused.is_err());
    assert!(h.host.mcp_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn http_to_a_domain_outside_the_list_never_reaches_the_host() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "permissions": {"net": ["api.ejemplo.com", "*.cdn.com"]},
                "nodes": [
                    {"id": "ok", "type": "http.request", "params": {"url": "https://api.ejemplo.com/x"}},
                    {"id": "sub", "type": "http.request", "params": {"url": "https://a.cdn.com/x"}},
                    {"id": "mal", "type": "http.request", "params": {"url": "https://evil.com/x"}}
                ],
                "edges": [{"from": "ok", "to": "sub"}, {"from": "sub", "to": "mal"}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(run.error.unwrap().contains("evil.com"));
    assert_eq!(
        h.host.http_calls.lock().unwrap().as_slice(),
        ["https://api.ejemplo.com/x", "https://a.cdn.com/x"]
    );
}

#[tokio::test]
async fn an_rss_node_returns_entries_with_decoded_text() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "permissions": {"net": ["a.com"]},
                "nodes": [{"id": "feed", "type": "rss.read", "params": {"url": "https://a.com/feed"}}],
                "edges": []
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    let step = &h.runs.steps(&run.id).await.unwrap()[0];
    assert_eq!(step.output["items"][0]["title"], "Uno & dos");
    assert_eq!(step.output["items"][0]["link"], "https://a.com/1");
}

#[tokio::test]
async fn file_nodes_stay_inside_the_declared_folders() {
    let dir = std::env::temp_dir().join(format!("boetos-engine-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let inside = dir.join("a.txt");
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "permissions": {"fs": {"read": [], "write": [dir.to_string_lossy()]}},
                "nodes": [
                    {"id": "w", "type": "file.write", "params": {"path": inside.to_string_lossy(), "text": "hola"}},
                    {"id": "r", "type": "file.read", "params": {"path": inside.to_string_lossy()}}
                ],
                "edges": [{"from": "w", "to": "r"}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(std::fs::read_to_string(&inside).unwrap(), "hola");
    let outside = std::env::temp_dir().join("boetos-fuera.txt");
    let escape = h
        .add(
            json!({
                "id": "escape",
                "permissions": {"fs": {"read": [], "write": [dir.to_string_lossy()]}},
                "nodes": [{"id": "w", "type": "file.write", "params": {"path": outside.to_string_lossy(), "text": "x"}}],
                "edges": []
            }),
            true,
        )
        .await;
    let blocked = h.run(&escape).await;
    assert_eq!(blocked.state, RunState::Failed);
    assert!(!outside.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_dry_run_simulates_file_writes_and_deletes() {
    let dir = std::env::temp_dir().join(format!("boetos-engine-dry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("no.txt");
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "permissions": {"fs": {"read": [], "write": [dir.to_string_lossy()]}},
                "nodes": [{"id": "w", "type": "file.write", "params": {"path": target.to_string_lossy(), "text": "x"}}],
                "edges": []
            }),
            true,
        )
        .await;
    let run = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id,
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(run.state, RunState::Completed);
    assert!(!target.exists(), "en seco no se escribe");
    let _ = std::fs::remove_dir_all(&dir);
}

// --- Pausas para la persona (TK #66) ----------------------------------------

impl Harness {
    /// Otro motor sobre los mismos almacenes: la app después de un reinicio.
    fn restarted(&self) -> Engine {
        Engine::new(
            Arc::clone(&self.workflows),
            Arc::clone(&self.runs) as Arc<dyn RunStore>,
            Arc::clone(&self.host) as Arc<dyn NodeHost>,
            Catalog::builtin(),
            EngineLimits::default(),
        )
    }

    async fn start(&self, id: &str) -> String {
        match self
            .engine
            .start(StartRequest {
                workflow_id: id.into(),
                ..Default::default()
            })
            .await
            .unwrap()
        {
            StartOutcome::Started { run_id } => run_id,
            other => panic!("no arrancó: {other:?}"),
        }
    }

    /// Espera a que el run llegue al estado dado.
    async fn until(&self, run_id: &str, state: RunState) -> RunRecord {
        for _ in 0..500 {
            if let Some(run) = self.runs.get_run(run_id).await.unwrap()
                && run.state == state
            {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("nunca llegó a {state:?}");
    }
}

/// `antes` (efecto) → `pregunta` → aviso según el puerto que tome.
fn asking(kind: &str, params: Value, ports: &[&str]) -> Value {
    let mut nodes = vec![
        notify("antes", "antes"),
        json!({"id": "pregunta", "type": kind, "params": params}),
    ];
    let mut edges = vec![json!({"from": "antes", "to": "pregunta"})];
    for port in ports {
        nodes.push(notify(port, port));
        edges.push(json!({"from": "pregunta", "to": port, "port": port}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn approval() -> Value {
    asking(
        "human.approve",
        json!({"title": "¿Sigo?"}),
        &["approved", "rejected", "expired"],
    )
}

async fn output_of(h: &Harness, run_id: &str, node: &str) -> Value {
    h.runs
        .steps(run_id)
        .await
        .unwrap()
        .into_iter()
        .find(|step| step.path == node)
        .unwrap()
        .output
}

#[tokio::test]
async fn an_approval_waits_and_follows_the_answered_port() {
    for (accept, port) in [(true, "approved"), (false, "rejected")] {
        let h = Harness::new();
        let id = h.add(approval(), true).await;
        let run_id = h.start(&id).await;
        h.until(&run_id, RunState::WaitingForHuman).await;
        h.engine
            .answer(&run_id, "pregunta", accept, Value::Null)
            .unwrap();
        let run = h.until(&run_id, RunState::Completed).await;
        assert_eq!(
            h.host.titles(),
            ["antes", "¿Sigo?", port],
            "{:?}",
            run.error
        );
        assert!(
            h.engine
                .answer(&run_id, "pregunta", accept, Value::Null)
                .is_err(),
            "no se responde dos veces"
        );
    }
}

#[tokio::test]
async fn forms_choices_and_edits_validate_the_answer_and_stay_open_if_it_is_wrong() {
    let cases = [
        (
            "human.form",
            json!({"title": "datos", "schema": {"type": "object", "required": ["n"], "properties": {"n": {"type": "integer"}}}}),
            "answered",
            json!({"n": "no"}),
            json!({"n": 3}),
            json!({"values": {"n": 3}}),
        ),
        (
            "human.choose",
            json!({"title": "cuál", "options": ["a", "b"]}),
            "answered",
            json!("z"),
            json!("b"),
            json!({"choice": "b"}),
        ),
        (
            "human.review_edit",
            json!({"title": "revisá", "text": "borrador"}),
            "approved",
            json!(7),
            Value::Null,
            json!({"text": "borrador"}),
        ),
    ];
    for (kind, params, port, wrong, right, output) in cases {
        let h = Harness::new();
        let id = h.add(asking(kind, params, &[port]), true).await;
        let run_id = h.start(&id).await;
        h.until(&run_id, RunState::WaitingForHuman).await;
        assert!(
            h.engine.answer(&run_id, "pregunta", true, wrong).is_err(),
            "{kind}"
        );
        h.engine.answer(&run_id, "pregunta", true, right).unwrap();
        h.until(&run_id, RunState::Completed).await;
        assert_eq!(output_of(&h, &run_id, "pregunta").await, output, "{kind}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_pause_expires_without_counting_against_the_run_deadline() {
    let h = Harness::new();
    let mut body = approval();
    body["nodes"][1]["timeout"] = json!("2h");
    let id = h.add(body, true).await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(h.host.titles(), ["antes", "¿Sigo?", "expired"]);
}

#[tokio::test]
async fn cancelling_a_waiting_run_closes_the_pause() {
    let h = Harness::new();
    let id = h.add(approval(), true).await;
    let run_id = h.start(&id).await;
    h.until(&run_id, RunState::WaitingForHuman).await;
    assert!(h.engine.cancel(&run_id).await);
    let run = h.until(&run_id, RunState::Cancelled).await;
    assert!(
        h.steps(&run)
            .await
            .contains(&("pregunta".into(), StepState::Cancelled))
    );
    assert!(
        h.engine
            .answer(&run_id, "pregunta", true, Value::Null)
            .is_err()
    );
}

#[tokio::test]
async fn a_waiting_run_survives_a_restart_without_repeating_effects() {
    let h = Harness::new();
    let id = h.add(approval(), true).await;
    let run_id = h.start(&id).await;
    h.until(&run_id, RunState::WaitingForHuman).await;

    let engine = h.restarted();
    assert_eq!(engine.recover().await.unwrap(), 0, "no se interrumpe");
    let mut answered = Err(String::new());
    for _ in 0..500 {
        answered = engine.answer(&run_id, "pregunta", true, Value::Null);
        if answered.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    answered.unwrap();
    h.until(&run_id, RunState::Completed).await;
    assert_eq!(h.host.titles(), ["antes", "¿Sigo?", "approved"]);
}

#[tokio::test]
async fn a_restart_after_the_workflow_changed_interrupts_instead_of_resuming() {
    let h = Harness::new();
    let id = h.add(approval(), true).await;
    let run_id = h.start(&id).await;
    h.until(&run_id, RunState::WaitingForHuman).await;
    let mut edited = approval();
    edited["nodes"][1]["params"]["title"] = json!("otra cosa");
    h.add(edited, false).await;

    h.restarted().recover().await.unwrap();
    let run = h.until(&run_id, RunState::Interrupted).await;
    assert!(
        h.steps(&run)
            .await
            .contains(&("pregunta".into(), StepState::Cancelled))
    );
}

#[tokio::test]
async fn dry_runs_do_not_wait_and_the_agent_call_returns_when_blocked() {
    let h = Harness::new();
    let id = h.add(approval(), true).await;
    let dry = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id.clone(),
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(dry.state, RunState::Completed, "{:?}", dry.error);
    assert!(h.host.titles().is_empty());

    let blocked = h
        .engine
        .run_until_blocked(StartRequest {
            workflow_id: id,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(blocked.state, RunState::WaitingForHuman);
    h.engine.cancel(&blocked.id).await;
}

#[tokio::test]
async fn throttle_lets_one_run_through_per_window_and_a_dry_run_writes_nothing() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "freno", "type": "flow.throttle", "params": {"every": "1h"}},
                    notify("si", "pasó"),
                    notify("no", "frenado")
                ],
                "edges": [{"from": "freno", "to": "si", "port": "pass"},
                          {"from": "freno", "to": "no", "port": "blocked"}]
            }),
            true,
        )
        .await;
    let dry = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id.clone(),
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(output_of(&h, &dry.id, "freno").await, json!(true));
    let first = h.run(&id).await;
    assert_eq!(output_of(&h, &first.id, "freno").await, json!(true));
    let second = h.run(&id).await;
    assert_eq!(output_of(&h, &second.id, "freno").await, json!(false));
    assert_eq!(h.host.titles(), ["pasó", "frenado"]);
}

#[tokio::test]
async fn dedupe_keeps_only_what_no_previous_run_saw() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "inputs": {"type": "object", "properties": {"ids": {"type": "array"}}},
                "nodes": [
                    {"id": "lista", "type": "param", "params": {"name": "ids"}},
                    {"id": "nuevos", "type": "data.dedupe",
                     "params": {"items": "{{ nodes.lista.output }}", "key": "vistos", "by": "/id"}}
                ],
                "edges": [{"from": "lista", "to": "nuevos"}]
            }),
            true,
        )
        .await;
    let run = |ids: Value, dry_run: bool| {
        let (engine, id) = (h.engine.clone(), id.clone());
        async move {
            engine
                .run_to_end(StartRequest {
                    workflow_id: id,
                    inputs: json!({"ids": ids}),
                    dry_run,
                    ..Default::default()
                })
                .await
                .unwrap()
        }
    };
    let two = json!([{"id": 1}, {"id": 2}]);
    let dry = run(two.clone(), true).await;
    assert_eq!(output_of(&h, &dry.id, "nuevos").await["count"], 2);
    let first = run(two, false).await;
    assert_eq!(output_of(&h, &first.id, "nuevos").await["count"], 2);
    let second = run(json!([{"id": 2}, {"id": 3}, {"id": 3}]), false).await;
    assert_eq!(
        output_of(&h, &second.id, "nuevos").await["new"],
        json!([{"id": 3}])
    );
}

#[tokio::test]
async fn diff_reports_added_removed_and_changed() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [{"id": "d", "type": "data.diff", "params": {
                    "before": [{"id": 1, "n": "a"}, {"id": 2, "n": "b"}],
                    "after": [{"id": 2, "n": "B"}, {"id": 3, "n": "c"}],
                    "by": "/id"}}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(
        output_of(&h, &run.id, "d").await,
        json!({"equal": false,
               "added": [{"id": 3, "n": "c"}],
               "removed": [{"id": 1, "n": "a"}],
               "changed": [{"before": {"id": 2, "n": "b"}, "after": {"id": 2, "n": "B"}}]})
    );
}

#[tokio::test(start_paused = true)]
async fn waiting_for_an_event_takes_the_timeout_port_and_a_dry_run_does_not_wait() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "nodes": [
                    {"id": "espera", "type": "flow.wait_for_event",
                     "params": {"event": "run_completed", "timeout": "5s"}},
                    notify("llego", "llegó"),
                    notify("vencio", "venció")
                ],
                "edges": [{"from": "espera", "to": "llego", "port": "received"},
                          {"from": "espera", "to": "vencio", "port": "timeout"}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    let dry = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id,
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        output_of(&h, &dry.id, "espera").await["event"],
        "run_completed"
    );
    assert_eq!(h.host.titles(), ["venció"]);
}

fn desktop_body(url: &str) -> Value {
    json!({
        "permissions": {
            "net": ["ejemplo.com"],
            "clipboard": {"read": true, "write": true},
            "apps": ["C:/Windows/notepad.exe"]
        },
        "nodes": [
            {"id": "leer", "type": "clipboard.read", "params": {}},
            {"id": "copiar", "type": "clipboard.write", "params": {"text": "{{ nodes.leer.output.text }}!"}},
            {"id": "web", "type": "url.open", "params": {"url": url}},
            {"id": "bloc", "type": "app.open", "params": {"app": "C:/Windows/notepad.exe"}}
        ],
        "edges": [{"from": "leer", "to": "copiar"}, {"from": "copiar", "to": "web"}, {"from": "web", "to": "bloc"}]
    })
}

#[tokio::test]
async fn desktop_nodes_reach_the_host_and_a_dry_run_touches_nothing() {
    let h = Harness::new();
    let id = h.add(desktop_body("https://ejemplo.com/a"), true).await;
    let dry = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id.clone(),
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(dry.state, RunState::Completed, "{:?}", dry.error);
    assert!(h.host.desktop.lock().unwrap().is_empty());
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(
        *h.host.desktop.lock().unwrap(),
        [
            "copiar copiado!",
            "url https://ejemplo.com/a",
            "app C:/Windows/notepad.exe"
        ]
    );
}

#[tokio::test]
async fn a_url_outside_the_declared_domains_is_not_opened() {
    let h = Harness::new();
    let id = h.add(desktop_body("https://otro.com/a"), true).await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert_eq!(*h.host.desktop.lock().unwrap(), ["copiar copiado!"]);
}

#[tokio::test]
async fn a_declared_mcp_resource_is_read_and_a_dry_run_does_not_touch_it() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "permissions": {"mcp_resources": ["notas:file:///hoy.md"]},
                "nodes": [
                    {"id": "leer", "type": "mcp.read_resource",
                     "params": {"server": "notas", "uri": "file:///hoy.md"}},
                    {"id": "avisar", "type": "notify.toast",
                     "params": {"title": "Notas", "body": "{{ nodes.leer.output.text }}"}}
                ],
                "edges": [{"from": "leer", "to": "avisar"}]
            }),
            true,
        )
        .await;
    let dry = h
        .engine
        .run_to_end(StartRequest {
            workflow_id: id.clone(),
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(dry.state, RunState::Completed, "{:?}", dry.error);
    assert!(h.host.desktop.lock().unwrap().is_empty());
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    assert_eq!(
        *h.host.desktop.lock().unwrap(),
        ["leer notas file:///hoy.md"]
    );
}

#[tokio::test]
async fn secrets_never_reach_the_stored_input_of_a_step() {
    let h = Harness::new();
    let id = h
        .add(
            json!({
                "permissions": {"net": ["a.com"]},
                "nodes": [{"id": "p", "type": "http.request", "params": {
                    "url": "https://a.com/x?api_key=SECRETO1&q=visible",
                    "headers": {"Authorization": "Bearer SECRETO2", "Accept": "text/plain"}}}]
            }),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    let stored = serde_json::to_string(&h.runs.steps(&run.id).await.unwrap()).unwrap();
    assert!(!stored.contains("SECRETO"), "{stored}");
    assert!(
        stored.contains("visible") && stored.contains("text/plain"),
        "{stored}"
    );
    // El pedido real sí lleva lo suyo.
    assert!(h.host.http_calls.lock().unwrap()[0].contains("SECRETO1"));
}

#[tokio::test]
async fn a_sub_workflow_cannot_receive_untrusted_data_into_a_path() {
    let h = Harness::new();
    h.add(
        json!({
            "id": "hijo",
            "inputs": {"type": "object", "properties": {"ruta": {"type": "string"}}},
            "permissions": {"fs": {"read": ["C:/x"]}},
            "nodes": [{"id": "f", "type": "file.read", "params": {"path": "C:/x/{{ inputs.ruta }}"}}]
        }),
        true,
    )
    .await;
    let parent = h
        .add(
            json!({
                "permissions": {"llm": {"max_tokens_per_run": 100}},
                "nodes": [
                    {"id": "m", "type": "llm.call", "params": {"prompt": "x"}},
                    {"id": "s", "type": "flow.sub_workflow",
                     "params": {"workflow": "hijo", "inputs": {"ruta": "{{ nodes.m.output.text }}"}}}
                ],
                "edges": [{"from": "m", "to": "s"}]
            }),
            true,
        )
        .await;
    let run = h.run(&parent).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(
        run.error
            .as_deref()
            .unwrap_or_default()
            .contains("no confiables"),
        "{:?}",
        run.error
    );
}

#[tokio::test(start_paused = true)]
async fn for_each_can_run_in_parallel_and_refuses_a_list_past_its_cap() {
    let h = Harness::with_limits(EngineLimits {
        run_timeout: Duration::from_secs(8),
        ..EngineLimits::default()
    });
    let body = |max: u64| {
        json!({
            "id": format!("tope_{max}"),
            "nodes": [
                {"id": "lista", "type": "const", "params": {"value": [1, 2, 3, 4]}},
                {"id": "cada", "type": "flow.for_each",
                 "params": {"items": "nodes.lista.output", "concurrency": 4, "max_items": max}},
                {"id": "espera", "type": "flow.wait", "params": {"duration": "5s"}}
            ],
            "edges": [{"from": "lista", "to": "cada"}, {"from": "cada", "to": "espera", "port": "each"}]
        })
    };
    // Cuatro esperas de 5 s entran en un plazo de 8 s solo si van a la vez.
    let id = h.add(body(10), true).await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Completed, "{:?}", run.error);
    let id = h.add(body(3), true).await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(run.error.unwrap().contains("el tope es 3"));
}

#[tokio::test(start_paused = true)]
async fn restart_cancels_the_running_one_and_parallel_admits_up_to_its_max() {
    let h = Harness::new();
    let wait = |id: &str, concurrency: Value| {
        json!({"id": id, "concurrency": concurrency,
               "nodes": [{"id": "w", "type": "flow.wait", "params": {"duration": "5s"}}]})
    };
    let id = h
        .add(wait("reinicia", json!({"mode": "restart"})), true)
        .await;
    let request = StartRequest {
        workflow_id: id,
        ..Default::default()
    };
    let StartOutcome::Started { run_id: first } = h.engine.start(request.clone()).await.unwrap()
    else {
        panic!("el primero arranca")
    };
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.engine.start(request).await.unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    let first = h.runs.get_run(&first).await.unwrap().unwrap();
    assert_eq!(first.state, RunState::Cancelled);

    let id = h
        .add(
            wait("a_la_vez", json!({"mode": "parallel", "max": 2})),
            true,
        )
        .await;
    let request = StartRequest {
        workflow_id: id,
        ..Default::default()
    };
    for _ in 0..2 {
        assert!(matches!(
            h.engine.start(request.clone()).await.unwrap(),
            StartOutcome::Started { .. }
        ));
    }
    assert!(matches!(
        h.engine.start(request).await.unwrap(),
        StartOutcome::Ignored { .. }
    ));
}

#[tokio::test(start_paused = true)]
async fn a_node_past_its_own_timeout_fails_and_the_daily_cap_ignores_more_runs() {
    let h = Harness::with_limits(EngineLimits {
        max_runs_per_day: 1,
        ..EngineLimits::default()
    });
    let id = h
        .add(
            json!({"nodes": [{"id": "w", "type": "flow.wait", "timeout": "2s",
                              "params": {"duration": "1h"}}]}),
            true,
        )
        .await;
    let run = h.run(&id).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(run.error.unwrap().contains("plazo"));
    let second = h
        .engine
        .start(StartRequest {
            workflow_id: id,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        matches!(&second, StartOutcome::Ignored { run } if run.error.as_deref().is_some_and(|e| e.contains("tope diario"))),
        "{second:?}"
    );
}
