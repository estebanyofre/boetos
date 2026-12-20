#[macro_use]
mod log;
mod autostart_ipc;
mod chat_ipc;
mod contract;
mod conversation_ipc;
mod credential_ipc;
mod credentials;
mod data_dir;
mod export_case_ipc;
mod feedback_ipc;
mod gesture;
mod mcp_ipc;
mod memory_ipc;
mod native;
mod oauth_ipc;
mod orchestra_ipc;
mod orchestrator;
mod picker_ipc;
mod placement;
mod profile_ipc;
pub mod review_executor;
mod review_ipc;
mod settings;
mod shell;
mod skill_ipc;
mod splash;
mod task_ipc;
mod theme_ipc;
mod themes;
mod voice_ipc;

pub fn run() -> tauri::Result<()> {
    shell::run()
}
