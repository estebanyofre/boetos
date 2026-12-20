//! Conectores (fase 6): correo y calendario con borradores y envío aprobado.
//!
//! Código puro: modela cuentas con credencial revocable y borradores cuyo
//! envío exige aprobación explícita y credencial vigente. Ningún conector
//! real habla con red desde aquí; un adaptador futuro consume estas reglas.

/// Tipo de conector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorKind {
    Mail,
    Calendar,
}

/// Una cuenta conectada. La credencial vive fuera (almacén del sistema); aquí
/// solo se guarda su referencia y si fue revocada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connector {
    pub id: String,
    pub kind: ConnectorKind,
    pub account_label: String,
    /// Referencia a la credencial en el almacén del sistema operativo.
    pub credential_ref: String,
    /// `true` tras revocar: el conector ya no puede crear ni enviar nada.
    pub revoked: bool,
}

/// Estado de un borrador en su ciclo de vida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftState {
    /// Recién creado; todavía no se puede enviar.
    Draft,
    /// Aprobado explícitamente; listo para enviar si la credencial sigue vigente.
    Approved,
    /// Enviado.
    Sent,
    /// Descartado por el usuario.
    Discarded,
}

/// Un borrador de correo o de evento, antes de salir del equipo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub id: String,
    pub connector_id: String,
    /// Asunto del correo o título del evento.
    pub title: String,
    pub body: String,
    pub state: DraftState,
}

/// Por qué una operación de conector no prospera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectorError {
    /// Ya hay un conector con ese id.
    DuplicateConnector(String),
    /// No hay un conector con ese id.
    UnknownConnector(String),
    /// La credencial fue revocada (o el conector no tiene una vigente).
    CredentialRevoked(String),
    /// No hay un borrador con ese id.
    UnknownDraft(String),
    /// El id ya identifica otro borrador, incluso si fue descartado.
    DuplicateDraft(String),
    /// El borrador no está en el estado que la operación exige.
    InvalidTransition { draft_id: String, from: DraftState },
}

impl std::fmt::Display for ConnectorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateConnector(id) => write!(f, "ya existe el conector «{id}»"),
            Self::UnknownConnector(id) => write!(f, "no existe el conector «{id}»"),
            Self::CredentialRevoked(id) => write!(f, "la credencial de «{id}» está revocada"),
            Self::UnknownDraft(id) => write!(f, "no existe el borrador «{id}»"),
            Self::DuplicateDraft(id) => write!(f, "ya existe el borrador «{id}»"),
            Self::InvalidTransition { draft_id, from } => {
                write!(f, "el borrador «{draft_id}» está en estado {from:?}")
            }
        }
    }
}

impl std::error::Error for ConnectorError {}

/// Almacén de conectores y sus borradores con las reglas de envío.
#[derive(Debug, Clone, Default)]
pub struct ConnectorStore {
    connectors: Vec<Connector>,
    drafts: Vec<Draft>,
}

impl ConnectorStore {
    /// Almacén vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registra un conector. Falla si el id ya existe.
    pub fn register(&mut self, connector: Connector) -> Result<(), ConnectorError> {
        if self.connectors.iter().any(|c| c.id == connector.id) {
            return Err(ConnectorError::DuplicateConnector(connector.id));
        }
        self.connectors.push(connector);
        Ok(())
    }

    /// Revoca la credencial de un conector: desde ahora no crea ni envía.
    /// Los borradores existentes conservan su estado, pero enviar queda bloqueado.
    pub fn revoke(&mut self, connector_id: &str) -> Result<(), ConnectorError> {
        let connector = self.connector_mut(connector_id)?;
        connector.revoked = true;
        Ok(())
    }

    /// Rehabilita un conector revocado (nueva credencial en el almacén del sistema).
    pub fn reinstate(&mut self, connector_id: &str) -> Result<(), ConnectorError> {
        let connector = self.connector_mut(connector_id)?;
        connector.revoked = false;
        Ok(())
    }

    /// Exige id nuevo, estado `Draft` y credencial vigente. Rechaza estados
    /// precargados para que la aprobación pase siempre por `approve`.
    pub fn create_draft(&mut self, draft: Draft) -> Result<Draft, ConnectorError> {
        if draft.state != DraftState::Draft {
            return Err(ConnectorError::InvalidTransition {
                draft_id: draft.id,
                from: draft.state,
            });
        }
        if self.drafts.iter().any(|existing| existing.id == draft.id) {
            return Err(ConnectorError::DuplicateDraft(draft.id));
        }
        let connector = self.connector(&draft.connector_id)?;
        if connector.revoked {
            return Err(ConnectorError::CredentialRevoked(
                draft.connector_id.clone(),
            ));
        }
        self.drafts.push(draft.clone());
        Ok(draft)
    }

    /// Aprueba un borrador en estado `Draft`, sin enviarlo todavía.
    pub fn approve(&mut self, draft_id: &str) -> Result<Draft, ConnectorError> {
        let draft = self.draft_mut(draft_id)?;
        if draft.state != DraftState::Draft {
            return Err(ConnectorError::InvalidTransition {
                draft_id: draft_id.into(),
                from: draft.state,
            });
        }
        draft.state = DraftState::Approved;
        Ok(draft.clone())
    }

    /// Envía un borrador aprobado. Sin aprobación previa o con la credencial
    /// revocada, no sale nada: doble candado deliberado.
    pub fn send(&mut self, draft_id: &str) -> Result<Draft, ConnectorError> {
        let (state, connector_id) = {
            let draft = self
                .drafts
                .iter()
                .find(|d| d.id == draft_id)
                .ok_or_else(|| ConnectorError::UnknownDraft(draft_id.to_string()))?;
            (draft.state, draft.connector_id.clone())
        };
        if state != DraftState::Approved {
            return Err(ConnectorError::InvalidTransition {
                draft_id: draft_id.into(),
                from: state,
            });
        }
        if self.connector(&connector_id)?.revoked {
            return Err(ConnectorError::CredentialRevoked(connector_id));
        }
        let draft = self.draft_mut(draft_id)?;
        draft.state = DraftState::Sent;
        Ok(draft.clone())
    }

    /// Descarta un borrador que todavía no fue enviado.
    pub fn discard(&mut self, draft_id: &str) -> Result<Draft, ConnectorError> {
        let draft = self.draft_mut(draft_id)?;
        if matches!(draft.state, DraftState::Sent | DraftState::Discarded) {
            return Err(ConnectorError::InvalidTransition {
                draft_id: draft_id.into(),
                from: draft.state,
            });
        }
        draft.state = DraftState::Discarded;
        Ok(draft.clone())
    }

    fn connector(&self, id: &str) -> Result<&Connector, ConnectorError> {
        self.connectors
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| ConnectorError::UnknownConnector(id.to_string()))
    }

    fn connector_mut(&mut self, id: &str) -> Result<&mut Connector, ConnectorError> {
        self.connectors
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| ConnectorError::UnknownConnector(id.to_string()))
    }

    fn draft_mut(&mut self, id: &str) -> Result<&mut Draft, ConnectorError> {
        self.drafts
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or_else(|| ConnectorError::UnknownDraft(id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail_store() -> ConnectorStore {
        let mut store = ConnectorStore::new();
        store
            .register(Connector {
                id: "mail-1".into(),
                kind: ConnectorKind::Mail,
                account_label: "Esteban <e@example.test>".into(),
                credential_ref: "mail-1".into(),
                revoked: false,
            })
            .unwrap();
        store
    }

    fn draft(id: &str) -> Draft {
        Draft {
            id: id.into(),
            connector_id: "mail-1".into(),
            title: "Resumen".into(),
            body: "Contenido".into(),
            state: DraftState::Draft,
        }
    }

    #[test]
    fn rejects_preapproved_and_duplicate_drafts() {
        let mut store = mail_store();
        let mut forged = draft("x");
        forged.state = DraftState::Approved;
        assert!(matches!(
            store.create_draft(forged),
            Err(ConnectorError::InvalidTransition { .. })
        ));
        store.create_draft(draft("x")).unwrap();
        assert_eq!(
            store.create_draft(draft("x")),
            Err(ConnectorError::DuplicateDraft("x".into()))
        );
        assert!(store.send("x").is_err());
    }

    #[test]
    fn a_draft_can_only_be_sent_after_explicit_approval() {
        let mut store = mail_store();
        store.create_draft(draft("d1")).unwrap();
        assert_eq!(
            store.send("d1").unwrap_err(),
            ConnectorError::InvalidTransition {
                draft_id: "d1".into(),
                from: DraftState::Draft,
            }
        );
        assert_eq!(store.approve("d1").unwrap().state, DraftState::Approved);
        assert_eq!(store.send("d1").unwrap().state, DraftState::Sent);
        assert_eq!(
            store.send("d1").unwrap_err(),
            ConnectorError::InvalidTransition {
                draft_id: "d1".into(),
                from: DraftState::Sent,
            }
        );
    }

    #[test]
    fn revoking_the_credential_blocks_creating_and_sending() {
        let mut store = mail_store();
        store.create_draft(draft("d1")).unwrap();
        store.approve("d1").unwrap();
        store.revoke("mail-1").unwrap();
        assert_eq!(
            store.send("d1").unwrap_err(),
            ConnectorError::CredentialRevoked("mail-1".into())
        );
        assert_eq!(
            store.create_draft(draft("d2")).unwrap_err(),
            ConnectorError::CredentialRevoked("mail-1".into())
        );
        store.reinstate("mail-1").unwrap();
        assert_eq!(store.send("d1").unwrap().state, DraftState::Sent);
    }

    #[test]
    fn drafts_can_be_discarded_before_sending() {
        let mut store = mail_store();
        store.create_draft(draft("d1")).unwrap();
        assert_eq!(store.discard("d1").unwrap().state, DraftState::Discarded);
        assert_eq!(
            store.approve("d1").unwrap_err(),
            ConnectorError::InvalidTransition {
                draft_id: "d1".into(),
                from: DraftState::Discarded,
            }
        );
    }

    #[test]
    fn unknown_connectors_and_drafts_are_reported() {
        let mut store = mail_store();
        let mut stray = draft("x");
        stray.connector_id = "nope".into();
        assert_eq!(
            store.create_draft(stray).unwrap_err(),
            ConnectorError::UnknownConnector("nope".into())
        );
        assert_eq!(
            store.approve("missing").unwrap_err(),
            ConnectorError::UnknownDraft("missing".into())
        );
        assert_eq!(
            store
                .register(Connector {
                    id: "mail-1".into(),
                    kind: ConnectorKind::Calendar,
                    account_label: "dup".into(),
                    credential_ref: "dup".into(),
                    revoked: false,
                })
                .unwrap_err(),
            ConnectorError::DuplicateConnector("mail-1".into())
        );
    }
}
