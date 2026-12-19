//! Perfiles del coordinador y catálogo MCP/skills (fase 5, solo panel).
//!
//! El panel administra perfiles (crear, actualizar, borrar) y administra las
//! asignaciones del catálogo: listar ítems, asignar a un perfil y revocar (por
//! perfil o global). La validación vive en el host: cada creación o
//! actualización se valida contra el catálogo evaluado (`modelos.json`), de
//! modo que solo se admiten pares provider+model evaluados y niveles de
//! razonamiento que el catálogo declare; nada se inventa aquí. Asignar y
//! consultar ítems exige un titular real y vigente: un predefinido conocido
//! solo existe mientras el catálogo permita derivarlo, y un perfil guardado
//! con modelo retirado (o vencido) deja de recibir asignaciones nuevas, lo
//! que se comprueba con `select_profile`. La baja y la revocación no llevan
//! esa validación: siempre deben poder ejecutarse. El tiempo lo mide el reloj
//! del host y, si el reloj falla, la operación aborta antes de mutar. Los
//! perfiles predefinidos no se guardan: se derivan al listar, anclados al
//! primer modelo del catálogo. Las asignaciones nunca se heredan al reutilizar
//! un id (lo garantiza la persistencia). Ningún comando de este grupo acepta ni
//! devuelve secretos.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use boetos_provider::catalog::load_catalog;
use boetos_tasks::{
    CatalogItem, CatalogKind, ModelOption, PREDEFINED_DEEP_ID, PREDEFINED_FAST_ID, Profile,
    ProfileCatalogStore, ProfileKind, RESERVED_PREFIX, ReasoningLevel, RepositoryError, is_item_id,
    is_profile_id, predefined_profiles,
};
use tauri::{AppHandle, Manager, State};

use crate::{
    contract::{
        CatalogItemView, CatalogKindView, ProfileInput, ProfileIpcError, ProfileKindView,
        ProfileModelOptionView, ProfileView, ProfilesView, ReasoningLevelView, RevokedItemView,
        RevokedItemsView,
    },
    data_dir,
};

/// Tope de nombre, proveedor y modelo (coincide con los textos del host).
const MAX_TEXT_CHARS: usize = 200;

/// Segundos Unix actuales; el reloj por defecto del servicio. Falla en lugar
/// de inventar una época: con `0` todo vencimiento pasaría por futuro.
fn system_now() -> Result<u64, ProfileIpcError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .map_err(|_| ProfileIpcError::Storage)
}

pub struct ProfileService {
    /// El mismo almacén persistente de las tareas (SQLite; memoria en pruebas).
    store: Arc<dyn ProfileCatalogStore>,
    /// Catálogo local de modelos evaluados (`modelos.json`); define lo admisible.
    models: PathBuf,
    /// Segundos Unix actuales; inyectable para pruebas deterministas. Un reloj
    /// que falla aborta la operación antes de tocar el almacén.
    clock: Box<dyn Fn() -> Result<u64, ProfileIpcError> + Send + Sync>,
}

/// Mismo repositorio SQLite compartido con las tareas y las conversaciones.
pub fn setup(
    app: &AppHandle,
    store: Arc<boetos_tasks::SqliteRepository>,
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = data_dir::resolve(app)?;
    std::fs::create_dir_all(&directory)?;
    app.manage(ProfileService::new(store, directory.join("modelos.json")));
    Ok(())
}

impl From<RepositoryError> for ProfileIpcError {
    fn from(error: RepositoryError) -> Self {
        match error {
            RepositoryError::RequestConflict => Self::RequestConflict,
            RepositoryError::NotFound => Self::NotFound,
            RepositoryError::InvalidInput => Self::InvalidInput,
            _ => Self::Storage,
        }
    }
}

/// La lectura de `modelos.json` es de disco: fuera de los hilos del runtime async.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ProfileIpcError> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|_| ProfileIpcError::Storage)
}

impl ProfileService {
    pub(crate) fn new(store: Arc<dyn ProfileCatalogStore>, models: PathBuf) -> Self {
        Self {
            store,
            models,
            clock: Box::new(system_now),
        }
    }

    /// Reloj fijo para pruebas: `now` no avanza solo. El cierre entrega el
    /// resultado completo para poder inyectar también un reloj roto.
    #[cfg(test)]
    fn with_clock(
        store: Arc<dyn ProfileCatalogStore>,
        models: PathBuf,
        clock: Box<dyn Fn() -> Result<u64, ProfileIpcError> + Send + Sync>,
    ) -> Self {
        Self {
            store,
            models,
            clock,
        }
    }

    /// Segundos Unix del host. Un fallo del reloj es `Storage` y el llamador
    /// debe abortar antes de mutar nada.
    fn now(&self) -> Result<u64, ProfileIpcError> {
        (self.clock)()
    }

    /// Opciones admisibles según el catálogo evaluado. Sin archivo (o con uno
    /// inválido) la lista queda vacía: ningún perfil nuevo resulta admisible y
    /// no se derivan predefinidos — lo seguro mientras el catálogo no esté.
    async fn model_options(&self) -> Result<Vec<ModelOption>, ProfileIpcError> {
        let path = self.models.clone();
        blocking(move || load_model_options(&path)).await
    }

    pub(crate) async fn list(&self) -> Result<ProfilesView, ProfileIpcError> {
        let now = self.now()?;
        let options = self.model_options().await?;
        let persisted = self.store.list_profiles(now).await?;
        // Predefinidos primero, anclados al primer modelo evaluado; los ids
        // colisionan con los creados por el coordinador solo porque esos ids
        // están reservados en la validación.
        let mut profiles: Vec<ProfileView> = options
            .first()
            .map(predefined_profiles)
            .unwrap_or_default()
            .iter()
            .map(profile_view)
            .collect();
        profiles.extend(persisted.iter().map(profile_view));
        Ok(ProfilesView {
            profiles,
            options: options.iter().map(option_view).collect(),
        })
    }

    pub(crate) async fn create(&self, input: ProfileInput) -> Result<ProfileView, ProfileIpcError> {
        // El reloj va primero: si falla, nada se guarda.
        let now = self.now()?;
        let profile = self.clean_input(input)?;
        let options = self.model_options().await?;
        self.store.add_profile(&profile, &options, now).await?;
        Ok(profile_view(&profile))
    }

    pub(crate) async fn update(
        &self,
        id: String,
        input: ProfileInput,
    ) -> Result<ProfileView, ProfileIpcError> {
        // El reloj va primero: si falla, nada se guarda.
        let now = self.now()?;
        let profile = self.clean_input(input)?;
        // La identidad es inmutable: el reemplazo debe llevar el mismo id que
        // el perfil a actualizar (el repositorio lo vuelve a exigir).
        if profile.id != id {
            return Err(ProfileIpcError::InvalidInput);
        }
        let options = self.model_options().await?;
        self.store
            .update_profile(&id, &profile, &options, now)
            .await?;
        Ok(profile_view(&profile))
    }

    pub(crate) async fn delete(&self, id: String) -> Result<(), ProfileIpcError> {
        require_profile_id(&id)?;
        // Los predefinidos existen (se derivan) pero no se borran: es una regla
        // incumplida, no un id desconocido.
        if id.starts_with(RESERVED_PREFIX) {
            return Err(ProfileIpcError::InvalidInput);
        }
        Ok(self.store.remove_profile(&id).await?)
    }

    pub(crate) async fn catalog(&self) -> Result<Vec<CatalogItemView>, ProfileIpcError> {
        let items = self.store.catalog_items().await?;
        Ok(items.iter().map(item_view).collect())
    }

    pub(crate) async fn effective(
        &self,
        profile_id: String,
    ) -> Result<Vec<CatalogItemView>, ProfileIpcError> {
        require_profile_id(&profile_id)?;
        // El vencimiento lo mide el reloj del host; la UI no aporta tiempo.
        let now = self.now()?;
        let options = self.model_options().await?;
        ensure_assignable(&profile_id, &options, &self.store, now).await?;
        let items = self.store.effective_items(&profile_id, now).await?;
        Ok(items.iter().map(item_view).collect())
    }

    pub(crate) async fn assign(
        &self,
        profile_id: String,
        item_id: String,
    ) -> Result<(), ProfileIpcError> {
        require_profile_id(&profile_id)?;
        require_item_id(&item_id)?;
        // El reloj del host decide la poda de temporales vencidos en la
        // asignación; nunca un dato enviado por la UI.
        let now = self.now()?;
        let options = self.model_options().await?;
        ensure_assignable(&profile_id, &options, &self.store, now).await?;
        Ok(self.store.assign_item(&profile_id, &item_id, now).await?)
    }

    pub(crate) async fn revoke(
        &self,
        profile_id: String,
        item_id: String,
    ) -> Result<RevokedItemView, ProfileIpcError> {
        require_profile_id(&profile_id)?;
        require_item_id(&item_id)?;
        let revoked = self.store.revoke_item(&profile_id, &item_id).await?;
        Ok(RevokedItemView { revoked })
    }

    pub(crate) async fn revoke_everywhere(
        &self,
        item_id: String,
    ) -> Result<RevokedItemsView, ProfileIpcError> {
        require_item_id(&item_id)?;
        let revoked = self.store.revoke_item_everywhere(&item_id).await?;
        Ok(RevokedItemsView {
            revoked: u32::try_from(revoked).unwrap_or(u32::MAX),
        })
    }

    /// Valida la entrada del panel y la vuelve canónica (textos recortados).
    /// Las reglas de catálogo y vencimiento las aplica el repositorio con el
    /// mismo criterio del dominio; aquí se rechaza lo que ni siquiera tiene
    /// forma de perfil, para no degradar a `Storage` errores evitables.
    fn clean_input(&self, input: ProfileInput) -> Result<Profile, ProfileIpcError> {
        require_profile_id(&input.id)?;
        if input.id.starts_with(RESERVED_PREFIX) {
            return Err(ProfileIpcError::InvalidInput);
        }
        let kind = match input.kind {
            ProfileKindView::Permanent => ProfileKind::Permanent,
            ProfileKindView::Temporary => ProfileKind::Temporary,
            // Los predefinidos se derivan: nunca se crean ni se actualizan.
            ProfileKindView::Predefined => return Err(ProfileIpcError::InvalidInput),
        };
        let (prompt, expires_at) = match kind {
            ProfileKind::Temporary => {
                let prompt = match input.prompt.as_deref().map(str::trim) {
                    Some(prompt) if !prompt.is_empty() => Some(prompt.to_owned()),
                    _ => return Err(ProfileIpcError::InvalidInput),
                };
                // El repositorio exige, además, estrictamente futuro.
                let expires_at = input.expires_at.ok_or(ProfileIpcError::InvalidInput)?;
                (prompt, Some(expires_at))
            }
            // En un permanente ni el prompt ni el vencimiento aplican:
            // CUALQUIER prompt presente se rechaza, también el vacío o en
            // blanco — exactamente como el dominio (`validate` en profiles.rs).
            _ => {
                if input.prompt.is_some() || input.expires_at.is_some() {
                    return Err(ProfileIpcError::InvalidInput);
                }
                (None, None)
            }
        };
        Ok(Profile {
            id: input.id,
            name: clean_text(input.name)?,
            kind,
            provider_id: clean_text(input.provider_id)?,
            model: clean_text(input.model)?,
            reasoning: match input.reasoning {
                ReasoningLevelView::Low => ReasoningLevel::Low,
                ReasoningLevelView::Medium => ReasoningLevel::Medium,
                ReasoningLevelView::High => ReasoningLevel::High,
            },
            prompt,
            expires_at,
        })
    }
}

/// El id de un perfil referenciado (baja, efectivos, asignación, revocación)
/// debe cumplir el predicado de forma del dominio ([`is_profile_id`],
/// 1..=100 ASCII `[a-z0-9_-]`, sin normalizar): el mismo que admitió el alta.
fn require_profile_id(id: &str) -> Result<(), ProfileIpcError> {
    if is_profile_id(id) {
        Ok(())
    } else {
        Err(ProfileIpcError::InvalidInput)
    }
}

/// El id de un ítem debe cumplir el predicado de forma del dominio
/// ([`is_item_id`]: no vacío, sin espacios, hasta 200 caracteres Unicode),
/// el mismo que admite el registro: nada registrable resulta irrevocable.
fn require_item_id(id: &str) -> Result<(), ProfileIpcError> {
    if is_item_id(id) {
        Ok(())
    } else {
        Err(ProfileIpcError::InvalidInput)
    }
}

/// Los dos predefinidos del dominio (constantes compartidas, no literales
/// propios). Nombran a titulares reales solo mientras el host los derive.
fn is_known_predefined(id: &str) -> bool {
    id == PREDEFINED_FAST_ID || id == PREDEFINED_DEEP_ID
}

/// Valida que `profile_id` pueda recibir asignaciones nuevas a `now` con el
/// catálogo vigente. Un predefinido solo existe si el host lo deriva: sin
/// catálogo disponible su id no nombra a nadie (`NotFound`). Un perfil
/// guardado debe seguir admisible según `select_profile`: un modelo retirado
/// del catálogo, un nivel de razonamiento no declarado o un temporal vencido
/// dejan de recibir permisos nuevos (`NotFound` si es desconocido). La baja y
/// la revocación no pasan por aquí: siempre deben poder ejecutarse.
async fn ensure_assignable(
    profile_id: &str,
    options: &[ModelOption],
    store: &Arc<dyn ProfileCatalogStore>,
    now: u64,
) -> Result<(), ProfileIpcError> {
    if is_known_predefined(profile_id) {
        if options.is_empty() {
            return Err(ProfileIpcError::NotFound);
        }
        return Ok(());
    }
    store.select_profile(profile_id, options, now).await?;
    Ok(())
}

/// Texto con contenido tras recortar y dentro del tope; devuelve el recortado.
fn clean_text(text: String) -> Result<String, ProfileIpcError> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_TEXT_CHARS {
        return Err(ProfileIpcError::InvalidInput);
    }
    Ok(trimmed.to_owned())
}

/// Lee `modelos.json` y deriva las opciones de perfiles. La evaluación aún no
/// registra niveles de razonamiento: cada opción declara únicamente `Medium`
/// como representación del comportamiento por defecto del modelo —las llamadas
/// de hoy no llevan override de razonamiento—, sin afirmar un soporte
/// explícito certificado. Pedir otro nivel se rechaza hasta que el catálogo lo
/// reconozca. Cualquier modelo de la lista es de una evaluación real
/// certificada (`load_catalog` es estricta); nada se agrega a mano.
pub(crate) fn load_model_options(path: &Path) -> Vec<ModelOption> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            eprintln!(
                "Boetos: no se pudo leer el catálogo de modelos ({}): {error}",
                path.display()
            );
            return Vec::new();
        }
    };
    match load_catalog(&bytes) {
        Ok(catalog) => catalog
            .entries
            .into_iter()
            .map(|entry| ModelOption {
                provider_id: entry.provider_id,
                model: entry.model,
                reasoning: vec![ReasoningLevel::Medium],
            })
            .collect(),
        Err(error) => {
            eprintln!(
                "Boetos: catálogo de modelos inválido ({}), se ignora: {error}",
                path.display()
            );
            Vec::new()
        }
    }
}

fn profile_view(profile: &Profile) -> ProfileView {
    ProfileView {
        id: profile.id.clone(),
        name: profile.name.clone(),
        kind: match profile.kind {
            ProfileKind::Predefined => ProfileKindView::Predefined,
            ProfileKind::Permanent => ProfileKindView::Permanent,
            ProfileKind::Temporary => ProfileKindView::Temporary,
        },
        provider_id: profile.provider_id.clone(),
        model: profile.model.clone(),
        reasoning: match profile.reasoning {
            ReasoningLevel::Low => ReasoningLevelView::Low,
            ReasoningLevel::Medium => ReasoningLevelView::Medium,
            ReasoningLevel::High => ReasoningLevelView::High,
        },
        prompt: profile.prompt.clone(),
        expires_at: profile.expires_at,
    }
}

fn option_view(option: &ModelOption) -> ProfileModelOptionView {
    ProfileModelOptionView {
        provider_id: option.provider_id.clone(),
        model: option.model.clone(),
        reasoning: option
            .reasoning
            .iter()
            .map(|level| match level {
                ReasoningLevel::Low => ReasoningLevelView::Low,
                ReasoningLevel::Medium => ReasoningLevelView::Medium,
                ReasoningLevel::High => ReasoningLevelView::High,
            })
            .collect(),
    }
}

fn item_view(item: &CatalogItem) -> CatalogItemView {
    CatalogItemView {
        id: item.id.clone(),
        name: item.name.clone(),
        kind: match item.kind {
            CatalogKind::McpServer => CatalogKindView::McpServer,
            CatalogKind::Skill => CatalogKindView::Skill,
        },
        version: item.version.clone(),
        read_only: item.read_only,
    }
}

#[tauri::command]
pub async fn list_profiles(
    service: State<'_, ProfileService>,
) -> Result<ProfilesView, ProfileIpcError> {
    service.list().await
}

#[tauri::command]
pub async fn create_profile(
    service: State<'_, ProfileService>,
    profile: ProfileInput,
) -> Result<ProfileView, ProfileIpcError> {
    service.create(profile).await
}

#[tauri::command]
pub async fn update_profile(
    service: State<'_, ProfileService>,
    id: String,
    profile: ProfileInput,
) -> Result<ProfileView, ProfileIpcError> {
    service.update(id, profile).await
}

#[tauri::command]
pub async fn delete_profile(
    service: State<'_, ProfileService>,
    id: String,
) -> Result<(), ProfileIpcError> {
    service.delete(id).await
}

#[tauri::command]
pub async fn list_catalog(
    service: State<'_, ProfileService>,
) -> Result<Vec<CatalogItemView>, ProfileIpcError> {
    service.catalog().await
}

#[tauri::command]
pub async fn effective_catalog_items(
    service: State<'_, ProfileService>,
    profile_id: String,
) -> Result<Vec<CatalogItemView>, ProfileIpcError> {
    service.effective(profile_id).await
}

#[tauri::command]
pub async fn assign_catalog_item(
    service: State<'_, ProfileService>,
    profile_id: String,
    item_id: String,
) -> Result<(), ProfileIpcError> {
    service.assign(profile_id, item_id).await
}

#[tauri::command]
pub async fn revoke_catalog_item(
    service: State<'_, ProfileService>,
    profile_id: String,
    item_id: String,
) -> Result<RevokedItemView, ProfileIpcError> {
    service.revoke(profile_id, item_id).await
}

#[tauri::command]
pub async fn revoke_catalog_item_everywhere(
    service: State<'_, ProfileService>,
    item_id: String,
) -> Result<RevokedItemsView, ProfileIpcError> {
    service.revoke_everywhere(item_id).await
}

#[cfg(test)]
mod tests {
    use std::{
        path::Path,
        sync::{Arc, Mutex},
    };

    use boetos_provider::{
        OutputMode,
        catalog::{CATALOG_VERSION, Catalog, CatalogEntry, CatalogMetrics, save_catalog},
    };
    use boetos_tasks::{
        CatalogRepository, MAX_ITEM_ID_CHARS, MAX_PROFILE_ID_CHARS, MemoryRepository,
        ProfileRepository,
    };
    use serde_json::json;

    use super::*;

    const NOW: u64 = 1_000;

    /// Almacén en memoria y catálogo de modelos en un directorio temporal:
    /// ninguna prueba toca disco del usuario ni red.
    struct Fixture {
        service: ProfileService,
        store: Arc<MemoryRepository>,
        models: PathBuf,
        clock: Arc<Mutex<u64>>,
    }

    fn entry(provider_id: &str, model: &str) -> CatalogEntry {
        CatalogEntry {
            provider_id: provider_id.into(),
            model: model.into(),
            context_window: 16_000,
            output_mode: OutputMode::JsonSchema,
            prompt_version: boetos_provider::PROMPT_VERSION.to_owned(),
            max_completion_tokens: 2_000,
            evaluated_at: 1_700_000_000,
            metrics: CatalogMetrics {
                cases: 4,
                schema_conformance: Some(1.0),
                invented_confirmed_references: 0,
                repair_rate: Some(0.0),
                expected_file_coverage: Some(1.0),
                required_topics_literal: Some(1.0),
                forbidden_claims_found: 0,
                language_match: Some(1.0),
                judge_mean: Some(4.5),
                judge_min: Some(4),
            },
        }
    }

    fn write_models(path: &Path, entries: Vec<CatalogEntry>) {
        save_catalog(
            path,
            &Catalog {
                catalog_version: CATALOG_VERSION,
                entries,
            },
        )
        .unwrap();
    }

    fn fixture_with_models(models: PathBuf) -> Fixture {
        let store = Arc::new(MemoryRepository::default());
        let clock = Arc::new(Mutex::new(NOW));
        let clock_for_closure = Arc::clone(&clock);
        let service = ProfileService::with_clock(
            Arc::clone(&store) as Arc<dyn ProfileCatalogStore>,
            models.clone(),
            Box::new(move || -> Result<u64, ProfileIpcError> {
                Ok(*clock_for_closure
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner))
            }),
        );
        Fixture {
            service,
            store,
            models,
            clock,
        }
    }

    /// Servicio con reloj roto: `now` siempre falla, como un reloj del sistema
    /// inservible. Nada debe mutar cuando el tiempo no se puede medir.
    fn fixture_with_dead_clock(models: PathBuf) -> (ProfileService, Arc<MemoryRepository>) {
        let store = Arc::new(MemoryRepository::default());
        let service = ProfileService::with_clock(
            Arc::clone(&store) as Arc<dyn ProfileCatalogStore>,
            models,
            Box::new(|| Err(ProfileIpcError::Storage)),
        );
        (service, store)
    }

    fn fixture() -> Fixture {
        let directory =
            std::env::temp_dir().join(format!("boetos-perfiles-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let models = directory.join("modelos.json");
        write_models(
            &models,
            vec![
                entry("proveedor-1", "model-a"),
                entry("proveedor-2", "model-b"),
            ],
        );
        fixture_with_models(models)
    }

    fn permanent(id: &str) -> ProfileInput {
        ProfileInput {
            id: id.into(),
            name: "Revisor".into(),
            kind: ProfileKindView::Permanent,
            provider_id: "proveedor-1".into(),
            model: "model-a".into(),
            reasoning: ReasoningLevelView::Medium,
            prompt: None,
            expires_at: None,
        }
    }

    fn temporary(id: &str, expires_at: u64) -> ProfileInput {
        ProfileInput {
            kind: ProfileKindView::Temporary,
            prompt: Some("Revisá solo el diff adjunto.".into()),
            expires_at: Some(expires_at),
            ..permanent(id)
        }
    }

    async fn seed_item(store: &MemoryRepository, id: &str, kind: CatalogKind) {
        store
            .register_item(&CatalogItem {
                id: id.into(),
                name: id.into(),
                kind,
                version: "1.0.0".into(),
                read_only: kind == CatalogKind::McpServer,
            })
            .await
            .unwrap();
    }

    fn advance(fixture: &Fixture, seconds: u64) {
        *fixture.clock.lock().unwrap() = NOW + seconds;
    }

    /// Los ids referenciados se separan por clase: el de perfil lleva el
    /// formato estricto del alta (1..=100 ASCII), sin normalizar.
    #[test]
    fn referenced_profile_ids_keep_the_strict_format() {
        assert!(require_profile_id(PREDEFINED_FAST_ID).is_ok());
        assert!(require_profile_id("p1").is_ok());
        // Sin normalizar: con espacios, de forma inválida.
        assert_eq!(
            require_profile_id(" p1 "),
            Err(ProfileIpcError::InvalidInput)
        );
        assert_eq!(
            require_profile_id("   "),
            Err(ProfileIpcError::InvalidInput)
        );
        assert_eq!(require_profile_id(""), Err(ProfileIpcError::InvalidInput));
        assert_eq!(
            require_profile_id("Con Mayúsculas"),
            Err(ProfileIpcError::InvalidInput)
        );
        assert_eq!(
            require_profile_id(&"a".repeat(MAX_PROFILE_ID_CHARS + 1)),
            Err(ProfileIpcError::InvalidInput)
        );
        assert!(require_profile_id(&"a".repeat(MAX_PROFILE_ID_CHARS)).is_ok());
    }

    /// El id de ítem no se normaliza (los espacios, externos o internos, son
    /// error de forma) y se mide en caracteres Unicode, no en bytes.
    #[test]
    fn referenced_item_ids_are_not_normalized_and_count_unicode_chars() {
        assert!(require_item_id("fs-mcp").is_ok());
        assert_eq!(
            require_item_id("  fs-mcp  "),
            Err(ProfileIpcError::InvalidInput)
        );
        assert_eq!(
            require_item_id("fs mcp"),
            Err(ProfileIpcError::InvalidInput)
        );
        assert_eq!(require_item_id("   "), Err(ProfileIpcError::InvalidInput));
        assert_eq!(require_item_id(""), Err(ProfileIpcError::InvalidInput));
        // 200 caracteres multibyte entran; 201 no (se cuentan caracteres).
        let multibyte = "é";
        assert!(require_item_id(&multibyte.repeat(MAX_ITEM_ID_CHARS)).is_ok());
        assert_eq!(
            require_item_id(&multibyte.repeat(MAX_ITEM_ID_CHARS + 1)),
            Err(ProfileIpcError::InvalidInput)
        );
    }

    #[tokio::test]
    async fn list_merges_predefined_persisted_and_options() {
        let fixture = fixture();

        let view = fixture.service.list().await.unwrap();
        // Predefinidos derivados del primer modelo evaluado, sin persistidos.
        assert_eq!(view.profiles.len(), 2);
        assert_eq!(view.profiles[0].id, PREDEFINED_FAST_ID);
        assert_eq!(view.profiles[1].id, PREDEFINED_DEEP_ID);
        for profile in &view.profiles {
            assert_eq!(profile.kind, ProfileKindView::Predefined);
            assert_eq!(
                (profile.provider_id.as_str(), profile.model.as_str()),
                ("proveedor-1", "model-a")
            );
            // La evaluación no registra niveles: Medium representa el
            // comportamiento por defecto del modelo, sin soporte declarado.
            assert_eq!(profile.reasoning, ReasoningLevelView::Medium);
        }
        assert_eq!(view.options.len(), 2);
        assert_eq!(view.options[0].provider_id, "proveedor-1");
        assert_eq!(view.options[0].model, "model-a");
        assert_eq!(view.options[0].reasoning, vec![ReasoningLevelView::Medium]);
        assert_eq!(view.options[1].model, "model-b");

        fixture.service.create(permanent("p1")).await.unwrap();
        fixture
            .service
            .create(temporary("t1", NOW + 100))
            .await
            .unwrap();
        let view = fixture.service.list().await.unwrap();
        assert_eq!(view.profiles.len(), 4);
        assert_eq!(view.profiles[2].id, "p1");
        assert_eq!(view.profiles[2].kind, ProfileKindView::Permanent);
        assert_eq!(view.profiles[3].id, "t1");
        assert_eq!(view.profiles[3].expires_at, Some(NOW + 100));

        // Un temporal vencido desaparece del listado y su id queda libre.
        advance(&fixture, 100);
        let view = fixture.service.list().await.unwrap();
        assert_eq!(view.profiles.len(), 3);
        assert!(view.profiles.iter().all(|p| p.id != "t1"));
        fixture
            .service
            .create(temporary("t1", NOW + 300))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn create_validates_input_and_maps_errors() {
        let fixture = fixture();
        let blank_name = ProfileInput {
            name: "   ".into(),
            ..permanent("ok")
        };
        let stray_expires = ProfileInput {
            expires_at: Some(NOW + 100),
            ..permanent("ok")
        };
        let stray_prompt = ProfileInput {
            prompt: Some("no aplica".into()),
            ..permanent("ok")
        };
        let silent_temporary = ProfileInput {
            prompt: None,
            ..temporary("ok", NOW + 100)
        };
        let past_temporary = temporary("ok", NOW);
        let unevaluated = ProfileInput {
            model: "sin-evaluar".into(),
            ..permanent("ok")
        };
        let unsupported = ProfileInput {
            reasoning: ReasoningLevelView::High,
            ..permanent("ok")
        };
        let predefined_id = ProfileInput {
            id: PREDEFINED_FAST_ID.into(),
            ..permanent(PREDEFINED_FAST_ID)
        };
        for bad in [
            ProfileInput {
                id: "Con Mayúsculas".into(),
                ..permanent("Con Mayúsculas")
            },
            ProfileInput {
                id: "con espacio".into(),
                ..permanent("con espacio")
            },
            ProfileInput {
                id: "".into(),
                ..permanent("")
            },
            ProfileInput {
                id: "a".repeat(MAX_PROFILE_ID_CHARS + 1),
                ..permanent("a".repeat(MAX_PROFILE_ID_CHARS + 1).as_str())
            },
            blank_name,
            ProfileInput {
                kind: ProfileKindView::Predefined,
                ..permanent("ok")
            },
            stray_expires,
            stray_prompt,
            silent_temporary,
            past_temporary,
            ProfileInput {
                expires_at: None,
                ..temporary("ok", NOW + 100)
            },
            unevaluated,
            unsupported,
            predefined_id,
        ] {
            assert_eq!(
                fixture.service.create(bad.clone()).await.unwrap_err(),
                ProfileIpcError::InvalidInput,
                "{:?}",
                bad.id
            );
        }
        // El id reservado se rechaza aunque la entrada pretenda otra clase.
        assert_eq!(
            fixture
                .service
                .create(ProfileInput {
                    id: format!("{RESERVED_PREFIX}x"),
                    ..permanent(format!("{RESERVED_PREFIX}x").as_str())
                })
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );

        // El nombre se guarda recortado y la vista devuelta es la canónica.
        let view = fixture
            .service
            .create(ProfileInput {
                name: "  Revisor fino  ".into(),
                ..permanent("p1")
            })
            .await
            .unwrap();
        assert_eq!(view.name, "Revisor fino");
        assert_eq!(view.kind, ProfileKindView::Permanent);
        assert_eq!(view.prompt, None);

        // Un id ya usado conflictúa; el perfil previo queda intacto.
        assert_eq!(
            fixture.service.create(permanent("p1")).await.unwrap_err(),
            ProfileIpcError::RequestConflict
        );
        let view = fixture.service.list().await.unwrap();
        assert_eq!(view.profiles.len(), 3);
    }

    #[tokio::test]
    async fn update_rejects_identity_kind_and_unknown_changes() {
        let fixture = fixture();
        fixture.service.create(permanent("p1")).await.unwrap();

        // Cambiar la identidad (id distinto) se rechaza.
        assert_eq!(
            fixture
                .service
                .update("p1".into(), permanent("otro"))
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );
        // Los predefinidos no se actualizan (son inmutables, aunque existan).
        assert_eq!(
            fixture
                .service
                .update(PREDEFINED_FAST_ID.into(), permanent(PREDEFINED_FAST_ID),)
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );
        // Un id válido pero desconocido sí es NotFound.
        assert_eq!(
            fixture
                .service
                .update("desconocido".into(), permanent("desconocido"))
                .await
                .unwrap_err(),
            ProfileIpcError::NotFound
        );
        // Cambiar la clase tampoco.
        assert_eq!(
            fixture
                .service
                .update("p1".into(), temporary("p1", NOW + 100))
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );

        // Un cambio legítimo de modelo (evaluado) y nombre prospera.
        let view = fixture
            .service
            .update(
                "p1".into(),
                ProfileInput {
                    name: "Revisor profundo".into(),
                    provider_id: "proveedor-2".into(),
                    model: "model-b".into(),
                    ..permanent("p1")
                },
            )
            .await
            .unwrap();
        assert_eq!(view.name, "Revisor profundo");
        assert_eq!(
            (view.provider_id.as_str(), view.model.as_str()),
            ("proveedor-2", "model-b")
        );

        // Un temporal puede renovar su vencimiento, siempre futuro.
        fixture
            .service
            .create(temporary("t1", NOW + 100))
            .await
            .unwrap();
        let view = fixture
            .service
            .update("t1".into(), temporary("t1", NOW + 500))
            .await
            .unwrap();
        assert_eq!(view.expires_at, Some(NOW + 500));
        assert_eq!(
            fixture
                .service
                .update("t1".into(), temporary("t1", NOW))
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );
    }

    #[tokio::test]
    async fn delete_removes_and_the_reused_id_inherits_nothing() {
        let fixture = fixture();
        seed_item(&fixture.store, "fs-mcp", CatalogKind::McpServer).await;
        fixture.service.create(permanent("p1")).await.unwrap();
        fixture
            .service
            .assign("p1".into(), "fs-mcp".into())
            .await
            .unwrap();

        // Los predefinidos no se borran (inmutables, no desconocidos).
        assert_eq!(
            fixture
                .service
                .delete(PREDEFINED_FAST_ID.into())
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );
        // Un id en blanco no es un id.
        assert_eq!(
            fixture.service.delete("  ".into()).await.unwrap_err(),
            ProfileIpcError::InvalidInput
        );

        fixture.service.delete("p1".into()).await.unwrap();
        assert_eq!(
            fixture.service.delete("p1".into()).await.unwrap_err(),
            ProfileIpcError::NotFound
        );

        // El id queda reutilizable y el nuevo titular no hereda asignaciones.
        fixture.service.create(permanent("p1")).await.unwrap();
        let effective = fixture.service.effective("p1".into()).await.unwrap();
        assert!(effective.is_empty(), "{effective:?}");
    }

    #[tokio::test]
    async fn catalog_assignments_are_idempotent_and_revocation_immediate() {
        let fixture = fixture();
        seed_item(&fixture.store, "fs-mcp", CatalogKind::McpServer).await;
        seed_item(&fixture.store, "pdf-skill", CatalogKind::Skill).await;

        // El catálogo se lista por id, con su clase y su marca de solo lectura.
        let items = fixture.service.catalog().await.unwrap();
        assert_eq!(
            items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["fs-mcp", "pdf-skill"]
        );
        assert_eq!(items[0].kind, CatalogKindView::McpServer);
        assert!(items[0].read_only);
        assert_eq!(items[1].kind, CatalogKindView::Skill);
        assert!(!items[1].read_only);

        // Asignar a un perfil inexistente es válido (también a un predefinido);
        // asignar un ítem desconocido no.
        assert_eq!(
            fixture
                .service
                .assign(PREDEFINED_FAST_ID.into(), "nope".into())
                .await
                .unwrap_err(),
            ProfileIpcError::NotFound
        );
        assert_eq!(
            fixture
                .service
                .assign("  ".into(), "fs-mcp".into())
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );
        fixture
            .service
            .assign(PREDEFINED_FAST_ID.into(), "fs-mcp".into())
            .await
            .unwrap();
        fixture
            .service
            .assign(PREDEFINED_FAST_ID.into(), "fs-mcp".into())
            .await
            .unwrap(); // idempotente
        // Asignar exige un titular real: sin perfil creado, NotFound.
        assert_eq!(
            fixture
                .service
                .assign("p1".into(), "fs-mcp".into())
                .await
                .unwrap_err(),
            ProfileIpcError::NotFound
        );
        fixture.service.create(permanent("p1")).await.unwrap();
        fixture
            .service
            .assign("p1".into(), "fs-mcp".into())
            .await
            .unwrap();
        fixture
            .service
            .assign("p1".into(), "pdf-skill".into())
            .await
            .unwrap();

        let effective = fixture
            .service
            .effective(PREDEFINED_FAST_ID.into())
            .await
            .unwrap();
        assert_eq!(effective.len(), 1);
        assert_eq!(effective[0].id, "fs-mcp");

        // La revocación por perfil es inmediata y reporta si quitó algo.
        let view = fixture
            .service
            .revoke("p1".into(), "fs-mcp".into())
            .await
            .unwrap();
        assert!(view.revoked);
        let view = fixture
            .service
            .revoke("p1".into(), "fs-mcp".into())
            .await
            .unwrap();
        assert!(!view.revoked);
        let effective = fixture.service.effective("p1".into()).await.unwrap();
        assert_eq!(effective.len(), 1);
        assert_eq!(effective[0].id, "pdf-skill");

        // La revocación global quita el ítem de todos los perfiles.
        let view = fixture
            .service
            .revoke_everywhere("fs-mcp".into())
            .await
            .unwrap();
        assert_eq!(view.revoked, 1);
        assert!(
            fixture
                .service
                .effective(PREDEFINED_FAST_ID.into())
                .await
                .unwrap()
                .is_empty()
        );
        let view = fixture
            .service
            .revoke_everywhere("fs-mcp".into())
            .await
            .unwrap();
        assert_eq!(view.revoked, 0);
    }

    #[tokio::test]
    async fn assignment_holders_must_exist_and_be_current() {
        let fixture = fixture();
        seed_item(&fixture.store, "fs-mcp", CatalogKind::McpServer).await;

        // Un temporal vigente es titular válido.
        fixture
            .service
            .create(temporary("t1", NOW + 100))
            .await
            .unwrap();
        fixture
            .service
            .assign("t1".into(), "fs-mcp".into())
            .await
            .unwrap();
        assert_eq!(
            fixture.service.effective("t1".into()).await.unwrap().len(),
            1
        );

        // Vencido: ya no recibe asignaciones ni las consulta, aunque el par
        // siga guardado (la poda ocurre al listar).
        advance(&fixture, 100);
        assert_eq!(
            fixture
                .service
                .assign("t1".into(), "fs-mcp".into())
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );
        assert_eq!(
            fixture.service.effective("t1".into()).await.unwrap_err(),
            ProfileIpcError::InvalidInput
        );

        // Un perfil desconocido es NotFound para ambos, y el ítem desconocido
        // también, aunque el titular exista.
        assert_eq!(
            fixture
                .service
                .assign("nadie".into(), "fs-mcp".into())
                .await
                .unwrap_err(),
            ProfileIpcError::NotFound
        );
        assert_eq!(
            fixture.service.effective("nadie".into()).await.unwrap_err(),
            ProfileIpcError::NotFound
        );
        assert_eq!(
            fixture
                .service
                .assign(PREDEFINED_DEEP_ID.into(), "nope".into())
                .await
                .unwrap_err(),
            ProfileIpcError::NotFound
        );

        // Los predefinidos conocidos son titulares válidos sin guardarse.
        fixture
            .service
            .assign(PREDEFINED_DEEP_ID.into(), "fs-mcp".into())
            .await
            .unwrap();
        assert_eq!(
            fixture
                .service
                .effective(PREDEFINED_DEEP_ID.into())
                .await
                .unwrap()
                .len(),
            1
        );
    }

    /// Un predefinido solo es titular mientras el host pueda derivarlo: sin
    /// catálogo disponible (ausente o inválido) su id no nombra a nadie.
    #[tokio::test]
    async fn predefined_holders_exist_only_while_the_catalog_is_available() {
        let directory =
            std::env::temp_dir().join(format!("boetos-perfiles-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let fixture = fixture_with_models(directory.join("modelos.json"));
        seed_item(&fixture.store, "fs-mcp", CatalogKind::McpServer).await;

        // Sin catálogo: ni asignar ni consultar efectivos de un predefinido.
        assert_eq!(
            fixture
                .service
                .assign(PREDEFINED_FAST_ID.into(), "fs-mcp".into())
                .await
                .unwrap_err(),
            ProfileIpcError::NotFound
        );
        assert_eq!(
            fixture
                .service
                .effective(PREDEFINED_DEEP_ID.into())
                .await
                .unwrap_err(),
            ProfileIpcError::NotFound
        );

        // Con catálogo disponible vuelven a ser titulares reales.
        write_models(&fixture.models, vec![entry("proveedor-1", "model-a")]);
        fixture
            .service
            .assign(PREDEFINED_DEEP_ID.into(), "fs-mcp".into())
            .await
            .unwrap();
        assert_eq!(
            fixture
                .service
                .effective(PREDEFINED_DEEP_ID.into())
                .await
                .unwrap()
                .len(),
            1
        );

        // Y un catálogo inválido los desvanece otra vez.
        std::fs::write(
            &fixture.models,
            json!({ "catalog_version": 99 }).to_string(),
        )
        .unwrap();
        assert_eq!(
            fixture
                .service
                .assign(PREDEFINED_DEEP_ID.into(), "fs-mcp".into())
                .await
                .unwrap_err(),
            ProfileIpcError::NotFound
        );
        drop(fixture);
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Un perfil guardado cuyo modelo fue retirado del catálogo deja de
    /// recibir asignaciones nuevas (se valida con `select_profile`), pero la
    /// revocación y la baja siguen disponibles.
    #[tokio::test]
    async fn retired_models_receive_no_new_assignments_but_revoke_and_delete_remain() {
        let fixture = fixture();
        seed_item(&fixture.store, "fs-mcp", CatalogKind::McpServer).await;
        seed_item(&fixture.store, "pdf-skill", CatalogKind::Skill).await;
        fixture.service.create(permanent("p1")).await.unwrap(); // model-a
        fixture
            .service
            .assign("p1".into(), "fs-mcp".into())
            .await
            .unwrap();

        // El catálogo se actualiza y model-a desaparece.
        write_models(&fixture.models, vec![entry("proveedor-2", "model-b")]);

        // Sin asignaciones nuevas mientras su modelo no esté en el catálogo.
        assert_eq!(
            fixture
                .service
                .assign("p1".into(), "pdf-skill".into())
                .await
                .unwrap_err(),
            ProfileIpcError::InvalidInput
        );

        // La revocación y la baja no exigen catálogo ni titular admisible.
        let view = fixture
            .service
            .revoke("p1".into(), "fs-mcp".into())
            .await
            .unwrap();
        assert!(view.revoked);
        fixture.service.delete("p1".into()).await.unwrap();
        assert_eq!(
            fixture.service.delete("p1".into()).await.unwrap_err(),
            ProfileIpcError::NotFound
        );
    }

    /// Si el reloj del host falla, las operaciones que dependen del tiempo
    /// devuelven `Storage` sin mutar; la revocación y la baja, que no lo
    /// necesitan, siguen operativas.
    #[tokio::test]
    async fn a_broken_clock_reports_storage_and_mutates_nothing() {
        let directory =
            std::env::temp_dir().join(format!("boetos-perfiles-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let (service, store) = fixture_with_dead_clock(directory.join("modelos.json"));
        seed_item(&store, "fs-mcp", CatalogKind::McpServer).await;

        assert_eq!(
            service.create(permanent("p1")).await.unwrap_err(),
            ProfileIpcError::Storage
        );
        assert_eq!(
            service
                .update("p1".into(), permanent("p1"))
                .await
                .unwrap_err(),
            ProfileIpcError::Storage
        );
        assert_eq!(
            service
                .assign("p1".into(), "fs-mcp".into())
                .await
                .unwrap_err(),
            ProfileIpcError::Storage
        );
        assert_eq!(
            service.effective("p1".into()).await.unwrap_err(),
            ProfileIpcError::Storage
        );
        assert_eq!(service.list().await.unwrap_err(), ProfileIpcError::Storage);

        // Sin perfil guardado: la creación falló antes de tocar el almacén.
        assert!(store.list_profiles(NOW).await.unwrap().is_empty());

        // Revocar y borrar no dependen del reloj.
        let view = service.revoke("p1".into(), "fs-mcp".into()).await.unwrap();
        assert!(!view.revoked);
        assert_eq!(
            service.delete("p1".into()).await.unwrap_err(),
            ProfileIpcError::NotFound
        );
        drop(service);
        drop(store);
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Un permanente con prompt se rechaza siempre —también `Some("")` y
    /// `Some("   ")`—, en alta y en edición, exactamente como el dominio.
    #[tokio::test]
    async fn a_permanent_rejects_any_prompt_even_blank_on_create_and_update() {
        let fixture = fixture();
        for prompt in [
            Some(String::new()),
            Some("   ".into()),
            Some("no aplica".into()),
        ] {
            let input = ProfileInput {
                prompt: prompt.clone(),
                ..permanent("p1")
            };
            // En el alta: rechazado y nada se guarda.
            assert_eq!(
                fixture.service.create(input.clone()).await.unwrap_err(),
                ProfileIpcError::InvalidInput,
                "{prompt:?}"
            );
            // En la edición de un permanente existente: también rechazado.
            fixture.service.create(permanent("p1")).await.unwrap();
            assert_eq!(
                fixture
                    .service
                    .update("p1".into(), input)
                    .await
                    .unwrap_err(),
                ProfileIpcError::InvalidInput,
                "{prompt:?}"
            );
            fixture.service.delete("p1".into()).await.unwrap();
        }
    }

    #[tokio::test]
    async fn without_a_models_file_nothing_is_admissible() {
        let directory =
            std::env::temp_dir().join(format!("boetos-perfiles-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let missing = directory.join("no-existe.json");
        let fixture = fixture_with_models(missing);

        // Sin catálogo no hay predefinidos ni opciones: nada es admisible.
        let view = fixture.service.list().await.unwrap();
        assert!(view.profiles.is_empty());
        assert!(view.options.is_empty());
        assert_eq!(
            fixture.service.create(permanent("p1")).await.unwrap_err(),
            ProfileIpcError::InvalidInput
        );

        // Un catálogo inválido se ignora entero (nunca a medias).
        std::fs::write(
            &fixture.models,
            json!({ "catalog_version": 99 }).to_string(),
        )
        .unwrap();
        let view = fixture.service.list().await.unwrap();
        assert!(view.options.is_empty());
        assert_eq!(
            fixture.service.create(permanent("p1")).await.unwrap_err(),
            ProfileIpcError::InvalidInput
        );
        drop(fixture);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn nothing_in_the_contract_carries_secrets() {
        // Los perfiles llevan configuración declarativa (proveedor, modelo,
        // nivel, prompt de usuario): ninguna entrada ni salida de este módulo
        // tiene campo para secretos, y el Debug de las vistas no trae sorpresas.
        let fixture = fixture();
        let view = fixture.service.create(permanent("p1")).await.unwrap();
        let rendered = format!("{view:?}");
        assert!(!rendered.to_lowercase().contains("secret"));
        assert!(!rendered.to_lowercase().contains("token="));
        assert!(!rendered.to_lowercase().contains("bearer"));
    }
}
