//! Perfiles de agente (fase 5): predefinidos, permanentes y temporales.
//!
//! Código puro: un perfil combina proveedor, modelo y nivel de razonamiento, y
//! solo es seleccionable si ese par proveedor+modelo está en el catálogo de
//! evaluados y —para los temporales— no venció. Nada aquí toca disco ni red.

/// Nivel de razonamiento pedido al modelo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReasoningLevel {
    Low,
    Medium,
    High,
}

/// Origen del perfil: define si puede editarse y si vence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileKind {
    /// Viene con la app; no se edita ni se borra.
    Predefined,
    /// Creado por el coordinador; persiste y se edita.
    Permanent,
    /// Con prompt propio y vencimiento; al vencer deja de ser seleccionable.
    Temporary,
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
    /// Vencimiento (segundos Unix); solo aplica a los temporales.
    pub expires_at: Option<u64>,
}

/// Par proveedor+modelo presente en el catálogo de evaluados.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub provider_id: String,
    pub model: String,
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
    /// Un temporal sin prompt propio no es válido.
    TemporaryWithoutPrompt(String),
    /// El temporal venció (`now` ya pasó su `expires_at`).
    Expired(String),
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
            Self::TemporaryWithoutPrompt(id) => {
                write!(f, "el perfil temporal «{id}» necesita un prompt propio")
            }
            Self::Expired(id) => write!(f, "el perfil temporal «{id}» venció"),
        }
    }
}

impl std::error::Error for ProfileError {}

/// Perfiles que trae la app, anclados al modelo evaluado por defecto dado.
///
/// Devuelve dos: uno rápido (razonamiento bajo) y uno profundo (alto). Sus
/// ids son estables y no colisionan con los creados por el coordinador.
pub fn predefined_profiles(default_model: &ModelOption) -> Vec<Profile> {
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
            id: "predefined-rapido".into(),
            name: "Rápido".into(),
            reasoning: ReasoningLevel::Low,
            ..base.clone()
        },
        Profile {
            id: "predefined-profundo".into(),
            name: "Profundo".into(),
            reasoning: ReasoningLevel::High,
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

    /// Valida y agrega un perfil. Falla si el id existe, si es un temporal sin
    /// prompt, o si su modelo no está en el catálogo.
    pub fn add(&mut self, profile: Profile, catalog: &[ModelOption]) -> Result<(), ProfileError> {
        if self.profiles.iter().any(|p| p.id == profile.id) {
            return Err(ProfileError::DuplicateId(profile.id));
        }
        validate(&profile, catalog, None)?;
        self.profiles.push(profile);
        Ok(())
    }

    /// Reemplaza el perfil `id`. Los predefinidos son inmutables.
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
        validate(&replacement, catalog, Some(now))?;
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

    /// Resuelve el perfil `id` para usar ahora: debe existir, no estar vencido
    /// y tener su modelo en el catálogo. Devuelve una copia lista para el host.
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
        validate(&profile, catalog, Some(now))?;
        Ok(profile)
    }
}

fn is_expired(profile: &Profile, now: u64) -> bool {
    profile.kind == ProfileKind::Temporary
        && profile.expires_at.is_some_and(|deadline| now >= deadline)
}

/// Reglas de admisión de un perfil; `now = None` solo se usa al agregar, donde
/// el vencimiento todavía no debería haber pasado si `expires_at` es futuro.
fn validate(
    profile: &Profile,
    catalog: &[ModelOption],
    now: Option<u64>,
) -> Result<(), ProfileError> {
    if profile.kind == ProfileKind::Temporary
        && profile
            .prompt
            .as_deref()
            .is_none_or(|prompt| prompt.trim().is_empty())
    {
        return Err(ProfileError::TemporaryWithoutPrompt(profile.id.clone()));
    }
    if let Some(now) = now
        && is_expired(profile, now)
    {
        return Err(ProfileError::Expired(profile.id.clone()));
    }
    let evaluated = catalog
        .iter()
        .any(|option| option.provider_id == profile.provider_id && option.model == profile.model);
    if !evaluated {
        return Err(ProfileError::ModelNotEvaluated {
            provider_id: profile.provider_id.clone(),
            model: profile.model.clone(),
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
            },
            ModelOption {
                provider_id: "openai".into(),
                model: "gpt-x".into(),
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
            store.add(rogue, &catalog()).unwrap_err(),
            ProfileError::ModelNotEvaluated {
                provider_id: "ollama".into(),
                model: "sin-evaluar".into(),
            }
        );
        store.add(permanent("ok"), &catalog()).unwrap();
        assert_eq!(
            store.add(permanent("ok"), &catalog()).unwrap_err(),
            ProfileError::DuplicateId("ok".into())
        );
        assert!(store.select("ok", &catalog(), 100).is_ok());
        assert_eq!(
            store.select("missing", &catalog(), 100).unwrap_err(),
            ProfileError::UnknownId("missing".into())
        );
    }

    #[test]
    fn temporary_profiles_need_a_prompt_and_expire() {
        let mut store = ProfileStore::new();
        let mut bare = temporary("bare", 200);
        bare.prompt = None;
        assert_eq!(
            store.add(bare, &catalog()).unwrap_err(),
            ProfileError::TemporaryWithoutPrompt("bare".into())
        );
        store.add(temporary("temp", 200), &catalog()).unwrap();
        assert!(store.select("temp", &catalog(), 150).is_ok());
        assert_eq!(
            store.select("temp", &catalog(), 200).unwrap_err(),
            ProfileError::Expired("temp".into())
        );
        assert!(store.list(200).is_empty());
    }

    #[test]
    fn permanent_profiles_can_be_updated_to_another_evaluated_model() {
        let mut store = ProfileStore::new();
        store.add(permanent("main"), &catalog()).unwrap();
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
