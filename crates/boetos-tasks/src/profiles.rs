//! Perfiles de agente (fase 5): predefinidos, permanentes y temporales.
//!
//! Código puro: un perfil combina proveedor, modelo y nivel de razonamiento, y
//! solo es admisible si ese par proveedor+modelo está en el catálogo de
//! evaluados y el nivel de razonamiento pedido está entre los que el modelo
//! admite. Los temporales, además, necesitan prompt propio y un vencimiento
//! estrictamente futuro ya al agregarse. La identidad (`id`) y la clase
//! (`ProfileKind`) de un perfil son inmutables: una actualización que pretenda
//! cambiarlas se rechaza sin alterar el perfil guardado. Nada aquí toca disco
//! ni red.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::RepositoryError;

/// Prefijo reservado de los ids que trae la app: ningún perfil personalizado
/// puede usarlo, de modo que los predefinidos derivados nunca colisionan con
/// los que guarda el Coordinador.
pub const RESERVED_PREFIX: &str = "predefined-";
/// Id del perfil predefinido rápido (se deriva al arrancar, nunca se guarda).
pub const PREDEFINED_FAST_ID: &str = "predefined-rapido";
/// Id del perfil predefinido profundo (se deriva al arrancar, nunca se guarda).
pub const PREDEFINED_DEEP_ID: &str = "predefined-profundo";

/// Tope del id de perfil, en caracteres ASCII (`[a-z0-9_-]`).
pub const MAX_PROFILE_ID_CHARS: usize = 100;

/// El formato del id de un perfil: `[a-z0-9_-]` (1..=100 ASCII). Es el único
/// predicado de forma: lo usan el alta (la validación del dominio y de los dos
/// adaptadores) y las referencias del host, de modo que ningún id guardable
/// resulte después irrevocable o inborrable. Nada se normaliza: el id que se
/// envía es el que se guarda y el que después se cita.
pub fn is_profile_id(id: &str) -> bool {
    (1..=MAX_PROFILE_ID_CHARS).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Mayor vencimiento guardable: la base lo guarda como entero con signo de 64
/// bits, así que un temporal que pida más no es admisible.
const MAX_EXPIRES_AT: u64 = i64::MAX as u64;

/// Nivel de razonamiento pedido al modelo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningLevel {
    Low,
    Medium,
    High,
}

impl std::fmt::Display for ReasoningLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        };
        f.write_str(name)
    }
}

/// Origen del perfil: define si puede editarse y si vence.
///
/// Es parte de la identidad del perfil: se fija al crearlo y ninguna
/// actualización lo cambia (un permanente no se vuelve temporal ni al revés).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKind {
    /// Viene con la app; no se edita ni se borra.
    Predefined,
    /// Creado por el coordinador; persiste y se edita.
    Permanent,
    /// Con prompt propio y vencimiento; al vencer deja de ser seleccionable.
    Temporary,
}

impl std::fmt::Display for ProfileKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Predefined => f.write_str("predefinido"),
            Self::Permanent => f.write_str("permanente"),
            Self::Temporary => f.write_str("temporal"),
        }
    }
}

/// Un perfil completo: qué proveedor/modelo usar y con qué criterio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub kind: ProfileKind,
    pub provider_id: String,
    pub model: String,
    pub reasoning: ReasoningLevel,
    /// Prompt propio; obligatorio en los temporales.
    pub prompt: Option<String>,
    /// Vencimiento (segundos Unix); obligatorio y estrictamente futuro en los
    /// temporales. En las otras clases se ignora.
    pub expires_at: Option<u64>,
}

/// Par proveedor+modelo presente en el catálogo de evaluados.
///
/// `reasoning` enumera los niveles de razonamiento que la evaluación le
/// reconoció al modelo; debe declarar al menos uno. Un perfil que pida un
/// nivel de fuera de la lista no es admisible (no se guarda ni se selecciona).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub provider_id: String,
    pub model: String,
    pub reasoning: Vec<ReasoningLevel>,
}

/// Por qué un perfil no puede guardarse ni seleccionarse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileError {
    /// El id ya existe en el almacén.
    DuplicateId(String),
    /// No hay un perfil con ese id.
    UnknownId(String),
    /// Los predefinidos no se editan ni se borran.
    PredefinedImmutable(String),
    /// El par proveedor+modelo no está en el catálogo de evaluados.
    ModelNotEvaluated { provider_id: String, model: String },
    /// El modelo no admite el nivel de razonamiento que el perfil pide.
    ReasoningNotSupported {
        provider_id: String,
        model: String,
        reasoning: ReasoningLevel,
    },
    /// Un temporal sin prompt propio no es válido.
    TemporaryWithoutPrompt(String),
    /// Un temporal sin vencimiento declarado no es válido.
    TemporaryWithoutExpiration(String),
    /// El temporal venció (`now` ya pasó su `expires_at`).
    Expired(String),
    /// La actualización intenta renombrar el perfil (cambia su identidad).
    IdentityChange { id: String, replacement_id: String },
    /// La actualización intenta cambiar la clase (origen) del perfil.
    KindChange {
        id: String,
        from: ProfileKind,
        to: ProfileKind,
    },
    /// El identificador no cumple el formato [`is_profile_id`].
    InvalidId(String),
    /// El nombre declarado está vacío o es solo espacios.
    BlankName(String),
    /// El perfil no es temporal pero declara prompt o vencimiento propio.
    NonTemporaryFields(String),
    /// El vencimiento declarado excede el rango que la base puede guardar.
    ExpirationOutOfRange(String),
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(f, "ya existe un perfil «{id}»"),
            Self::UnknownId(id) => write!(f, "no existe el perfil «{id}»"),
            Self::PredefinedImmutable(id) => {
                write!(f, "el perfil predefinido «{id}» no se modifica")
            }
            Self::ModelNotEvaluated { provider_id, model } => {
                write!(f, "el modelo «{model}» de «{provider_id}» no está evaluado")
            }
            Self::ReasoningNotSupported {
                provider_id,
                model,
                reasoning,
            } => write!(
                f,
                "el modelo «{model}» de «{provider_id}» no admite el nivel de razonamiento «{reasoning}»"
            ),
            Self::TemporaryWithoutPrompt(id) => {
                write!(f, "el perfil temporal «{id}» necesita un prompt propio")
            }
            Self::TemporaryWithoutExpiration(id) => {
                write!(
                    f,
                    "el perfil temporal «{id}» necesita un vencimiento futuro"
                )
            }
            Self::Expired(id) => write!(f, "el perfil temporal «{id}» venció"),
            Self::IdentityChange { id, replacement_id } => {
                write!(
                    f,
                    "no se puede renombrar el perfil «{id}» como «{replacement_id}»"
                )
            }
            Self::KindChange { id, from, to } => {
                write!(
                    f,
                    "no se puede cambiar la clase del perfil «{id}»: {from} → {to}"
                )
            }
            Self::InvalidId(id) => write!(
                f,
                "el identificador del perfil «{id}» no cumple el formato [a-z0-9_-] (1..=100)"
            ),
            Self::BlankName(id) => write!(f, "el perfil «{id}» necesita un nombre no vacío"),
            Self::NonTemporaryFields(id) => write!(
                f,
                "el perfil «{id}» no es temporal y no admite prompt ni vencimiento propio"
            ),
            Self::ExpirationOutOfRange(id) => write!(
                f,
                "el vencimiento del temporal «{id}» excede el rango admitido"
            ),
        }
    }
}

impl std::error::Error for ProfileError {}

/// Mapea los fallos de dominio al error del puerto de persistencia: id
/// duplicado → `RequestConflict`; id desconocido → `NotFound`; toda otra regla
/// incumplida (modelo no evaluado, razonamiento no admitido, temporal mal
/// formado o vencido, cambio de identidad o de clase) → `InvalidInput`.
impl From<ProfileError> for RepositoryError {
    fn from(error: ProfileError) -> Self {
        match error {
            ProfileError::DuplicateId(_) => Self::RequestConflict,
            ProfileError::UnknownId(_) => Self::NotFound,
            _ => Self::InvalidInput,
        }
    }
}

/// Perfiles que trae la app, anclados al modelo evaluado por defecto dado.
///
/// Devuelve dos: uno rápido y uno profundo. El rápido pide el nivel mínimo y
/// el profundo el máximo de los que el modelo admite, de modo que ambos
/// siempre resulten seleccionables. Sus ids son estables y no colisionan con
/// los creados por el coordinador.
pub fn predefined_profiles(default_model: &ModelOption) -> Vec<Profile> {
    // La evaluación declara al menos un nivel admitido; si no lo hiciera,
    // Medium mantiene el perfil construible y la validación lo rechaza al
    // seleccionar, que es el comportamiento seguro.
    let fast = default_model
        .reasoning
        .iter()
        .min()
        .copied()
        .unwrap_or(ReasoningLevel::Medium);
    let deep = default_model
        .reasoning
        .iter()
        .max()
        .copied()
        .unwrap_or(ReasoningLevel::Medium);
    let base = Profile {
        id: String::new(),
        name: String::new(),
        kind: ProfileKind::Predefined,
        provider_id: default_model.provider_id.clone(),
        model: default_model.model.clone(),
        reasoning: ReasoningLevel::Medium,
        prompt: None,
        expires_at: None,
    };
    vec![
        Profile {
            id: PREDEFINED_FAST_ID.into(),
            name: "Rápido".into(),
            reasoning: fast,
            ..base.clone()
        },
        Profile {
            id: PREDEFINED_DEEP_ID.into(),
            name: "Profundo".into(),
            reasoning: deep,
            ..base
        },
    ]
}

/// Almacén en memoria de perfiles del coordinador y los predefinidos.
///
/// La persistencia es responsabilidad del repositorio; aquí solo vive la
/// semántica de selección y edición.
#[derive(Debug, Clone, Default)]
pub struct ProfileStore {
    profiles: Vec<Profile>,
}

impl ProfileStore {
    /// Identifica los permisos a retirar antes de podar a `now` (segundos Unix).
    pub(crate) fn expired_ids(&self, now: u64) -> impl Iterator<Item = &str> {
        self.profiles
            .iter()
            .filter(move |p| is_expired(p, now))
            .map(|p| p.id.as_str())
    }

    /// El perfil guardado con ese id, sin validar su vigencia: sirve para
    /// decidir si el id nombra a un titular de asignaciones del catálogo (los
    /// predefinidos no se guardan aquí).
    pub(crate) fn stored(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Almacén vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Almacén con los perfiles dados (incluidos los predefinidos).
    pub fn with_profiles(profiles: Vec<Profile>) -> Self {
        Self { profiles }
    }

    /// Todos los perfiles vigentes a `now`: los temporales vencidos se descartan.
    pub fn list(&mut self, now: u64) -> &[Profile] {
        self.profiles.retain(|p| !is_expired(p, now));
        &self.profiles
    }

    /// Valida y agrega un perfil a `now` (segundos Unix). Falla si el id
    /// existe o usa el prefijo reservado de los predefinidos (se derivan,
    /// nunca se guardan), si el id no cumple el formato [`is_profile_id`], si su
    /// nombre está vacío, si es un temporal sin prompt o sin vencimiento
    /// estrictamente futuro y guardable, si declara prompt o vencimiento sin ser
    /// temporal, o si su modelo no está en el catálogo o no admite el nivel de
    /// razonamiento pedido.
    pub fn add(
        &mut self,
        profile: Profile,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<(), ProfileError> {
        if profile.kind == ProfileKind::Predefined || profile.id.starts_with(RESERVED_PREFIX) {
            return Err(ProfileError::PredefinedImmutable(profile.id));
        }
        if self.profiles.iter().any(|p| p.id == profile.id) {
            return Err(ProfileError::DuplicateId(profile.id));
        }
        validate(&profile, catalog, now)?;
        self.profiles.push(profile);
        Ok(())
    }

    /// Reemplaza el perfil `id` con `replacement` a `now` (segundos Unix).
    /// Los predefinidos son inmutables y ninguna actualización cambia la
    /// identidad (`id`) ni la clase (`kind`) del perfil reemplazado: si
    /// `replacement` pretende hacerlo, se rechaza y el guardado queda intacto.
    /// Un temporal ya vencido tampoco se actualiza (`Expired`), aunque el
    /// reemplazo traiga un vencimiento futuro: no hay reviviciones, y quien
    /// quiera el id debe esperar a que `list` lo pode.
    pub fn update(
        &mut self,
        id: &str,
        replacement: Profile,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<(), ProfileError> {
        let slot = self
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| ProfileError::UnknownId(id.to_string()))?;
        if slot.kind == ProfileKind::Predefined {
            return Err(ProfileError::PredefinedImmutable(id.to_string()));
        }
        if is_expired(slot, now) {
            return Err(ProfileError::Expired(id.to_string()));
        }
        if replacement.id != id {
            return Err(ProfileError::IdentityChange {
                id: id.to_string(),
                replacement_id: replacement.id.clone(),
            });
        }
        if replacement.kind != slot.kind {
            return Err(ProfileError::KindChange {
                id: id.to_string(),
                from: slot.kind,
                to: replacement.kind,
            });
        }
        validate(&replacement, catalog, now)?;
        *slot = replacement;
        Ok(())
    }

    /// Borra un perfil. Los predefinidos no se borran.
    pub fn remove(&mut self, id: &str) -> Result<(), ProfileError> {
        let position = self
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| ProfileError::UnknownId(id.to_string()))?;
        if self.profiles[position].kind == ProfileKind::Predefined {
            return Err(ProfileError::PredefinedImmutable(id.to_string()));
        }
        self.profiles.remove(position);
        Ok(())
    }

    /// Resuelve el perfil `id` para usar a `now` (segundos Unix): debe
    /// existir, cumplir las reglas de admisión vigentes (vencimiento futuro si
    /// es temporal, nivel de razonamiento admitido por su modelo) y tener su
    /// modelo en el catálogo. Devuelve una copia lista para el host.
    pub fn select(
        &mut self,
        id: &str,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<Profile, ProfileError> {
        let profile = self
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| ProfileError::UnknownId(id.to_string()))?
            .clone();
        validate(&profile, catalog, now)?;
        Ok(profile)
    }
}

fn is_expired(profile: &Profile, now: u64) -> bool {
    profile.kind == ProfileKind::Temporary
        && profile.expires_at.is_some_and(|deadline| now >= deadline)
}

/// Si el id nombra a uno de los dos predefinidos conocidos que trae la app:
/// los únicos sin fila guardada a los que el catálogo puede asignar.
pub(crate) fn is_known_predefined(id: &str) -> bool {
    id == PREDEFINED_FAST_ID || id == PREDEFINED_DEEP_ID
}

/// Valida que `id` nombra a un titular de asignaciones del catálogo a `now`
/// (segundos Unix): uno de los dos predefinidos conocidos —no vencen porque no
/// se guardan— o un perfil guardado que no sea un temporal vencido. `NotFound`
/// si el id es desconocido; `InvalidInput` si el temporal ya venció, incluso
/// en el límite (`now == expires_at`).
pub(crate) fn ensure_assignable_profile(
    stored: Option<&Profile>,
    id: &str,
    now: u64,
) -> Result<(), RepositoryError> {
    if is_known_predefined(id) {
        return Ok(());
    }
    let profile = stored.ok_or(ProfileError::UnknownId(id.to_owned()))?;
    if is_expired(profile, now) {
        return Err(ProfileError::Expired(id.to_owned()).into());
    }
    Ok(())
}

/// Puerto de persistencia de los perfiles personalizados (permanentes y
/// temporales). Los predefinidos se derivan al arrancar y nunca se guardan:
/// guardar o actualizar uno se rechaza con `InvalidInput`.
#[async_trait]
pub trait ProfileRepository: Send + Sync {
    /// Perfiles vigentes a `now` (segundos Unix). Poda primero los temporales
    /// vencidos —la misma poda que hace `ProfileStore::list`— y devuelve los
    /// restantes; el orden no está garantizado.
    async fn list_profiles(&self, now: u64) -> Result<Vec<Profile>, RepositoryError>;
    /// Valida y guarda un perfil nuevo a `now` (segundos Unix). Falla con
    /// `RequestConflict` si el id ya existe y con `InvalidInput` si incumple
    /// alguna regla de admisión; un rechazo no altera lo guardado.
    async fn add_profile(
        &self,
        profile: &Profile,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<(), RepositoryError>;
    /// Reemplaza el perfil `id` con `replacement` a `now` (segundos Unix) con
    /// las mismas reglas que `ProfileStore::update`: identidad (`id`) y clase
    /// (`kind`) inmutables, `replacement` admisible y ningún temporal vencido
    /// se actualiza aunque el reemplazo traiga vencimiento futuro (no revive);
    /// si se rechaza, el guardado queda intacto.
    async fn update_profile(
        &self,
        id: &str,
        replacement: &Profile,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<(), RepositoryError>;
    /// Borra un perfil personalizado. Falla con `NotFound` si no existe.
    async fn remove_profile(&self, id: &str) -> Result<(), RepositoryError>;
    /// Resuelve el perfil `id` para usarlo a `now` (segundos Unix): debe
    /// existir y cumplir las reglas de admisión vigentes; devuelve una copia
    /// lista para el host.
    async fn select_profile(
        &self,
        id: &str,
        catalog: &[ModelOption],
        now: u64,
    ) -> Result<Profile, RepositoryError>;
}

/// Reglas de admisión de un perfil a `now` (segundos Unix): identificador sin
/// espacios en los extremos (se rechaza, no se normaliza), nombre no vacío,
/// prompt propio solo en temporales, vencimiento estrictamente futuro y
/// guardable solo en temporales, modelo presente en el catálogo y nivel de
/// razonamiento entre los que el modelo admite. Es la misma validación para
/// los dos adaptadores: la base solo replica lo que aquí se rechaza.
pub(crate) fn validate(
    profile: &Profile,
    catalog: &[ModelOption],
    now: u64,
) -> Result<(), ProfileError> {
    if !is_profile_id(&profile.id) {
        return Err(ProfileError::InvalidId(profile.id.clone()));
    }
    if profile.name.trim().is_empty() {
        return Err(ProfileError::BlankName(profile.id.clone()));
    }
    if profile.kind == ProfileKind::Temporary {
        if profile
            .prompt
            .as_deref()
            .is_none_or(|prompt| prompt.trim().is_empty())
        {
            return Err(ProfileError::TemporaryWithoutPrompt(profile.id.clone()));
        }
        let Some(deadline) = profile.expires_at else {
            return Err(ProfileError::TemporaryWithoutExpiration(profile.id.clone()));
        };
        if now >= deadline {
            return Err(ProfileError::Expired(profile.id.clone()));
        }
        if deadline > MAX_EXPIRES_AT {
            return Err(ProfileError::ExpirationOutOfRange(profile.id.clone()));
        }
    } else if profile.prompt.is_some() || profile.expires_at.is_some() {
        return Err(ProfileError::NonTemporaryFields(profile.id.clone()));
    }
    let Some(option) = catalog
        .iter()
        .find(|option| option.provider_id == profile.provider_id && option.model == profile.model)
    else {
        return Err(ProfileError::ModelNotEvaluated {
            provider_id: profile.provider_id.clone(),
            model: profile.model.clone(),
        });
    };
    if !option.reasoning.contains(&profile.reasoning) {
        return Err(ProfileError::ReasoningNotSupported {
            provider_id: profile.provider_id.clone(),
            model: profile.model.clone(),
            reasoning: profile.reasoning,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<ModelOption> {
        vec![
            ModelOption {
                provider_id: "ollama".into(),
                model: "qwen3".into(),
                reasoning: vec![
                    ReasoningLevel::Low,
                    ReasoningLevel::Medium,
                    ReasoningLevel::High,
                ],
            },
            ModelOption {
                provider_id: "openai".into(),
                model: "gpt-x".into(),
                reasoning: vec![
                    ReasoningLevel::Low,
                    ReasoningLevel::Medium,
                    ReasoningLevel::High,
                ],
            },
        ]
    }

    fn permanent(id: &str) -> Profile {
        Profile {
            id: id.into(),
            name: "Revisor".into(),
            kind: ProfileKind::Permanent,
            provider_id: "ollama".into(),
            model: "qwen3".into(),
            reasoning: ReasoningLevel::Medium,
            prompt: None,
            expires_at: None,
        }
    }

    fn temporary(id: &str, expires_at: u64) -> Profile {
        Profile {
            kind: ProfileKind::Temporary,
            prompt: Some("Revisá solo el diff adjunto.".into()),
            expires_at: Some(expires_at),
            ..permanent(id)
        }
    }

    #[test]
    fn predefined_profiles_cannot_be_edited_or_removed() {
        let mut store = ProfileStore::with_profiles(predefined_profiles(&ModelOption {
            provider_id: "ollama".into(),
            model: "qwen3".into(),
            reasoning: vec![
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High,
            ],
        }));
        let err = store
            .update(
                "predefined-rapido",
                permanent("predefined-rapido"),
                &catalog(),
                100,
            )
            .unwrap_err();
        assert_eq!(
            err,
            ProfileError::PredefinedImmutable("predefined-rapido".into())
        );
        assert_eq!(
            store.remove("predefined-rapido").unwrap_err(),
            ProfileError::PredefinedImmutable("predefined-rapido".into())
        );
        let selected = store
            .select("predefined-profundo", &catalog(), 100)
            .unwrap();
        assert_eq!(selected.reasoning, ReasoningLevel::High);
    }

    #[test]
    fn only_evaluated_models_can_be_selected() {
        let mut store = ProfileStore::new();
        let mut rogue = permanent("rogue");
        rogue.model = "sin-evaluar".into();
        assert_eq!(
            store.add(rogue, &catalog(), 100).unwrap_err(),
            ProfileError::ModelNotEvaluated {
                provider_id: "ollama".into(),
                model: "sin-evaluar".into(),
            }
        );
        store.add(permanent("ok"), &catalog(), 100).unwrap();
        assert_eq!(
            store.add(permanent("ok"), &catalog(), 100).unwrap_err(),
            ProfileError::DuplicateId("ok".into())
        );
        assert!(store.select("ok", &catalog(), 100).is_ok());
        assert_eq!(
            store.select("missing", &catalog(), 100).unwrap_err(),
            ProfileError::UnknownId("missing".into())
        );
    }

    #[test]
    fn profiles_must_request_a_reasoning_level_the_model_supports() {
        let mut store = ProfileStore::new();
        let restricted = vec![ModelOption {
            provider_id: "ollama".into(),
            model: "qwen3-mini".into(),
            reasoning: vec![ReasoningLevel::Medium],
        }];
        let mut ambitious = permanent("ambitious");
        ambitious.model = "qwen3-mini".into();
        ambitious.reasoning = ReasoningLevel::High;
        assert_eq!(
            store.add(ambitious, &restricted, 100).unwrap_err(),
            ProfileError::ReasoningNotSupported {
                provider_id: "ollama".into(),
                model: "qwen3-mini".into(),
                reasoning: ReasoningLevel::High,
            }
        );
        let mut adequate = permanent("adequate");
        adequate.model = "qwen3-mini".into();
        store.add(adequate.clone(), &restricted, 100).unwrap();
        // Tampoco al actualizar: el reemplazo con nivel no admitido se rechaza...
        let mut upgraded = adequate;
        upgraded.reasoning = ReasoningLevel::High;
        assert_eq!(
            store
                .update("adequate", upgraded, &restricted, 100)
                .unwrap_err(),
            ProfileError::ReasoningNotSupported {
                provider_id: "ollama".into(),
                model: "qwen3-mini".into(),
                reasoning: ReasoningLevel::High,
            }
        );
        // ...y el perfil guardado sigue pidiendo el nivel admitido.
        let kept = store.select("adequate", &restricted, 100).unwrap();
        assert_eq!(kept.reasoning, ReasoningLevel::Medium);
    }

    #[test]
    fn predefined_profiles_only_request_supported_levels() {
        // Sin soporte completo, «Rápido» y «Profundo» se restringen al máximo
        // y mínimo que el modelo admite: nunca piden un nivel de fuera.
        let medium_only = predefined_profiles(&ModelOption {
            provider_id: "ollama".into(),
            model: "qwen3-mini".into(),
            reasoning: vec![ReasoningLevel::Medium],
        });
        assert_eq!(medium_only[0].reasoning, ReasoningLevel::Medium);
        assert_eq!(medium_only[1].reasoning, ReasoningLevel::Medium);
        let partial = predefined_profiles(&ModelOption {
            provider_id: "ollama".into(),
            model: "qwen3".into(),
            reasoning: vec![ReasoningLevel::High, ReasoningLevel::Low],
        });
        assert_eq!(partial[0].reasoning, ReasoningLevel::Low);
        assert_eq!(partial[1].reasoning, ReasoningLevel::High);
    }

    #[test]
    fn temporary_profiles_need_a_prompt_and_expire() {
        let mut store = ProfileStore::new();
        let mut bare = temporary("bare", 200);
        bare.prompt = None;
        assert_eq!(
            store.add(bare, &catalog(), 100).unwrap_err(),
            ProfileError::TemporaryWithoutPrompt("bare".into())
        );
        store.add(temporary("temp", 200), &catalog(), 100).unwrap();
        assert!(store.select("temp", &catalog(), 150).is_ok());
        assert_eq!(
            store.select("temp", &catalog(), 200).unwrap_err(),
            ProfileError::Expired("temp".into())
        );
        assert!(store.list(200).is_empty());
    }

    #[test]
    fn temporary_profiles_require_a_future_expiration() {
        let mut store = ProfileStore::new();
        let mut open_ended = temporary("open", 500);
        open_ended.expires_at = None;
        assert_eq!(
            store.add(open_ended, &catalog(), 100).unwrap_err(),
            ProfileError::TemporaryWithoutExpiration("open".into())
        );
        // El vencimiento debe ser futuro ya al agregarse, no solo al usarse.
        assert_eq!(
            store
                .add(temporary("pasado", 50), &catalog(), 100)
                .unwrap_err(),
            ProfileError::Expired("pasado".into())
        );
        // El borde: vencer «ahora» ya cuenta como vencido (estrictamente futuro).
        assert_eq!(
            store
                .add(temporary("borde", 100), &catalog(), 100)
                .unwrap_err(),
            ProfileError::Expired("borde".into())
        );
        store.add(temporary("temp", 300), &catalog(), 100).unwrap();
        // Una actualización tampoco puede dejar el vencimiento no futuro.
        assert_eq!(
            store
                .update("temp", temporary("temp", 100), &catalog(), 150)
                .unwrap_err(),
            ProfileError::Expired("temp".into())
        );
    }

    #[test]
    fn profiles_need_a_clean_id_and_name() {
        let mut store = ProfileStore::new();
        for invalid_id in ["", "   ", "revisor ", " revisor", "Revisor", "re visor"] {
            assert_eq!(
                store
                    .add(permanent(invalid_id), &catalog(), 100)
                    .unwrap_err(),
                ProfileError::InvalidId(invalid_id.into())
            );
        }
        let mut blank = permanent("sin-nombre");
        blank.name = "   ".into();
        assert_eq!(
            store.add(blank, &catalog(), 100).unwrap_err(),
            ProfileError::BlankName("sin-nombre".into())
        );
        // Ningún rechazo dejó un perfil guardado.
        assert!(store.list(100).is_empty());
    }

    /// El predicado público de formato es el mismo que aplica el alta: el
    /// límite es de caracteres ASCII del alfabeto `[a-z0-9_-]`.
    #[test]
    fn is_profile_id_accepts_exactly_the_storable_format() {
        assert!(is_profile_id("predefined-rapido"));
        assert!(is_profile_id("revisor_1"));
        assert!(is_profile_id(&"a".repeat(MAX_PROFILE_ID_CHARS)));
        for invalid in [
            "",
            "   ",
            " revisor",
            "revisor ",
            "re visor",
            "Revisor",
            "REVISOR",
            "revisor.1",
            "revisor/1",
            "ámbito",
            &"a".repeat(MAX_PROFILE_ID_CHARS + 1),
        ] {
            assert!(!is_profile_id(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn updates_reject_expired_temporaries_instead_of_reviving_them() {
        let mut store = ProfileStore::new();
        store.add(temporary("temp", 200), &catalog(), 100).unwrap();
        // Un reemplazo con vencimiento futuro no revive al temporal vencido...
        assert_eq!(
            store
                .update("temp", temporary("temp", 500), &catalog(), 300)
                .unwrap_err(),
            ProfileError::Expired("temp".into())
        );
        // ...ni siquiera en el límite: vencer «ahora» ya es estar vencido.
        assert_eq!(
            store
                .update("temp", temporary("temp", 500), &catalog(), 200)
                .unwrap_err(),
            ProfileError::Expired("temp".into())
        );
        // El guardado conserva su vencimiento original (sigue vigente hasta 200).
        assert_eq!(
            store.select("temp", &catalog(), 199).unwrap().expires_at,
            Some(200)
        );
    }

    #[test]
    fn admission_validates_name_shape_and_temporary_fields() {
        let mut store = ProfileStore::new();
        let mut blank = permanent("blank");
        blank.name = "   ".into();
        assert_eq!(
            store.add(blank, &catalog(), 100).unwrap_err(),
            ProfileError::BlankName("blank".into())
        );
        let mut prompted = permanent("prompted");
        prompted.prompt = Some("no corresponde".into());
        assert_eq!(
            store.add(prompted, &catalog(), 100).unwrap_err(),
            ProfileError::NonTemporaryFields("prompted".into())
        );
        let mut scheduled = permanent("scheduled");
        scheduled.expires_at = Some(500);
        assert_eq!(
            store.add(scheduled, &catalog(), 100).unwrap_err(),
            ProfileError::NonTemporaryFields("scheduled".into())
        );
        // Un vencimiento más allá del rango guardable no es admisible.
        let unbounded = temporary("unbounded", u64::MAX);
        assert_eq!(
            store.add(unbounded, &catalog(), 100).unwrap_err(),
            ProfileError::ExpirationOutOfRange("unbounded".into())
        );
    }

    #[test]
    fn updates_cannot_change_identity_or_kind() {
        let mut store = ProfileStore::new();
        store.add(permanent("main"), &catalog(), 100).unwrap();
        // Identidad: un reemplazo con otro id no renombra el perfil.
        assert_eq!(
            store
                .update("main", permanent("otro"), &catalog(), 100)
                .unwrap_err(),
            ProfileError::IdentityChange {
                id: "main".into(),
                replacement_id: "otro".into(),
            }
        );
        // Clase: un permanente no se vuelve temporal.
        assert_eq!(
            store
                .update("main", temporary("main", 400), &catalog(), 100)
                .unwrap_err(),
            ProfileError::KindChange {
                id: "main".into(),
                from: ProfileKind::Permanent,
                to: ProfileKind::Temporary,
            }
        );
        // Un temporal sigue siendo temporal aunque se renueve su vencimiento.
        store.add(temporary("temp", 200), &catalog(), 100).unwrap();
        store
            .update("temp", temporary("temp", 400), &catalog(), 110)
            .unwrap();
        assert_eq!(
            store.select("temp", &catalog(), 150).unwrap().expires_at,
            Some(400)
        );
        // El permanente quedó intacto tras los rechazos.
        assert_eq!(
            store.select("main", &catalog(), 100).unwrap().name,
            "Revisor"
        );
    }

    #[test]
    fn permanent_profiles_can_be_updated_to_another_evaluated_model() {
        let mut store = ProfileStore::new();
        store.add(permanent("main"), &catalog(), 100).unwrap();
        let mut replacement = permanent("main");
        replacement.provider_id = "openai".into();
        replacement.model = "gpt-x".into();
        replacement.reasoning = ReasoningLevel::High;
        store.update("main", replacement, &catalog(), 100).unwrap();
        let selected = store.select("main", &catalog(), 100).unwrap();
        assert_eq!(
            (selected.provider_id.as_str(), selected.model.as_str()),
            ("openai", "gpt-x")
        );
        assert_eq!(selected.reasoning, ReasoningLevel::High);
    }
}
