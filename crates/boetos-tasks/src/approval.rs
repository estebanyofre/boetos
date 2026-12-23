//! Cuándo un agente necesita el permiso de la persona.
//!
//! Es la única regla de aprobación de la app: acciones del agente, herramientas MCP y
//! workflows preguntan acá en vez de decidir cada uno por su cuenta.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Cuánto control quiere la persona en un chat. Lo cambia solo ella, nunca un agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalLevel {
    /// Pide permiso siempre, también para leer.
    Manual,
    /// Lee sin preguntar; lo que tiene efectos pide permiso.
    #[default]
    SemiAutomatic,
    /// No pide permisos.
    Automatic,
}

impl ApprovalLevel {
    /// Nombre estable, el mismo que se guarda en la base.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::SemiAutomatic => "semi_automatic",
            Self::Automatic => "automatic",
        }
    }

    /// Nivel con ese nombre, o `None` si no existe.
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Manual, Self::SemiAutomatic, Self::Automatic]
            .into_iter()
            .find(|level| level.as_str() == value)
    }
}

/// Qué causa una acción.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Ni lee datos de la persona ni cambia nada (por ejemplo, buscar en el catálogo).
    None,
    /// Lee datos de la persona o de un servicio.
    Read,
    /// Cambia algo, avisa, gasta o envía.
    Write,
}

/// Qué hacer con una acción.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Pedir permiso. Con `can_remember` la tarjeta ofrece «Permitir siempre».
    Ask {
        can_remember: bool,
    },
}

/// Decide si una acción corre o pide permiso.
///
/// `remembered` dice si la persona ya eligió «Permitir siempre» para exactamente esto; en
/// [`ApprovalLevel::Manual`] no cuenta, porque ahí se pregunta cada vez.
pub fn approval_for(level: ApprovalLevel, effect: Effect, remembered: bool) -> Verdict {
    match (level, effect) {
        (_, Effect::None) | (ApprovalLevel::Automatic, _) => Verdict::Allow,
        (ApprovalLevel::Manual, _) => Verdict::Ask {
            can_remember: false,
        },
        (ApprovalLevel::SemiAutomatic, Effect::Read) => Verdict::Allow,
        (ApprovalLevel::SemiAutomatic, Effect::Write) if remembered => Verdict::Allow,
        (ApprovalLevel::SemiAutomatic, Effect::Write) => Verdict::Ask { can_remember: true },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_table_of_level_effect_and_permission() {
        use ApprovalLevel::{Automatic, Manual, SemiAutomatic};
        const ONCE: Verdict = Verdict::Ask {
            can_remember: false,
        };
        const REMEMBER: Verdict = Verdict::Ask { can_remember: true };
        for (level, effect, fresh, remembered) in [
            (Manual, Effect::None, Verdict::Allow, Verdict::Allow),
            (Manual, Effect::Read, ONCE, ONCE),
            (Manual, Effect::Write, ONCE, ONCE),
            (SemiAutomatic, Effect::None, Verdict::Allow, Verdict::Allow),
            (SemiAutomatic, Effect::Read, Verdict::Allow, Verdict::Allow),
            (SemiAutomatic, Effect::Write, REMEMBER, Verdict::Allow),
            (Automatic, Effect::None, Verdict::Allow, Verdict::Allow),
            (Automatic, Effect::Read, Verdict::Allow, Verdict::Allow),
            (Automatic, Effect::Write, Verdict::Allow, Verdict::Allow),
        ] {
            assert_eq!(
                approval_for(level, effect, false),
                fresh,
                "{level:?} {effect:?}"
            );
            assert_eq!(
                approval_for(level, effect, true),
                remembered,
                "{level:?} {effect:?} con permiso"
            );
        }
    }

    #[test]
    fn names_round_trip_and_the_default_is_semi_automatic() {
        for name in ["manual", "semi_automatic", "automatic"] {
            assert_eq!(ApprovalLevel::parse(name).unwrap().as_str(), name);
        }
        assert_eq!(ApprovalLevel::parse("total"), None);
        assert_eq!(ApprovalLevel::default(), ApprovalLevel::SemiAutomatic);
    }
}
