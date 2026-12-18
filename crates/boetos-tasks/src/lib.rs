//! Task lifecycle and persistence, independent of the desktop host.

mod conversation;
mod delegation;
mod domain;
mod executor;
mod feedback;
mod memory;
mod preferences;
mod repository;
mod service;
mod sqlite;

pub use conversation::*;
pub use delegation::*;
pub use domain::*;
pub use executor::*;
pub use feedback::*;
pub use memory::MemoryRepository;
pub use preferences::*;
pub use repository::*;
pub use service::*;
pub use sqlite::SqliteRepository;
