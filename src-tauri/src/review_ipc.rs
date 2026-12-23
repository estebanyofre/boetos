//! Preparación y aprobación de revisiones con modelo (solo panel).
//!
//! Flujo: `prepare_review` valida el parche, arma el proveedor con los ajustes y
//! la clave del SO, prepara el plan **sin red** y lo registra en RAM; el panel
//! muestra la vista de privacidad y, si el usuario confirma, pasa `task_input`
//! tal cual a `start_task`. `discard_review_plan` libera un plan no confirmado.
//! El diff nunca se persiste ni vuelve a la UI; el payload solo lleva un id opaco.

use std::{io, path::Path, path::PathBuf, sync::Arc};

use boetos_provider::{
    Destination, ModelProvider, OpenAiCompatible, ProviderError, ReviewConfig, ReviewCoordinator,
    catalog::{CatalogEntry, load_catalog},
};
use boetos_review::{ChangeKind, OmissionReason, PreparationError};
use boetos_tasks::{PreferencesRepository, RepositoryError, SqliteRepository, StartTaskInput};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, State};

use crate::{
    contract::{
        AppSettings, AppSettingsView, ChangeKindView, DestinationKind, DestinationView,
        ManifestFileView, OmissionReasonView, OmissionView, ReviewGroupView, ReviewIpcError,
        ReviewPlanView,
    },
    credential_ipc::DesktopCredentials,
    credentials::{CredentialSecret, CredentialStore},
    data_dir,
    review_executor::{PlanLimits, ReviewExecutor},
    settings,
    task_ipc::MAX_OBJECTIVE_BYTES,
};

/// Tope del diff aceptado por IPC (UTF-8, antes de excluir archivos).
const MAX_PATCH_BYTES: usize = 8 * 1024 * 1024;

/// Crea el cliente del proveedor. Producción: HTTP compatible con OpenAI;
/// pruebas: respuestas grabadas, sin red.
pub(crate) trait ProviderFactory: Send + Sync {
    fn build(
        &self,
        settings: &AppSettings,
        bearer: Option<&str>,
    ) -> Result<Arc<dyn ModelProvider>, ProviderError>;
}

pub(crate) struct OpenAiFactory;

impl ProviderFactory for OpenAiFactory {
    fn build(
        &self,
        settings: &AppSettings,
        bearer: Option<&str>,
    ) -> Result<Arc<dyn ModelProvider>, ProviderError> {
        let provider = OpenAiCompatible::new(settings::provider_config(settings), bearer)?;
        Ok(Arc::new(provider))
    }
}

pub struct ReviewService {
    executor: Arc<ReviewExecutor>,
    preferences: Arc<dyn PreferencesRepository>,
    credentials: Arc<CredentialStore>,
    factory: Arc<dyn ProviderFactory>,
    limits: PlanLimits,
    /// Catálogo local de modelos evaluados (`modelos.json`).
    catalog: PathBuf,
}

/// Los ajustes viven en las preferencias del mismo repositorio SQLite de las tareas.
pub fn setup(
    app: &AppHandle,
    executor: Arc<ReviewExecutor>,
    limits: PlanLimits,
    repository: Arc<SqliteRepository>,
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = data_dir::resolve(app)?;
    std::fs::create_dir_all(&directory)?;
    let credentials = app.state::<DesktopCredentials>().store();
    app.manage(ReviewService::new(
        executor,
        repository,
        credentials,
        Arc::new(OpenAiFactory),
        limits,
        directory.join("modelos.json"),
    ));
    Ok(())
}

/// Lectura de disco y del almacén del SO: fuera de los hilos del runtime async.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, ReviewIpcError> + Send + 'static,
) -> Result<T, ReviewIpcError> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|_| ReviewIpcError::Internal)?
}

impl ReviewService {
    pub(crate) fn new(
        executor: Arc<ReviewExecutor>,
        preferences: Arc<dyn PreferencesRepository>,
        credentials: Arc<CredentialStore>,
        factory: Arc<dyn ProviderFactory>,
        limits: PlanLimits,
        catalog: PathBuf,
    ) -> Self {
        Self {
            executor,
            preferences,
            credentials,
            factory,
            limits,
            catalog,
        }
    }

    pub(crate) async fn get_settings(&self) -> Result<AppSettingsView, ReviewIpcError> {
        let settings = self.load_settings().await?;
        self.view(settings).await
    }

    pub(crate) async fn set_settings(
        &self,
        settings: AppSettings,
    ) -> Result<AppSettingsView, ReviewIpcError> {
        let settings = settings::validate(&settings).ok_or(ReviewIpcError::InvalidSettings)?;
        let saved = self
            .preferences
            .update(&settings::to_patch(&settings))
            .await
            .map_err(|error| match error {
                RepositoryError::InvalidInput => ReviewIpcError::InvalidSettings,
                _ => ReviewIpcError::Internal,
            })?;
        self.view(settings::from_preferences(&saved)).await
    }

    /// `None` mientras no haya una sección `provider` válida.
    async fn load_settings(&self) -> Result<Option<AppSettings>, ReviewIpcError> {
        let preferences = self
            .preferences
            .load()
            .await
            .map_err(|_| ReviewIpcError::Internal)?;
        Ok(settings::from_preferences(&preferences))
    }

    async fn view(&self, settings: Option<AppSettings>) -> Result<AppSettingsView, ReviewIpcError> {
        let credentials = Arc::clone(&self.credentials);
        let catalog = self.catalog.clone();
        let reference = settings
            .as_ref()
            .map(|settings| settings.provider_id.clone());
        let lookup = reference.clone();
        let (credential_saved, evaluated_models) = blocking(move || {
            let credential_saved = match &lookup {
                Some(reference) => credentials
                    .get(reference)
                    .map_err(|_| ReviewIpcError::Internal)?
                    .is_some(),
                None => false,
            };
            Ok((credential_saved, load_catalog_view(&catalog)))
        })
        .await?;
        let model_evaluated = settings.as_ref().is_some_and(|settings| {
            evaluated_models.iter().any(|entry| {
                entry.provider_id == settings.provider_id && entry.model == settings.model
            })
        });
        Ok(AppSettingsView {
            settings,
            credential_reference: reference,
            credential_saved,
            evaluated_models,
            model_evaluated,
        })
    }

    pub(crate) async fn prepare(
        &self,
        patch: String,
        objective: Option<String>,
    ) -> Result<ReviewPlanView, ReviewIpcError> {
        if patch.trim().is_empty() || patch.len() > MAX_PATCH_BYTES {
            return Err(ReviewIpcError::InvalidPatch);
        }
        let objective = match objective.as_deref().map(str::trim) {
            Some(objective) if objective.len() > MAX_OBJECTIVE_BYTES => {
                return Err(ReviewIpcError::InvalidObjective);
            }
            Some(objective) if !objective.is_empty() => Some(objective.to_owned()),
            _ => None,
        };
        let settings = self
            .load_settings()
            .await?
            .ok_or(ReviewIpcError::SettingsIncomplete)?;
        let executor = Arc::clone(&self.executor);
        let credentials = Arc::clone(&self.credentials);
        let factory = Arc::clone(&self.factory);
        let limits = self.limits;
        blocking(move || {
            prepare_plan(
                &executor,
                &settings,
                &credentials,
                &*factory,
                limits,
                &patch,
                objective,
            )
        })
        .await
    }

    /// Idempotente: descartar un id desconocido o ya consumido no es un error.
    pub(crate) fn discard(&self, plan_id: &str) {
        self.executor.discard(plan_id);
    }
}

fn saturating(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl From<CatalogEntry> for crate::contract::CatalogEntryView {
    fn from(entry: CatalogEntry) -> Self {
        Self {
            provider_id: entry.provider_id,
            model: entry.model,
            context_window: entry.context_window,
            output_mode: match entry.output_mode {
                boetos_provider::OutputMode::JsonSchema => {
                    crate::contract::OutputModeSetting::JsonSchema
                }
                boetos_provider::OutputMode::JsonText => {
                    crate::contract::OutputModeSetting::JsonText
                }
            },
            prompt_version: entry.prompt_version,
            max_completion_tokens: entry.max_completion_tokens,
            evaluated_at: entry.evaluated_at,
            metrics: crate::contract::CatalogMetricsView {
                cases: saturating(entry.metrics.cases),
                schema_conformance: entry.metrics.schema_conformance,
                invented_confirmed_references: saturating(
                    entry.metrics.invented_confirmed_references,
                ),
                repair_rate: entry.metrics.repair_rate,
                expected_file_coverage: entry.metrics.expected_file_coverage,
                required_topics_literal: entry.metrics.required_topics_literal,
                forbidden_claims_found: saturating(entry.metrics.forbidden_claims_found),
                language_match: entry.metrics.language_match,
                judge_mean: entry.metrics.judge_mean,
                judge_min: entry.metrics.judge_min,
            },
        }
    }
}

/// Lee `modelos.json`. Sin archivo (o con uno inválido) la lista queda vacía:
/// lo peor que puede pasar es que ningún modelo se proponga como predeterminado.
fn load_catalog_view(path: &Path) -> Vec<crate::contract::CatalogEntryView> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            log_warn!(
                "no se pudo leer el catálogo de modelos ({}): {error}",
                path.display()
            );
            return Vec::new();
        }
    };
    match load_catalog(&bytes) {
        Ok(catalog) => catalog.entries.into_iter().map(Into::into).collect(),
        Err(error) => {
            log_warn!(
                "catálogo de modelos inválido ({}), se ignora: {error}",
                path.display()
            );
            Vec::new()
        }
    }
}

/// Clave de reintento estable: depende solo del contenido del diff, no de los ajustes.
fn retry_key(patch: &str) -> String {
    let digest = Sha256::digest(patch.as_bytes());
    let hex: String = digest
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("review:{hex}")
}

/// Objetivo por defecto, derivado solo del texto del diff (no de grupos ni ajustes).
fn default_objective(patch: &str) -> String {
    let files = patch
        .lines()
        .filter(|line| line.starts_with("diff --git "))
        .count();
    format!("Resumen de diff: {}", count(files, "archivo", "archivos"))
}

fn prepare_plan(
    executor: &ReviewExecutor,
    settings: &AppSettings,
    credentials: &CredentialStore,
    factory: &dyn ProviderFactory,
    limits: PlanLimits,
    patch: &str,
    objective: Option<String>,
) -> Result<ReviewPlanView, ReviewIpcError> {
    // La clave solo existe aquí, el tiempo de crear el cliente.
    let secret = credentials
        .get(&settings.provider_id)
        .map_err(|_| ReviewIpcError::Internal)?;
    let provider = factory
        .build(settings, secret.as_ref().map(CredentialSecret::expose))
        .map_err(|error| match error {
            ProviderError::AuthRequired | ProviderError::AccountNotEligible => {
                ReviewIpcError::AuthRequired
            }
            _ => ReviewIpcError::InvalidSettings,
        })?;
    drop(secret);
    let plan = ReviewCoordinator::new(
        provider,
        ReviewConfig::new(settings::language(settings.language)),
    )
    .prepare(patch)
    .map_err(|error| match error {
        PreparationError::InvalidPatch => ReviewIpcError::InvalidPatch,
        PreparationError::InvalidBudget => ReviewIpcError::ContextExceeded,
    })?;

    let info = plan.provider_info();
    let destination = match &info.destination {
        Destination::Offline => DestinationView {
            kind: DestinationKind::Offline,
            endpoint: None,
        },
        Destination::Loopback(endpoint) => DestinationView {
            kind: DestinationKind::Local,
            endpoint: Some(endpoint.clone()),
        },
        Destination::Remote(endpoint) => DestinationView {
            kind: DestinationKind::Remote,
            endpoint: Some(endpoint.clone()),
        },
    };
    let (provider_name, model, prompt_version, context_window) = (
        info.metadata.provider.clone(),
        info.metadata.model.clone(),
        info.metadata.prompt_version.clone(),
        info.context_window,
    );
    let omissions: Vec<OmissionView> = plan
        .prepared()
        .omissions()
        .iter()
        .map(|omission| OmissionView {
            path: omission.path.clone(),
            reason: omission_reason(omission.reason),
            reference: omission.reference.clone(),
        })
        .collect();
    let mut groups = Vec::new();
    let mut estimated_tokens = 0u32;
    for (index, group) in plan.prepared().groups().iter().enumerate() {
        // El manifiesto estructurado refleja lo que viaja en la petición del grupo.
        let files = group
            .manifest()
            .iter()
            .map(|entry| ManifestFileView {
                id: entry.id.clone(),
                path: entry.path.clone(),
                change: change_kind(entry.kind),
                added_lines: saturating(entry.added),
                removed_lines: saturating(entry.deleted),
                truncated: entry.truncated,
                from_path: entry.old_path.clone(),
            })
            .collect();
        let tokens = saturating(group.estimated_tokens());
        estimated_tokens = estimated_tokens.saturating_add(tokens);
        groups.push(ReviewGroupView {
            index: saturating(index),
            estimated_tokens: tokens,
            files,
        });
    }
    // Mismo diff → mismo objetivo y misma clave, aunque cambien los ajustes:
    // así `retry_task` acepta el `task_input` de un plan nuevo.
    let objective = objective.unwrap_or_else(|| default_objective(patch));
    let retry_key = Some(retry_key(patch));

    let plan_id = executor.register(plan).map_err(|error| match error {
        crate::review_executor::RegisterError::Full => ReviewIpcError::PlansFull,
        crate::review_executor::RegisterError::TooManyGroups => ReviewIpcError::TooManyGroups,
    })?;
    Ok(ReviewPlanView {
        task_input: StartTaskInput {
            objective,
            payload: ReviewExecutor::payload(&plan_id),
            retry_key,
        },
        plan_id,
        expires_in_secs: saturating(limits.ttl.as_secs() as usize),
        provider: provider_name,
        model,
        prompt_version,
        destination,
        context_window,
        groups,
        omissions,
        estimated_tokens,
    })
}

fn count(value: usize, one: &str, many: &str) -> String {
    if value == 1 {
        format!("1 {one}")
    } else {
        format!("{value} {many}")
    }
}

fn omission_reason(reason: OmissionReason) -> OmissionReasonView {
    match reason {
        OmissionReason::Binary => OmissionReasonView::Binary,
        OmissionReason::Lockfile => OmissionReasonView::Lockfile,
        OmissionReason::Generated => OmissionReasonView::Generated,
        OmissionReason::Minified => OmissionReasonView::Minified,
        OmissionReason::Vendored => OmissionReasonView::Vendored,
        OmissionReason::HunkTruncated => OmissionReasonView::HunkTruncated,
        OmissionReason::OverBudget => OmissionReasonView::OverBudget,
    }
}

fn change_kind(kind: ChangeKind) -> ChangeKindView {
    match kind {
        ChangeKind::Added => ChangeKindView::Added,
        ChangeKind::Modified => ChangeKindView::Modified,
        ChangeKind::Deleted => ChangeKindView::Deleted,
        ChangeKind::Renamed => ChangeKindView::Renamed,
        ChangeKind::Copied => ChangeKindView::Copied,
    }
}

#[tauri::command]
pub async fn get_settings(
    service: State<'_, ReviewService>,
) -> Result<AppSettingsView, ReviewIpcError> {
    service.get_settings().await
}

#[tauri::command]
pub async fn set_settings(
    app: AppHandle,
    service: State<'_, ReviewService>,
    settings: AppSettings,
) -> Result<AppSettingsView, ReviewIpcError> {
    let view = service.set_settings(settings).await?;
    crate::desktop_host::language_changed(&app).await;
    Ok(view)
}

#[tauri::command]
pub async fn prepare_review(
    service: State<'_, ReviewService>,
    patch: String,
    objective: Option<String>,
) -> Result<ReviewPlanView, ReviewIpcError> {
    service.prepare(patch, objective).await
}

#[tauri::command]
pub fn discard_review_plan(service: State<'_, ReviewService>, plan_id: String) {
    service.discard(&plan_id);
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, sync::Mutex, time::Duration};

    use boetos_provider::{
        OutputMode, PROMPT_VERSION, RecordedProvider, RecordingStep,
        catalog::{CATALOG_VERSION, Catalog, CatalogEntry, CatalogMetrics, save_catalog},
    };
    use boetos_tasks::{AttemptState, MemoryRepository, TaskService, TimeLimits};
    use serde_json::{Value, json};

    use super::*;
    use crate::{contract::TaskIpcError, settings::sample, task_ipc::DesktopTasks};

    const REFERENCE: &str = "provider-1";
    const SUMMARY: &str = "El cambio actualiza la etiqueta que se muestra a los lectores. Mantiene el formato existente del texto que la rodea.";

    const PATCH: &str = "\
diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,4 @@
 fn main() {
-    old();
+    new();
+    more();
 }
diff --git a/src/a&b.rs b/src/a&b.rs
--- a/src/a&b.rs
+++ b/src/a&b.rs
@@ -1 +1 @@
-old
+new
diff --git a/Cargo.lock b/Cargo.lock
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -1 +1 @@
-old
+new
";

    /// Respuestas grabadas; recuerda la clave que recibió para comprobar el flujo.
    struct RecordedFactory {
        script: Vec<Value>,
        bearer: Mutex<Option<Option<String>>>,
    }

    impl RecordedFactory {
        fn new(script: Vec<Value>) -> Arc<Self> {
            Arc::new(Self {
                script,
                bearer: Mutex::new(None),
            })
        }
    }

    impl ProviderFactory for Arc<RecordedFactory> {
        fn build(
            &self,
            settings: &AppSettings,
            bearer: Option<&str>,
        ) -> Result<Arc<dyn ModelProvider>, ProviderError> {
            *self.bearer.lock().unwrap() = Some(bearer.map(ToOwned::to_owned));
            // Un guion nuevo por cliente: cada plan reproduce la grabación completa.
            let steps: Vec<RecordingStep> =
                serde_json::from_value(Value::Array(self.script.clone())).unwrap();
            Ok(Arc::new(RecordedProvider::from_sequence(
                "recorded-test",
                settings.context_window,
                PROMPT_VERSION,
                steps,
            )?))
        }
    }

    fn group_step(refs: &[&str]) -> Value {
        json!({
            "turn": "group",
            "reply": {
                "fragments": [json!({
                    "language": "es",
                    "summary": SUMMARY,
                    "changes": [{
                        "title": "Actualiza la etiqueta",
                        "detail": "El texto revisado se muestra en la misma posición.",
                        "refs": refs,
                    }],
                    "risks": [],
                }).to_string()],
                "usage": { "input_tokens": 100, "output_tokens": 25 },
            }
        })
    }

    struct Fixture {
        service: ReviewService,
        executor: Arc<ReviewExecutor>,
        credentials: Arc<CredentialStore>,
        factory: Arc<RecordedFactory>,
    }

    fn fixture_with(limits: PlanLimits, script: Vec<Value>) -> Fixture {
        fixture_in(limits, script, PathBuf::new())
    }

    fn fixture_in(limits: PlanLimits, script: Vec<Value>, catalog: PathBuf) -> Fixture {
        let executor = Arc::new(ReviewExecutor::new(limits));
        let credentials = Arc::new(CredentialStore::mock());
        let factory = RecordedFactory::new(script);
        let service = ReviewService::new(
            Arc::clone(&executor),
            Arc::new(MemoryRepository::default()),
            Arc::clone(&credentials),
            Arc::new(Arc::clone(&factory)),
            limits,
            catalog,
        );
        Fixture {
            service,
            executor,
            credentials,
            factory,
        }
    }

    fn fixture(script: Vec<Value>) -> Fixture {
        fixture_with(PlanLimits::default(), script)
    }

    async fn configured(fixture: &Fixture) {
        fixture.service.set_settings(sample()).await.unwrap();
    }

    fn tasks(executor: &Arc<ReviewExecutor>) -> DesktopTasks {
        let service = TaskService::new(
            Arc::new(MemoryRepository::default()),
            Arc::clone(executor) as Arc<dyn boetos_tasks::TaskExecutor>,
            TimeLimits::default(),
        );
        DesktopTasks::new(
            service,
            Arc::clone(executor),
            Arc::new(MemoryRepository::default()),
        )
    }

    async fn finished(tasks: &DesktopTasks, task_id: &str) -> boetos_tasks::Task {
        for _ in 0..500 {
            let task = tasks.service().get_task(task_id).await.unwrap().unwrap();
            if task.attempts.last().unwrap().state.is_terminal() {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("la tarea no terminó");
    }

    #[tokio::test]
    async fn prepare_returns_the_privacy_view_with_manifest_and_omissions() {
        let fixture = fixture(vec![group_step(&["F1:H1"])]);
        configured(&fixture).await;
        fixture.credentials.set(REFERENCE, "fake-key").unwrap();

        let view = fixture.service.prepare(PATCH.into(), None).await.unwrap();

        assert_eq!(view.provider, "recorded");
        assert_eq!(view.model, "recorded-test");
        assert_eq!(view.prompt_version, PROMPT_VERSION);
        assert_eq!(view.destination.kind, DestinationKind::Offline);
        assert_eq!(view.destination.endpoint, None);
        assert_eq!(view.context_window, 16_000);
        assert_eq!(view.expires_in_secs, 600);
        assert_eq!(view.groups.len(), 1);
        assert!(view.estimated_tokens > 0);
        assert_eq!(view.estimated_tokens, view.groups[0].estimated_tokens);
        let files = &view.groups[0].files;
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].id, "F1");
        assert_eq!(files[0].path, "src/main.rs");
        assert_eq!(files[0].change, ChangeKindView::Modified);
        assert_eq!((files[0].added_lines, files[0].removed_lines), (2, 1));
        assert!(!files[0].truncated);
        assert_eq!(files[1].path, "src/a&b.rs");
        assert_eq!(view.omissions.len(), 1);
        assert_eq!(view.omissions[0].path, "Cargo.lock");
        assert_eq!(view.omissions[0].reason, OmissionReasonView::Lockfile);
        // El host armó la entrada de la tarea; el id es el del plan registrado.
        assert_eq!(view.task_input.objective, "Resumen de diff: 3 archivos");
        assert_eq!(
            view.task_input.payload,
            ReviewExecutor::payload(&view.plan_id)
        );
        assert!(fixture.executor.contains(&view.plan_id));
        // La clave llegó solo al constructor del cliente y no figura en la vista.
        assert_eq!(
            *fixture.factory.bearer.lock().unwrap(),
            Some(Some("fake-key".to_owned()))
        );
        assert!(!format!("{view:?}").contains("fake-key"));
    }

    #[tokio::test]
    async fn objective_comes_from_the_user_or_the_host() {
        let fixture = fixture(vec![]);
        configured(&fixture).await;
        assert_eq!(
            fixture
                .service
                .prepare(PATCH.into(), Some("x".repeat(MAX_OBJECTIVE_BYTES + 1)))
                .await
                .unwrap_err(),
            ReviewIpcError::InvalidObjective
        );

        let view = fixture
            .service
            .prepare(PATCH.into(), Some("  Revisar el cambio  ".into()))
            .await
            .unwrap();
        assert_eq!(view.task_input.objective, "Revisar el cambio");

        let view = fixture
            .service
            .prepare(PATCH.into(), Some("   ".into()))
            .await
            .unwrap();
        assert!(view.task_input.objective.starts_with("Resumen de diff: "));
    }

    #[tokio::test]
    async fn rejects_bad_patches_and_missing_settings_without_registering_plans() {
        let fixture = fixture(vec![]);
        assert_eq!(
            fixture
                .service
                .prepare(PATCH.into(), None)
                .await
                .unwrap_err(),
            ReviewIpcError::SettingsIncomplete
        );
        configured(&fixture).await;
        for patch in ["", "   \n", "esto no es un diff"] {
            assert_eq!(
                fixture
                    .service
                    .prepare(patch.into(), None)
                    .await
                    .unwrap_err(),
                ReviewIpcError::InvalidPatch,
                "{patch:?}"
            );
        }
        let huge = "x".repeat(MAX_PATCH_BYTES + 1);
        assert_eq!(
            fixture.service.prepare(huge, None).await.unwrap_err(),
            ReviewIpcError::InvalidPatch
        );
        // Un contexto que no deja espacio para la entrada no se prepara.
        let mut tiny = sample();
        tiny.output_mode = crate::contract::OutputModeSetting::JsonText;
        tiny.context_window = 1024;
        tiny.max_completion_tokens = 1000;
        fixture.service.set_settings(tiny).await.unwrap();
        assert_eq!(
            fixture
                .service
                .prepare(PATCH.into(), None)
                .await
                .unwrap_err(),
            ReviewIpcError::ContextExceeded
        );
    }

    #[tokio::test]
    async fn invalid_settings_are_rejected_when_saved() {
        let fixture = fixture(vec![]);
        for change in [
            (|s: &mut AppSettings| s.endpoint = "http://api.example.test/v1".into())
                as fn(&mut AppSettings),
            |s| s.model = " ".into(),
            |s| s.provider_id = "No Valido".into(),
            |s| s.max_completion_tokens = s.context_window,
        ] {
            let mut settings = sample();
            change(&mut settings);
            assert_eq!(
                fixture.service.set_settings(settings).await.unwrap_err(),
                ReviewIpcError::InvalidSettings
            );
        }
        let view = fixture.service.get_settings().await.unwrap();
        assert_eq!(view.settings, None);
        assert!(!view.credential_saved);
    }

    #[tokio::test]
    async fn settings_view_reports_the_credential_without_exposing_it() {
        let fixture = fixture(vec![]);
        let view = fixture.service.set_settings(sample()).await.unwrap();
        assert_eq!(view.settings, Some(sample()));
        assert_eq!(view.credential_reference.as_deref(), Some(REFERENCE));
        assert!(!view.credential_saved);
        fixture.credentials.set(REFERENCE, "fake-key").unwrap();
        let view = fixture.service.get_settings().await.unwrap();
        assert!(view.credential_saved);
        assert!(!format!("{view:?}").contains("fake-key"));
    }

    fn catalog_entry(provider_id: &str, model: &str) -> CatalogEntry {
        CatalogEntry {
            provider_id: provider_id.into(),
            model: model.into(),
            context_window: 16_000,
            output_mode: OutputMode::JsonSchema,
            prompt_version: PROMPT_VERSION.to_owned(),
            max_completion_tokens: 2_000,
            evaluated_at: 1_700_000_000,
            metrics: CatalogMetrics {
                cases: 4,
                schema_conformance: Some(1.0),
                invented_confirmed_references: 0,
                repair_rate: Some(0.25),
                expected_file_coverage: Some(1.0),
                required_topics_literal: Some(0.9),
                forbidden_claims_found: 0,
                language_match: Some(1.0),
                judge_mean: Some(4.2),
                judge_min: Some(3),
            },
        }
    }

    fn write_catalog(path: &PathBuf, entries: Vec<CatalogEntry>) {
        save_catalog(
            std::path::Path::new(path),
            &Catalog {
                catalog_version: CATALOG_VERSION,
                entries,
            },
        )
        .unwrap();
    }

    #[tokio::test]
    async fn without_a_catalog_file_nothing_is_marked_evaluated() {
        let fixture = fixture(vec![]);
        let view = fixture.service.get_settings().await.unwrap();
        assert!(view.evaluated_models.is_empty());
        assert!(!view.model_evaluated);
        // Configurar a mano un modelo sin certificación sigue siendo posible.
        let view = fixture.service.set_settings(sample()).await.unwrap();
        assert_eq!(view.settings, Some(sample()));
        assert!(view.evaluated_models.is_empty());
        assert!(!view.model_evaluated);
    }

    #[tokio::test]
    async fn a_matching_catalog_marks_the_configured_model_evaluated() {
        let directory =
            std::env::temp_dir().join(format!("boetos-catalogo-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("modelos.json");
        write_catalog(
            &path,
            vec![
                catalog_entry("provider-1", "model-test"),
                catalog_entry("provider-1", "otro-modelo"),
            ],
        );
        let fixture = fixture_in(PlanLimits::default(), vec![], path);
        let view = fixture.service.set_settings(sample()).await.unwrap();
        assert!(view.model_evaluated);
        assert_eq!(view.evaluated_models.len(), 2);
        assert_eq!(view.evaluated_models[0].model, "model-test");
        assert_eq!(view.evaluated_models[0].metrics.cases, 4);
        // Otro modelo configurado a mano: la lista queda, pero no está certificado.
        let mut other = sample();
        other.model = "sin-certificar".into();
        let view = fixture.service.set_settings(other).await.unwrap();
        assert!(!view.model_evaluated);
        assert_eq!(view.evaluated_models.len(), 2);
        drop(fixture);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn remote_destination_requires_a_credential_and_never_touches_the_network() {
        let executor = Arc::new(ReviewExecutor::default());
        let credentials = Arc::new(CredentialStore::mock());
        let service = ReviewService::new(
            Arc::clone(&executor),
            Arc::new(MemoryRepository::default()),
            Arc::clone(&credentials),
            Arc::new(OpenAiFactory),
            PlanLimits::default(),
            PathBuf::new(),
        );
        service.set_settings(sample()).await.unwrap();
        assert_eq!(
            service.prepare(PATCH.into(), None).await.unwrap_err(),
            ReviewIpcError::AuthRequired
        );
        assert!(!executor.contains("cualquiera"));

        credentials.set(REFERENCE, "fake-key").unwrap();
        let view = service.prepare(PATCH.into(), None).await.unwrap();
        assert_eq!(view.destination.kind, DestinationKind::Remote);
        assert_eq!(
            view.destination.endpoint.as_deref(),
            Some("https://api.example.test/v1/chat/completions")
        );
        assert_eq!(view.provider, "provider-1");
        assert_eq!(view.model, "model-test");
        service.discard(&view.plan_id);
        assert!(!executor.contains(&view.plan_id));
    }

    #[tokio::test]
    async fn the_plan_store_is_bounded_and_discarding_frees_a_slot() {
        let limits = PlanLimits {
            ttl: Duration::from_secs(60),
            max_plans: 1,
        };
        // Un guion por plan: la fábrica entrega uno solo, así que reutilizamos ajustes locales.
        let executor = Arc::new(ReviewExecutor::new(limits));
        let credentials = Arc::new(CredentialStore::mock());
        let service = ReviewService::new(
            Arc::clone(&executor),
            Arc::new(MemoryRepository::default()),
            credentials,
            Arc::new(OpenAiFactory),
            limits,
            PathBuf::new(),
        );
        let mut local = sample();
        local.endpoint = "http://127.0.0.1:9/v1/chat/completions".into();
        service.set_settings(local).await.unwrap();
        let first = service.prepare(PATCH.into(), None).await.unwrap();
        assert_eq!(first.destination.kind, DestinationKind::Local);
        assert_eq!(first.expires_in_secs, 60);
        assert_eq!(
            service.prepare(PATCH.into(), None).await.unwrap_err(),
            ReviewIpcError::PlansFull
        );
        service.discard(&first.plan_id);
        service.discard("desconocido");
        assert!(service.prepare(PATCH.into(), None).await.is_ok());
    }

    #[tokio::test]
    async fn start_task_runs_a_registered_plan_to_completion_with_references() {
        let fixture = fixture(vec![group_step(&["F1:H1"])]);
        configured(&fixture).await;
        let tasks = tasks(&fixture.executor);
        let view = fixture.service.prepare(PATCH.into(), None).await.unwrap();

        let started = tasks
            .start("solicitud-1".into(), view.task_input.clone())
            .await
            .unwrap();
        let task = finished(&tasks, &started.task_id).await;

        let attempt = task.attempts.last().unwrap();
        assert_eq!(attempt.state, AttemptState::Completed, "{attempt:?}");
        let result = attempt.result.as_ref().unwrap();
        assert_eq!(result.summary, SUMMARY);
        assert_eq!(result.references[0]["id"], "F1:H1");
        assert_eq!(result.references[0]["path"], "src/main.rs");
        assert_eq!(result.omissions[0]["path"], "Cargo.lock");
        // El diff no quedó en la tarea: solo el objetivo y el resultado.
        assert!(!format!("{task:?}").contains("fn main"));

        // El plan es de un solo uso: ni reutilizarlo ni reintentar con él crean tareas.
        assert_eq!(
            tasks
                .start("solicitud-2".into(), view.task_input.clone())
                .await
                .unwrap_err(),
            TaskIpcError::InvalidInput
        );
        assert_eq!(
            tasks
                .retry(started.task_id.clone(), view.task_input.clone())
                .await
                .unwrap_err(),
            TaskIpcError::InvalidInput
        );
        assert_eq!(tasks.service().get_activity().await.unwrap().tasks.len(), 1);
    }

    #[tokio::test]
    async fn a_completed_review_reports_metadata_and_a_readable_stream() {
        let fixture = fixture(vec![group_step(&["F1:H1"])]);
        configured(&fixture).await;
        let tasks = tasks(&fixture.executor);
        let mut stream = tasks.service().subscribe_stream();
        let view = fixture.service.prepare(PATCH.into(), None).await.unwrap();
        let started = tasks
            .start("solicitud".into(), view.task_input)
            .await
            .unwrap();
        let task = finished(&tasks, &started.task_id).await;

        let attempt = task.attempts.last().unwrap();
        assert_eq!(attempt.state, AttemptState::Completed);
        let metadata = &attempt.metadata;
        assert_eq!(metadata.provider_id.as_deref(), Some("recorded"));
        assert_eq!(metadata.model.as_deref(), Some("recorded-test"));
        assert_eq!(metadata.prompt_version.as_deref(), Some(PROMPT_VERSION));
        assert_eq!(
            (metadata.input_tokens, metadata.output_tokens),
            (Some(100), Some(25))
        );
        assert!(metadata.first_token_ms.is_some());
        assert!(metadata.duration_ms.is_some());

        // El borrador proyectado por `subscribe_stream` es texto legible: sin
        // llaves, comillas ni el JSON crudo del proveedor.
        let mut draft = String::new();
        while let Ok(chunk) = stream.try_recv() {
            assert_eq!(chunk.attempt_id, started.attempt_id);
            draft.push_str(&chunk.text);
        }
        assert!(!draft.is_empty());
        for forbidden in ['{', '}', '"'] {
            assert!(
                !draft.contains(forbidden),
                "el stream contiene {forbidden:?}"
            );
        }
        assert!(!draft.contains("review_plan_id"));
    }

    #[tokio::test]
    async fn a_failed_review_still_reports_the_attempt_metadata() {
        // Respuesta mal formada sin paso de reparación: el intento falla.
        let fixture = fixture(vec![json!({
            "turn": "group",
            "reply": {
                "fragments": ["{malformed"],
                "usage": { "input_tokens": 100, "output_tokens": 25 },
            }
        })]);
        configured(&fixture).await;
        let tasks = tasks(&fixture.executor);
        let view = fixture.service.prepare(PATCH.into(), None).await.unwrap();
        let started = tasks
            .start("solicitud".into(), view.task_input)
            .await
            .unwrap();
        let task = finished(&tasks, &started.task_id).await;

        let attempt = task.attempts.last().unwrap();
        assert_eq!(attempt.state, AttemptState::Failed);
        assert_eq!(
            attempt.error_code,
            Some(boetos_tasks::ErrorCode::ProviderUnavailable)
        );
        let metadata = &attempt.metadata;
        assert_eq!(metadata.provider_id.as_deref(), Some("recorded"));
        assert_eq!(metadata.model.as_deref(), Some("recorded-test"));
        assert_eq!(metadata.prompt_version.as_deref(), Some(PROMPT_VERSION));
        assert_eq!(
            (metadata.input_tokens, metadata.output_tokens),
            (Some(100), Some(25))
        );
        assert!(metadata.first_token_ms.is_some());
        assert!(metadata.duration_ms.is_some());
    }

    #[tokio::test]
    async fn start_task_rejects_unknown_tampered_or_expired_plans_before_creating_a_task() {
        let fixture = fixture(vec![group_step(&["F1:H1"])]);
        configured(&fixture).await;
        let tasks = tasks(&fixture.executor);
        let view = fixture.service.prepare(PATCH.into(), None).await.unwrap();
        let objective = view.task_input.objective.clone();
        let with = |payload: Value| StartTaskInput {
            objective: objective.clone(),
            payload,
            retry_key: None,
        };
        let id = view.plan_id.as_str();
        for payload in [
            ReviewExecutor::payload("desconocido"),
            json!({ "review_plan_id": id, "acknowledged_destination": false }),
            json!({ "review_plan_id": id }),
            json!({ "review_plan_id": id, "acknowledged_destination": true, "extra": 1 }),
            json!({ "review_plan_id": 7, "acknowledged_destination": true }),
            json!("texto"),
            json!({}),
        ] {
            assert_eq!(
                tasks
                    .start("solicitud".into(), with(payload.clone()))
                    .await
                    .unwrap_err(),
                TaskIpcError::InvalidInput,
                "{payload}"
            );
        }
        assert!(
            tasks
                .service()
                .get_activity()
                .await
                .unwrap()
                .tasks
                .is_empty()
        );
        // El plan sigue vigente: los rechazos no lo consumen.
        assert!(fixture.executor.contains(&view.plan_id));

        let expiring = PlanLimits {
            ttl: Duration::ZERO,
            max_plans: 4,
        };
        let fixture = fixture_with(expiring, vec![group_step(&["F1:H1"])]);
        configured(&fixture).await;
        let tasks = self::tasks(&fixture.executor);
        let view = fixture.service.prepare(PATCH.into(), None).await.unwrap();
        assert_eq!(
            tasks
                .start("solicitud".into(), view.task_input)
                .await
                .unwrap_err(),
            TaskIpcError::InvalidInput
        );
        assert!(
            tasks
                .service()
                .get_activity()
                .await
                .unwrap()
                .tasks
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_null_payload_still_runs_the_simulator() {
        let executor = Arc::new(ReviewExecutor::default());
        let tasks = tasks(&executor);
        let started = tasks
            .start("demo".into(), StartTaskInput::new("Demostración"))
            .await
            .unwrap();
        let task = finished(&tasks, &started.task_id).await;
        assert_eq!(task.attempts.last().unwrap().state, AttemptState::Completed);
    }

    #[tokio::test]
    async fn the_same_diff_can_be_retried_with_a_new_plan_even_if_settings_change() {
        let fixture = fixture(vec![group_step(&["F1:H1"])]);
        configured(&fixture).await;
        let tasks = tasks(&fixture.executor);
        let first = fixture.service.prepare(PATCH.into(), None).await.unwrap();
        let key = first.task_input.retry_key.clone().unwrap();
        assert!(key.starts_with("review:") && key.len() <= 200);
        let started = tasks
            .start("solicitud".into(), first.task_input.clone())
            .await
            .unwrap();
        finished(&tasks, &started.task_id).await;

        // Otros ajustes (otro contexto, otro modelo) y un plan nuevo del mismo diff.
        let mut changed = sample();
        changed.context_window = 20_000;
        changed.model = "otro-modelo".into();
        fixture.service.set_settings(changed).await.unwrap();
        let second = fixture.service.prepare(PATCH.into(), None).await.unwrap();
        assert_ne!(second.plan_id, first.plan_id);
        assert_eq!(second.task_input.objective, first.task_input.objective);
        assert_eq!(second.task_input.retry_key, first.task_input.retry_key);

        // Un diff distinto no puede reintentar la tarea original.
        let other = format!(
            "{PATCH}diff --git a/z.txt b/z.txt\n--- a/z.txt\n+++ b/z.txt\n@@ -1 +1 @@\n-a\n+b\n"
        );
        let different = fixture.service.prepare(other, None).await.unwrap();
        assert_eq!(
            tasks
                .retry(started.task_id.clone(), different.task_input)
                .await
                .unwrap_err(),
            TaskIpcError::RetryInputMismatch
        );

        let retried = tasks
            .retry(started.task_id.clone(), second.task_input)
            .await
            .unwrap();
        assert_eq!(retried.task_id, started.task_id);
        let task = finished(&tasks, &started.task_id).await;
        assert_eq!(task.attempts.len(), 2);
        assert_eq!(task.attempts[1].state, AttemptState::Completed);
    }

    #[tokio::test]
    async fn renames_show_the_previous_path_from_the_structured_manifest() {
        let fixture = fixture(vec![]);
        configured(&fixture).await;
        let patch = "diff --git a/old.rs b/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to new.rs\n";
        let view = fixture.service.prepare(patch.into(), None).await.unwrap();
        let file = &view.groups[0].files[0];
        assert_eq!(file.change, ChangeKindView::Renamed);
        assert_eq!(file.path, "new.rs");
        assert_eq!(file.from_path.as_deref(), Some("old.rs"));
        assert_eq!((file.added_lines, file.removed_lines), (0, 0));
        assert!(!file.truncated);
        assert_eq!(view.task_input.objective, "Resumen de diff: 1 archivo");
    }
}
