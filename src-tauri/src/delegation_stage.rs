//! En qué anda lo delegado desde un chat, para que el avatar lo muestre (TK #148).
//!
//! Cada etapa sale de un hecho observado por el orquestador; no hay porcentajes ni tiempos
//! estimados. Código puro: quien lo usa publica los cambios.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelegationStage {
    /// El subagente todavía no recibió su primera respuesta del modelo.
    Planning,
    /// El subagente ya pidió algo y sigue trabajando.
    Delegating,
    /// El subagente espera una herramienta.
    WaitingForTool,
    /// Quien delegó está trabajando con un resultado que ya leyó.
    Consolidating,
}

impl DelegationStage {
    pub fn as_str(self) -> &'static str {
        match self {
            DelegationStage::Planning => "planning",
            DelegationStage::Delegating => "delegating",
            DelegationStage::WaitingForTool => "waiting_for_tool",
            DelegationStage::Consolidating => "consolidating",
        }
    }
}

/// Las ejecuciones delegadas desde un chat y los chats que consolidan sus resultados.
#[derive(Debug, Default)]
pub struct Delegations {
    runs: HashMap<String, DelegationStage>,
    consolidating: HashSet<String>,
}

impl Delegations {
    /// Se delegó la ejecución `run` desde un chat.
    pub fn start(&mut self, run: &str) {
        self.runs.insert(run.to_owned(), DelegationStage::Planning);
    }

    /// El paso de una ejecución seguida: respondió el modelo o empezó o terminó una herramienta.
    /// Una que no se sigue (o ya terminó) no cambia nada.
    pub fn step(&mut self, run: &str, stage: DelegationStage) {
        if let Some(current) = self.runs.get_mut(run) {
            *current = stage;
        }
    }

    /// La ejecución terminó, como sea.
    pub fn finish(&mut self, run: &str) {
        self.runs.remove(run);
    }

    /// El chat leyó el resultado de algo que delegó y sigue trabajando.
    pub fn consolidate(&mut self, conversation: &str) {
        self.consolidating.insert(conversation.to_owned());
    }

    /// El chat terminó su respuesta, como sea.
    pub fn answered(&mut self, conversation: &str) {
        self.consolidating.remove(conversation);
    }

    /// La etapa a mostrar cuando hay varias cosas a la vez: gana la espera de una herramienta,
    /// después el trabajo, la planificación y la consolidación.
    pub fn stage(&self) -> Option<DelegationStage> {
        use DelegationStage::{Consolidating, Delegating, Planning, WaitingForTool};
        [WaitingForTool, Delegating, Planning]
            .into_iter()
            .find(|stage| self.runs.values().any(|current| current == stage))
            .or_else(|| (!self.consolidating.is_empty()).then_some(Consolidating))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_busiest_fact_wins_and_cancelling_leaves_nothing() {
        let mut all = Delegations::default();
        all.step("ajena", DelegationStage::WaitingForTool);
        assert_eq!(all.stage(), None);
        all.start("a");
        all.start("b");
        assert_eq!(all.stage(), Some(DelegationStage::Planning));
        all.step("a", DelegationStage::WaitingForTool);
        assert_eq!(all.stage(), Some(DelegationStage::WaitingForTool));
        all.step("a", DelegationStage::Delegating);
        assert_eq!(all.stage(), Some(DelegationStage::Delegating));
        all.consolidate("chat");
        all.finish("a");
        all.finish("b");
        assert_eq!(all.stage(), Some(DelegationStage::Consolidating));
        all.answered("chat");
        // Un aviso tardío de una ejecución terminada no la revive.
        all.step("a", DelegationStage::WaitingForTool);
        assert_eq!(all.stage(), None);
    }
}
