//! Workflows de Boetos: definición, validación y catálogo de componentes.
//!
//! Dominio puro: no importa Tauri, Tokio ni SQLite. Este crate dice **qué es**
//! un workflow válido y **qué componentes existen**; ejecutarlo es de otro
//! módulo y persistirlo es de un adaptador de almacenamiento (por ahora SQLite,
//! en `boetos-tasks`). Ver [ADR-0008](../../../Docs/adr/0008-workflows.md).

pub mod catalog;
pub mod cron;
pub mod engine;
pub mod expr;
pub mod model;
pub mod repository;
pub mod search;
pub mod summarize;
mod taint;
pub mod templates;
pub mod validate;

pub use catalog::{Catalog, Category, ComponentSpec, ComponentSummary, PermissionNeed, Risk};
pub use engine::{Engine, EngineError, EngineEvent, EngineLimits, StartOutcome, StartRequest};
pub use expr::{ExprError, Expressions};
pub use model::*;
pub use repository::{
    MemoryWorkflowStore, SaveWorkflow, StoreError, WorkflowOrigin, WorkflowRecord, WorkflowStatus,
    WorkflowStore, WorkflowSummary, WorkflowVersionInfo, check_saveable,
};
pub use search::{describe, search};
pub use summarize::{
    WorkflowSummaryText, max_risk, summarize, widens_any, widens_permissions, with_sub_workflows,
};
pub use templates::templates;
pub use validate::{Issue, WorkflowLookup, validate, validate_sub_workflows};
