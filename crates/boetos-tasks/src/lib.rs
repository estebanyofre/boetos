//! Task lifecycle and persistence, independent of the desktop host.

mod catalog;
mod connectors;
mod conversation;
mod delegation;
mod domain;
mod executor;
mod feedback;
mod mcp;
mod memory;
mod orchestration;
mod packages;
mod preferences;
mod profiles;
mod repository;
mod service;
mod sqlite;
mod tools;

pub use catalog::*;
pub use connectors::*;
pub use conversation::*;
pub use delegation::*;
pub use domain::*;
pub use executor::*;
pub use feedback::*;
pub use mcp::McpStdio;
pub use memory::MemoryRepository;
pub use orchestration::*;
pub use packages::*;
pub use preferences::*;
pub use profiles::*;
pub use repository::*;
pub use service::*;
pub use sqlite::SqliteRepository;
pub use sqlite::gateway::*;
pub use sqlite::skills::*;
pub use tools::*;
