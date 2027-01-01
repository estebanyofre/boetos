#[macro_use]
mod log;
mod agent_host;
mod autostart_ipc;
mod briefing;
mod cards;
mod chat_ipc;
mod chat_memory;
mod chatgpt_ipc;
mod clock;
mod computer;
mod contract;
mod conversation_ipc;
mod credential_ipc;
mod credentials;
mod data_dir;
mod delegation_stage;
mod desktop_host;
mod desktop_open;
mod export_case_ipc;
mod feedback_ipc;
mod file_changes_ipc;
mod gesture;
mod goal;
mod host_text;
mod lessons;
mod limits_ipc;
mod local_triggers;
mod mcp_error;
mod mcp_ipc;
mod memory_ipc;
mod native;
mod observe;
mod orchestra_ipc;
mod orchestrator;
mod picker_ipc;
mod placement;
mod profile_ipc;
mod remote_ipc;
pub mod review_executor;
mod review_ipc;
mod settings;
mod settings_registry;
mod shell;
mod shortcuts;
mod skill_ipc;
mod splash;
mod task_ipc;
mod theme_ipc;
mod themes;
mod ui_settings;
mod voice_ipc;
mod workflow_grants;
mod workflow_ipc;
mod workflows_window;

pub fn run() -> tauri::Result<()> {
    shell::run()
}
