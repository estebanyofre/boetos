//! Task lifecycle and persistence, independent of the desktop host.

mod action_catalog;
mod agent_result;
mod approval;
mod catalog;
mod chat_images;
mod conversation;
mod delegation;
mod domain;
mod executor;
mod feedback;
mod file_copies;
mod limits;
mod mcp;
mod memories;
mod memory;
mod orchestration;
mod packages;
mod preferences;
mod profiles;
mod programs;
mod project_files;
mod project_watch;
mod projects;
mod reminders;
mod repository;
mod risk;
mod service;
mod sqlite;
mod tools;

pub use action_catalog::*;
pub use agent_result::*;
pub use approval::*;
pub use boetos_workflows::cron::{CronError, CronSchedule};
pub use catalog::*;
pub use chat_images::*;
pub use conversation::*;
pub use delegation::*;
pub use domain::*;
pub use executor::*;
pub use feedback::*;
pub use file_copies::*;
pub use limits::*;
pub use mcp::{
    FolderError, McpHttp, McpStdio, SIGN_IN_TIMEOUT, ServerInfo, SignInError, allowed_folder,
    sign_in, skills,
};
pub use memories::*;
pub use memory::MemoryRepository;
pub use orchestration::*;
pub use packages::*;
pub use preferences::*;
pub use profiles::*;
pub use programs::*;
pub use project_files::*;
pub use project_watch::*;
pub use projects::*;
pub use reminders::*;
pub use repository::*;
pub use risk::*;
pub use service::*;
pub use sqlite::SqliteRepository;
pub use sqlite::approval::*;
pub use sqlite::chat_memory;
pub use sqlite::gateway::*;
pub use sqlite::skills::*;
pub use tools::*;
