//! Memoria persistente: categorías, vida mínima y relaciones.
//!
//! Reglas que valen para todas las puertas (persona y agentes): una memoria
//! vive al menos [`MIN_KEEP_DAYS`] días; `keep_days` ausente es «para siempre».

use serde::Serialize;

use crate::Origin;

/// Vida mínima de una memoria, en días.
pub const MIN_KEEP_DAYS: u32 = 30;
/// Segundos por día.
pub const DAY_SECS: u64 = 86_400;
/// Tope de caracteres del título.
pub const MAX_MEMORY_TITLE: usize = 120;
/// Tope de caracteres del contenido.
pub const MAX_MEMORY_CONTENT: usize = 4_000;
/// Tope de caracteres del nombre de una relación.
pub const MAX_RELATION: usize = 60;

/// Tema de una memoria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryCategory {
    /// Gustos y formas de trabajar de la persona.
    Preference,
    /// Dato objetivo.
    Fact,
    /// Alguien del entorno de la persona.
    Person,
    /// Algo sobre un proyecto.
    Project,
    /// Una decisión tomada y su motivo.
    Decision,
    /// Una forma de hacer algo.
    Procedure,
    /// Lo que no encaja en las demás.
    Other,
}

impl MemoryCategory {
    /// Todas, en el orden en que se muestran.
    pub const ALL: [Self; 7] = [
        Self::Preference,
        Self::Fact,
        Self::Person,
        Self::Project,
        Self::Decision,
        Self::Procedure,
        Self::Other,
    ];

    /// Identificador estable guardado en la base.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preference => "preference",
            Self::Fact => "fact",
            Self::Person => "person",
            Self::Project => "project",
            Self::Decision => "decision",
            Self::Procedure => "procedure",
            Self::Other => "other",
        }
    }

    /// Lee un identificador; `None` si no existe.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == value.trim())
    }
}

/// Memoria guardada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Memory {
    /// Identificador generado por el repositorio.
    pub id: String,
    /// Tema.
    pub category: MemoryCategory,
    /// Resumen corto.
    pub title: String,
    /// Texto completo.
    pub content: String,
    /// Quién la guardó.
    pub origin: Origin,
    /// Conversación de la que salió, si se sabe.
    pub source_conversation_id: Option<String>,
    /// Segundos Unix de creación.
    pub created_at: u64,
    /// Segundos Unix de vencimiento; `None` es para siempre.
    pub expires_at: Option<u64>,
}

/// Datos para crear una memoria.
#[derive(Debug, Clone)]
pub struct MemoryDraft {
    /// Tema.
    pub category: MemoryCategory,
    /// Resumen corto, no vacío.
    pub title: String,
    /// Texto completo, no vacío.
    pub content: String,
    /// Días de vida (mínimo [`MIN_KEEP_DAYS`]); `None` es para siempre.
    pub keep_days: Option<u32>,
    /// Conversación de origen.
    pub source_conversation_id: Option<String>,
}

/// Relación dirigida entre dos memorias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryLink {
    /// Memoria de partida.
    pub from_id: String,
    /// Memoria de llegada.
    pub to_id: String,
    /// Nombre de la relación («depende de», «contradice»…).
    pub relation: String,
}

impl MemoryDraft {
    /// Verifica límites y la vida mínima.
    pub fn is_valid(&self) -> bool {
        let title = self.title.trim();
        let content = self.content.trim();
        !title.is_empty()
            && title.chars().count() <= MAX_MEMORY_TITLE
            && !title.chars().any(char::is_control)
            && !content.is_empty()
            && content.chars().count() <= MAX_MEMORY_CONTENT
            && !content.contains('\0')
            && self.keep_days.is_none_or(|d| d >= MIN_KEEP_DAYS)
    }
}

/// Verifica el nombre de una relación.
pub fn is_relation(relation: &str) -> bool {
    let relation = relation.trim();
    !relation.is_empty()
        && relation.chars().count() <= MAX_RELATION
        && !relation.chars().any(char::is_control)
}
