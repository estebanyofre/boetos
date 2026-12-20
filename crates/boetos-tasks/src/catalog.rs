//! Catálogo de servidores MCP y skills (fase 5): qué está disponible y a qué
//! perfiles está asignado.
//!
//! Código puro: registrar ítems, asignarlos a perfiles y revocarlos. La
//! revocación es efectiva de inmediato —tanto por perfil como global— porque
//! las consultas de uso pasan siempre por el conjunto vigente.

use std::collections::HashSet;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::RepositoryError;

/// Tipo de ítem del catálogo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogKind {
    /// Servidor MCP local o remoto.
    McpServer,
    /// Skill empaquetada disponible para los perfiles.
    Skill,
}

/// Un ítem registrable en el catálogo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItem {
    pub id: String,
    pub name: String,
    pub kind: CatalogKind,
    /// Versión declarada del ítem (p. ej. `1.2.0`).
    pub version: String,
    /// Si el ítem declara ser de solo lectura (relevante para el modo automático).
    pub read_only: bool,
}

/// Tope del id de un ítem del catálogo, en caracteres Unicode.
pub const MAX_ITEM_ID_CHARS: usize = 200;

/// El formato del id de un ítem del catálogo: no vacío, sin espacios —nada se
/// normaliza: `"  x  "` es un error de forma, no otro id— y de hasta 200
/// caracteres Unicode. Es el único predicado de forma: lo usan el registro y
/// la asignación (la validación del dominio y de los dos adaptadores) y las
/// referencias del host, de modo que ningún ítem registrable resulte después
/// irrevocable.
pub fn is_item_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_ITEM_ID_CHARS
        && !id.chars().any(char::is_whitespace)
}

/// Por qué una operación de catálogo no prospera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    /// Ya hay un ítem con ese id.
    DuplicateItem(String),
    /// No hay un ítem con ese id en el catálogo.
    UnknownItem(String),
    /// El ítem declara un id fuera de [`is_item_id`], o un nombre o versión
    /// vacíos.
    InvalidItem(String),
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateItem(id) => write!(f, "ya existe el ítem «{id}» en el catálogo"),
            Self::UnknownItem(id) => write!(f, "el ítem «{id}» no está en el catálogo"),
            Self::InvalidItem(id) => write!(
                f,
                "el ítem «{id}» necesita un id dentro de is_item_id (no vacío, sin espacios, hasta 200 caracteres), y nombre y versión no vacíos"
            ),
        }
    }
}

impl std::error::Error for CatalogError {}

/// Mapea los fallos de dominio al error del puerto de persistencia: ítem
/// duplicado → `RequestConflict`; ítem desconocido → `NotFound`; ítem mal
/// formado → `InvalidInput`.
impl From<CatalogError> for RepositoryError {
    fn from(error: CatalogError) -> Self {
        match error {
            CatalogError::DuplicateItem(_) => Self::RequestConflict,
            CatalogError::UnknownItem(_) => Self::NotFound,
            CatalogError::InvalidItem(_) => Self::InvalidInput,
        }
    }
}

/// Reglas de forma de un ítem registrable: el id cumple [`is_item_id`] y el
/// nombre y la versión no quedan vacíos. Es la misma validación para los dos
/// adaptadores: la base solo replica lo que aquí se rechaza.
pub(crate) fn validate_item(item: &CatalogItem) -> Result<(), CatalogError> {
    if !is_item_id(&item.id) {
        return Err(CatalogError::InvalidItem(item.id.clone()));
    }
    if item.name.trim().is_empty() || item.version.trim().is_empty() {
        return Err(CatalogError::InvalidItem(item.id.clone()));
    }
    Ok(())
}

/// Puerto de persistencia del catálogo MCP/skills y sus asignaciones por
/// perfil. La revocación es efectiva de inmediato y toda asignación o consulta
/// valida al titular: las consultas de uso nunca ven asignaciones de perfiles
/// inexistentes o vencidos.
#[async_trait]
pub trait CatalogRepository: Send + Sync {
    /// Registra un ítem. Falla con `RequestConflict` si el id ya existe y con
    /// `InvalidInput` si el ítem declara un id fuera de [`is_item_id`], o un
    /// nombre o versión vacíos; un rechazo no deja fila.
    async fn register_item(&self, item: &CatalogItem) -> Result<(), RepositoryError>;
    /// Todos los ítems registrados, ordenados por id.
    async fn catalog_items(&self) -> Result<Vec<CatalogItem>, RepositoryError>;
    /// Asigna `item_id` al perfil `profile_id` a `now` (segundos Unix).
    /// Asignar dos veces es idempotente. En una sola operación valida que el
    /// ítem esté registrado y que `profile_id` nombre a un titular existente y
    /// vigente: solo se admiten los dos predefinidos conocidos y los perfiles
    /// guardados no vencidos. `NotFound` si el ítem o el perfil son
    /// desconocidos; `InvalidInput` si el titular es un temporal ya vencido,
    /// incluso en el límite (`now == expires_at`).
    async fn assign_item(
        &self,
        profile_id: &str,
        item_id: &str,
        now: u64,
    ) -> Result<(), RepositoryError>;
    /// Revoca la asignación de un ítem a un perfil. Devuelve `true` si la quitó.
    async fn revoke_item(&self, profile_id: &str, item_id: &str) -> Result<bool, RepositoryError>;
    /// Revocación global: quita el ítem de todos los perfiles y devuelve
    /// cuántas asignaciones eliminó.
    async fn revoke_item_everywhere(&self, item_id: &str) -> Result<usize, RepositoryError>;
    /// Si el ítem está asignado y vigente para el perfil a `now` (segundos
    /// Unix). El titular debe existir y estar vigente: `NotFound` si el perfil
    /// es desconocido, `InvalidInput` si es un temporal ya vencido. No poda:
    /// la poda ocurre al listar.
    async fn is_item_allowed(
        &self,
        profile_id: &str,
        item_id: &str,
        now: u64,
    ) -> Result<bool, RepositoryError>;
    /// Ítems efectivos del perfil a `now` (segundos Unix): asignados y
    /// todavía en el catálogo, ordenados por id. Mismas reglas de titular que
    /// `is_item_allowed`; no poda.
    async fn effective_items(
        &self,
        profile_id: &str,
        now: u64,
    ) -> Result<Vec<CatalogItem>, RepositoryError>;
}

/// Catálogo con sus asignaciones por perfil.
///
/// Las asignaciones viven como pares (perfil, ítem); revocar elimina el par al
/// instante y `is_allowed`/`effective_items` nunca ven asignaciones revocadas.
#[derive(Debug, Clone, Default)]
pub struct CatalogStore {
    items: Vec<CatalogItem>,
    assignments: HashSet<(String, String)>,
}

impl CatalogStore {
    /// Retira todas las asignaciones del id al cambiar de titular o vencer.
    pub(crate) fn clear_profile(&mut self, id: &str) {
        self.assignments.retain(|(profile, _)| profile != id);
    }

    /// Catálogo vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registra un ítem. Falla si el ítem declara un id fuera de [`is_item_id`],
    /// o un nombre o versión vacíos, o si el id ya existe.
    pub fn register(&mut self, item: CatalogItem) -> Result<(), CatalogError> {
        validate_item(&item)?;
        if self.items.iter().any(|existing| existing.id == item.id) {
            return Err(CatalogError::DuplicateItem(item.id));
        }
        self.items.push(item);
        Ok(())
    }

    /// Todos los ítems registrados.
    pub fn items(&self) -> &[CatalogItem] {
        &self.items
    }

    /// Asigna `item_id` al perfil `profile_id`. Asignar dos veces es idempotente.
    pub fn assign(&mut self, profile_id: &str, item_id: &str) -> Result<(), CatalogError> {
        if !self.items.iter().any(|item| item.id == item_id) {
            return Err(CatalogError::UnknownItem(item_id.to_string()));
        }
        self.assignments
            .insert((profile_id.to_string(), item_id.to_string()));
        Ok(())
    }

    /// Revoca la asignación de un ítem a un perfil. Devuelve `true` si la quitó.
    pub fn revoke(&mut self, profile_id: &str, item_id: &str) -> bool {
        self.assignments
            .remove(&(profile_id.to_string(), item_id.to_string()))
    }

    /// Revocación global: quita el ítem de todos los perfiles.
    /// Devuelve cuántas asignaciones eliminó.
    pub fn revoke_everywhere(&mut self, item_id: &str) -> usize {
        let before = self.assignments.len();
        self.assignments.retain(|(_, item)| item != item_id);
        before - self.assignments.len()
    }

    /// Si el ítem está asignado y vigente para el perfil ahora mismo.
    pub fn is_allowed(&self, profile_id: &str, item_id: &str) -> bool {
        self.assignments
            .contains(&(profile_id.to_string(), item_id.to_string()))
    }

    /// Ítems efectivos del perfil: asignados y todavía en el catálogo.
    pub fn effective_items(&self, profile_id: &str) -> Vec<&CatalogItem> {
        self.items
            .iter()
            .filter(|item| self.is_allowed(profile_id, &item.id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, kind: CatalogKind) -> CatalogItem {
        CatalogItem {
            id: id.into(),
            name: id.into(),
            kind,
            version: "1.0.0".into(),
            read_only: kind == CatalogKind::McpServer,
        }
    }

    fn store() -> CatalogStore {
        let mut store = CatalogStore::new();
        store
            .register(item("fs-mcp", CatalogKind::McpServer))
            .unwrap();
        store
            .register(item("pdf-skill", CatalogKind::Skill))
            .unwrap();
        store
    }

    #[test]
    fn assignments_gate_what_a_profile_can_use() {
        let mut store = store();
        assert!(!store.is_allowed("p1", "fs-mcp"));
        store.assign("p1", "fs-mcp").unwrap();
        store.assign("p1", "fs-mcp").unwrap(); // idempotente
        assert!(store.is_allowed("p1", "fs-mcp"));
        assert!(!store.is_allowed("p2", "fs-mcp"));
        assert_eq!(store.effective_items("p1").len(), 1);
    }

    #[test]
    fn revoking_is_effective_immediately() {
        let mut store = store();
        store.assign("p1", "pdf-skill").unwrap();
        assert!(store.revoke("p1", "pdf-skill"));
        assert!(!store.is_allowed("p1", "pdf-skill"));
        assert!(!store.revoke("p1", "pdf-skill"));
        assert!(store.effective_items("p1").is_empty());
    }

    #[test]
    fn global_revocation_clears_every_profile() {
        let mut store = store();
        store.assign("p1", "fs-mcp").unwrap();
        store.assign("p2", "fs-mcp").unwrap();
        store.assign("p2", "pdf-skill").unwrap();
        assert_eq!(store.revoke_everywhere("fs-mcp"), 2);
        assert!(!store.is_allowed("p1", "fs-mcp"));
        assert!(!store.is_allowed("p2", "fs-mcp"));
        assert!(store.is_allowed("p2", "pdf-skill"));
    }

    #[test]
    fn unknown_items_cannot_be_assigned_or_registered_twice() {
        let mut store = store();
        assert_eq!(
            store.assign("p1", "nope").unwrap_err(),
            CatalogError::UnknownItem("nope".into())
        );
        assert_eq!(
            store
                .register(item("fs-mcp", CatalogKind::Skill))
                .unwrap_err(),
            CatalogError::DuplicateItem("fs-mcp".into())
        );
    }

    #[test]
    fn items_need_a_clean_id_name_and_version() {
        let mut store = CatalogStore::new();
        for invalid_id in ["", "  ", "ítem ", " fs-mcp", "fs mcp", "fs\tmcp"] {
            assert_eq!(
                store
                    .register(item(invalid_id, CatalogKind::Skill))
                    .unwrap_err(),
                CatalogError::InvalidItem(invalid_id.into()),
                "{invalid_id:?}"
            );
        }
        // El límite del id se cuenta en caracteres Unicode: 200 entran
        // (multibyte incluidos) y 201 no.
        let mut wide = item("fs-mcp", CatalogKind::Skill);
        wide.id = "é".repeat(MAX_ITEM_ID_CHARS);
        wide.name = wide.id.clone();
        store.register(wide).unwrap();
        let mut overwide = item("fs-mcp", CatalogKind::Skill);
        overwide.id = "é".repeat(MAX_ITEM_ID_CHARS + 1);
        overwide.name = overwide.id.clone();
        assert_eq!(
            store.register(overwide).unwrap_err(),
            CatalogError::InvalidItem("é".repeat(MAX_ITEM_ID_CHARS + 1))
        );
        let mut unnamed = item("unnamed", CatalogKind::Skill);
        unnamed.name = " ".into();
        assert_eq!(
            store.register(unnamed).unwrap_err(),
            CatalogError::InvalidItem("unnamed".into())
        );
        let mut unversioned = item("unversioned", CatalogKind::Skill);
        unversioned.version = "".into();
        assert_eq!(
            store.register(unversioned).unwrap_err(),
            CatalogError::InvalidItem("unversioned".into())
        );
        // Ningún rechazo dejó un ítem registrado.
        assert_eq!(store.items().len(), 1);
    }

    /// El predicado público de formato es el mismo que aplica el registro.
    #[test]
    fn is_item_id_accepts_exactly_the_registerable_format() {
        assert!(is_item_id("fs-mcp"));
        assert!(is_item_id("pdf_skill.2"));
        assert!(is_item_id("árbol-de-mcp"));
        assert!(is_item_id(&"é".repeat(MAX_ITEM_ID_CHARS)));
        for invalid in [
            "",
            "   ",
            " fs-mcp",
            "fs-mcp ",
            "fs mcp",
            "fs\tmcp",
            "fs\nmcp",
            &"é".repeat(MAX_ITEM_ID_CHARS + 1),
        ] {
            assert!(!is_item_id(invalid), "{invalid:?}");
        }
    }
}
