//! Persistencia de workflows: el puerto y una implementación en memoria.
//!
//! Un workflow tiene **versiones inmutables** y un **estado**:
//!
//! ```text
//! draft ──aprobar──▶ approved ──activar──▶ active ◀──▶ paused
//!   ▲                    │                    │           │
//!   └──── nueva versión o «volver a borrador» ┴───────────┘
//! ```
//!
//! Guardar una definición con contenido distinto crea la versión siguiente y
//! devuelve el workflow a `draft`: lo que cambió hay que volver a aprobarlo.
//! Guardar una con el mismo contenido (mismo [`Workflow::content_hash`]) no crea
//! versión; solo actualiza `ui`, que es presentación.

use std::{collections::BTreeMap, sync::Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::model::{MAX_DEFINITION_BYTES, Workflow, is_identifier};

/// En qué punto del ciclo de vida está un workflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowStatus {
    /// Recién creado o modificado; no se dispara solo.
    Draft,
    /// Aprobado por la persona; todavía no se dispara solo.
    Approved,
    /// Se dispara con sus disparadores.
    Active,
    /// Aprobado pero detenido a pedido.
    Paused,
}

impl WorkflowStatus {
    /// Valor guardado en la base y en los filtros.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Approved => "approved",
            Self::Active => "active",
            Self::Paused => "paused",
        }
    }

    /// Inversa de [`WorkflowStatus::as_str`].
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Draft, Self::Approved, Self::Active, Self::Paused]
            .into_iter()
            .find(|status| status.as_str() == value)
    }

    /// ¿Se permite pasar de este estado a `to`? Cualquier estado puede volver a
    /// `draft`; para avanzar hay que seguir el ciclo.
    pub fn can_become(self, to: Self) -> bool {
        use WorkflowStatus::{Active, Approved, Draft, Paused};
        matches!(
            (self, to),
            (Draft, Approved)
                | (Approved, Active)
                | (Active, Paused)
                | (Paused, Active)
                | (Approved | Active | Paused, Draft)
        )
    }

    /// ¿Sus disparadores están vivos?
    pub fn is_live(self) -> bool {
        self == Self::Active
    }
}

/// Quién escribió una versión o creó el workflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowOrigin {
    User,
    Agent,
}

impl WorkflowOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "user" => Some(Self::User),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }
}

/// Fila de lista: lo justo para mostrar sin cargar la definición.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WorkflowSummary {
    pub id: String,
    pub name: String,
    pub status: WorkflowStatus,
    pub origin: WorkflowOrigin,
    pub current_version: u32,
    /// Segundos Unix.
    #[ts(type = "number")]
    pub created_at: u64,
    /// Segundos Unix de la última versión o cambio de estado.
    #[ts(type = "number")]
    pub updated_at: u64,
}

/// Un workflow con su versión vigente.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct WorkflowRecord {
    #[serde(flatten)]
    pub summary: WorkflowSummary,
    /// Hash de contenido de la versión vigente.
    pub hash: String,
    pub definition: Workflow,
}

/// Datos de una versión guardada.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WorkflowVersionInfo {
    pub version: u32,
    pub hash: String,
    pub author: WorkflowOrigin,
    #[ts(type = "number")]
    pub created_at: u64,
}

/// Pedido de guardar una definición.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveWorkflow {
    pub definition: Workflow,
    /// Quién la escribió; queda como origen del workflow si es nuevo.
    pub author: WorkflowOrigin,
    /// Segundos Unix del host.
    pub now: u64,
}

/// Fallos del almacenamiento de workflows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("el workflow no existe")]
    NotFound,
    #[error("definición no guardable: {0}")]
    InvalidInput(String),
    #[error("no se puede pasar de {from:?} a {to:?}")]
    InvalidTransition {
        from: WorkflowStatus,
        to: WorkflowStatus,
    },
    #[error("error de almacenamiento: {0}")]
    Storage(String),
}

/// Comprobaciones mínimas que todo almacén aplica antes de guardar. La
/// validación semántica ([`crate::validate`]) es del llamador: el almacén no
/// conoce el catálogo.
pub fn check_saveable(definition: &Workflow) -> Result<(), StoreError> {
    if !is_identifier(&definition.id) {
        return Err(StoreError::InvalidInput("id inválido".into()));
    }
    if definition.name.trim().is_empty() {
        return Err(StoreError::InvalidInput("nombre vacío".into()));
    }
    if definition.serialized_len() > MAX_DEFINITION_BYTES {
        return Err(StoreError::InvalidInput(
            "definición demasiado grande".into(),
        ));
    }
    Ok(())
}

/// Almacén de workflows. Los métodos son atómicos: o ocurre todo o nada.
#[async_trait]
pub trait WorkflowStore: Send + Sync {
    /// Guarda una definición: crea el workflow (versión 1, `draft`) o agrega la
    /// versión siguiente si el contenido cambió (y vuelve a `draft`). Con el
    /// mismo contenido solo actualiza `ui`.
    ///
    /// # Errores
    /// `InvalidInput` si no pasa [`check_saveable`].
    async fn save(&self, request: SaveWorkflow) -> Result<WorkflowRecord, StoreError>;

    /// Workflow con su versión vigente, o `None`.
    async fn get(&self, id: &str) -> Result<Option<WorkflowRecord>, StoreError>;

    /// Definición de una versión concreta, o `None`.
    async fn get_version(&self, id: &str, version: u32) -> Result<Option<Workflow>, StoreError>;

    /// Versiones de un workflow, de la más nueva a la más vieja.
    async fn versions(&self, id: &str) -> Result<Vec<WorkflowVersionInfo>, StoreError>;

    /// Todos los workflows, por nombre.
    async fn list(&self) -> Result<Vec<WorkflowSummary>, StoreError>;

    /// Cambia el estado respetando [`WorkflowStatus::can_become`].
    ///
    /// # Errores
    /// `NotFound` o `InvalidTransition`.
    async fn set_status(
        &self,
        id: &str,
        to: WorkflowStatus,
        now: u64,
    ) -> Result<WorkflowSummary, StoreError>;

    /// Borra el workflow con todas sus versiones. `false` si no existía.
    async fn delete(&self, id: &str) -> Result<bool, StoreError>;
}

struct Stored {
    summary: WorkflowSummary,
    versions: Vec<(WorkflowVersionInfo, Workflow)>,
}

impl Stored {
    fn record(&self) -> WorkflowRecord {
        let (info, definition) = self.versions.last().expect("al menos una versión");
        WorkflowRecord {
            summary: self.summary.clone(),
            hash: info.hash.clone(),
            definition: definition.clone(),
        }
    }
}

/// Almacén en memoria: para pruebas y para quien no necesite persistir.
#[derive(Default)]
pub struct MemoryWorkflowStore {
    inner: Mutex<BTreeMap<String, Stored>>,
}

impl MemoryWorkflowStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, BTreeMap<String, Stored>>, StoreError> {
        self.inner
            .lock()
            .map_err(|_| StoreError::Storage("lock envenenado".into()))
    }
}

#[async_trait]
impl WorkflowStore for MemoryWorkflowStore {
    async fn save(&self, request: SaveWorkflow) -> Result<WorkflowRecord, StoreError> {
        check_saveable(&request.definition)?;
        let hash = request.definition.content_hash();
        let mut all = self.lock()?;
        match all.get_mut(&request.definition.id) {
            None => {
                let id = request.definition.id.clone();
                let stored = Stored {
                    summary: WorkflowSummary {
                        id: id.clone(),
                        name: request.definition.name.clone(),
                        status: WorkflowStatus::Draft,
                        origin: request.author,
                        current_version: 1,
                        created_at: request.now,
                        updated_at: request.now,
                    },
                    versions: vec![(
                        WorkflowVersionInfo {
                            version: 1,
                            hash,
                            author: request.author,
                            created_at: request.now,
                        },
                        request.definition,
                    )],
                };
                let record = stored.record();
                all.insert(id, stored);
                Ok(record)
            }
            Some(stored) => {
                let (current, definition) =
                    stored.versions.last_mut().expect("al menos una versión");
                if current.hash == hash {
                    definition.ui = request.definition.ui;
                } else {
                    let version = current.version + 1;
                    stored.versions.push((
                        WorkflowVersionInfo {
                            version,
                            hash,
                            author: request.author,
                            created_at: request.now,
                        },
                        request.definition.clone(),
                    ));
                    stored.summary.current_version = version;
                    stored.summary.name = request.definition.name;
                    stored.summary.status = WorkflowStatus::Draft;
                    stored.summary.updated_at = request.now;
                }
                Ok(stored.record())
            }
        }
    }

    async fn get(&self, id: &str) -> Result<Option<WorkflowRecord>, StoreError> {
        Ok(self.lock()?.get(id).map(Stored::record))
    }

    async fn get_version(&self, id: &str, version: u32) -> Result<Option<Workflow>, StoreError> {
        Ok(self.lock()?.get(id).and_then(|stored| {
            stored
                .versions
                .iter()
                .find(|(info, _)| info.version == version)
                .map(|(_, definition)| definition.clone())
        }))
    }

    async fn versions(&self, id: &str) -> Result<Vec<WorkflowVersionInfo>, StoreError> {
        Ok(self
            .lock()?
            .get(id)
            .map(|stored| {
                stored
                    .versions
                    .iter()
                    .rev()
                    .map(|(info, _)| info.clone())
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn list(&self) -> Result<Vec<WorkflowSummary>, StoreError> {
        let mut all: Vec<WorkflowSummary> = self
            .lock()?
            .values()
            .map(|stored| stored.summary.clone())
            .collect();
        all.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.cmp(&b.id))
        });
        Ok(all)
    }

    async fn set_status(
        &self,
        id: &str,
        to: WorkflowStatus,
        now: u64,
    ) -> Result<WorkflowSummary, StoreError> {
        let mut all = self.lock()?;
        let stored = all.get_mut(id).ok_or(StoreError::NotFound)?;
        let from = stored.summary.status;
        if !from.can_become(to) {
            return Err(StoreError::InvalidTransition { from, to });
        }
        stored.summary.status = to;
        stored.summary.updated_at = now;
        Ok(stored.summary.clone())
    }

    async fn delete(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.lock()?.remove(id).is_some())
    }
}
