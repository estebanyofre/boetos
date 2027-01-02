#[path = "../contract.rs"]
#[allow(dead_code)]
mod contract;

use std::{env, fs, io, path::PathBuf};

use boetos::review_executor::{
    ReviewCallKind, ReviewCallMetrics, ReviewChange, ReviewChangeKind, ReviewEmptyBody,
    ReviewGroupsBody, ReviewLanguage, ReviewLineRange, ReviewOmission, ReviewOmissionReason,
    ReviewOutputBody, ReviewReference, ReviewResultBody, ReviewRisk, ReviewSubtask,
    ReviewTokenUsage, ReviewValidation, ReviewValidationIssue, ReviewValidationReport,
    ReviewValidationWarning,
};
use boetos_tasks::{
    ActivityEvent, ActivitySnapshot, Attempt, AttemptState, ConversationMatch, ErrorCode,
    EventType, Stage, StartTaskInput, StartedTask, StreamChunk, Task, TaskHistoryCursor,
    TaskResult,
};
use contract::AvatarScaleEvent;
use contract::ExportCaseIpcError;
use contract::ExportFileInfo;
use contract::FeedbackIpcError;
use contract::{
    AppSettings, AppSettingsView, AvatarPoint, ChangeKindView, CredentialIpcError,
    CredentialStatus, DemoActivity, DemoStage, DemoState, DestinationKind, DestinationView,
    GestureEvent, GestureVelocity, HitRegion, LanguageSetting, ManifestFileView,
    OmissionReasonView, OmissionView, OutputModeSetting, ReviewGroupView, ReviewIpcError,
    ReviewPlanView, ShellSnapshot, TaskIpcError, WindowVisibility,
};
use contract::{
    BriefingPreference, BriefingRequest, BriefingSettings, BriefingView, ChatMemoryView,
    ConversationIpcError, GoalView, LessonRequest, LessonSettings, LessonView, SkillVersionView,
};
use contract::{CatalogEntryView, CatalogMetricsView};
use contract::{
    CatalogItemView, CatalogKindView, ProfileInput, ProfileIpcError, ProfileKindView,
    ProfileModelOptionView, ProfileView, ProfilesView, ReasoningLevelView, RevokedItemView,
    RevokedItemsView,
};
use ts_rs::{Config, TS};

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    let check = args.next_if_eq("--check").is_some();
    let path = args.next().map(PathBuf::from).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "uso: export_ipc [--check] <archivo>",
        )
    })?;
    let config = Config::default();
    let declarations = [
        contract::ChatProviderKind::decl(&config),
        contract::ChatConfig::decl(&config),
        contract::SavedKeyView::decl(&config),
        contract::ChatConfigView::decl(&config),
        contract::VoiceEngineView::decl(&config),
        contract::VoiceSideConfig::decl(&config),
        contract::VoiceConfig::decl(&config),
        contract::VoiceConfigView::decl(&config),
        contract::VoiceSpeech::decl(&config),
        contract::ChatModelView::decl(&config),
        contract::ChatFragment::decl(&config),
        contract::SkillAction::decl(&config),
        contract::RemoteAction::decl(&config),
        contract::RemoteView::decl(&config),
        contract::RemotePairingView::decl(&config),
        contract::RemoteDeviceView::decl(&config),
        contract::RemoteLevelView::decl(&config),
        contract::ThemeEffectView::decl(&config),
        contract::ThemePaletteView::decl(&config),
        contract::ThemeEllipseView::decl(&config),
        contract::ThemeView::decl(&config),
        contract::ThemeWarningView::decl(&config),
        contract::ThemeListView::decl(&config),
        contract::ThemeAction::decl(&config),
        contract::MemoryView::decl(&config),
        contract::MemoryLinkView::decl(&config),
        contract::MemoryBoard::decl(&config),
        contract::MemoryAction::decl(&config),
        contract::SkillView::decl(&config),
        contract::AgentView::decl(&config),
        contract::AgentInput::decl(&config),
        contract::RunView::decl(&config),
        contract::LimitsView::decl(&config),
        contract::HistoryCountView::decl(&config),
        contract::ReminderView::decl(&config),
        contract::ComputerWindowView::decl(&config),
        contract::ComputerLogView::decl(&config),
        contract::ComputerView::decl(&config),
        contract::BrowserAction::decl(&config),
        contract::BrowserLoginView::decl(&config),
        contract::BrowserView::decl(&config),
        contract::ContactAction::decl(&config),
        contract::ContactView::decl(&config),
        contract::ContactMessageView::decl(&config),
        contract::ContactsView::decl(&config),
        contract::ObservedView::decl(&config),
        contract::ObserveProposalView::decl(&config),
        contract::ObserveView::decl(&config),
        contract::RunStepView::decl(&config),
        contract::TriggerView::decl(&config),
        contract::CronPreview::decl(&config),
        contract::ChatGptView::decl(&config),
        contract::ProjectView::decl(&config),
        contract::TriggerInput::decl(&config),
        contract::OrchestraAction::decl(&config),
        boetos_tasks::ApprovalLevel::decl(&config),
        contract::ActionGrantView::decl(&config),
        contract::OrchestraView::decl(&config),
        contract::WorkflowAction::decl(&config),
        contract::WorkflowSummaryView::decl(&config),
        contract::WorkflowProposalView::decl(&config),
        contract::WorkflowLatestRun::decl(&config),
        contract::WorkflowView::decl(&config),
        contract::WorkflowRunInput::decl(&config),
        contract::WorkflowStarted::decl(&config),
        contract::WorkflowRunsView::decl(&config),
        contract::WorkflowSchedulerView::decl(&config),
        contract::WorkflowPause::decl(&config),
        contract::WorkflowSchedulerInput::decl(&config),
        contract::McpAction::decl(&config),
        contract::McpFolderView::decl(&config),
        contract::McpSandboxView::decl(&config),
        contract::McpToolView::decl(&config),
        contract::McpServerView::decl(&config),
        contract::McpAuditView::decl(&config),
        contract::McpView::decl(&config),
        contract::McpApproval::decl(&config),
        contract::McpResult::decl(&config),
        contract::ProposalResult::decl(&config),
        contract::McpGrantAction::decl(&config),
        contract::McpGrantView::decl(&config),
        DemoState::decl(&config),
        DemoStage::decl(&config),
        DemoActivity::decl(&config),
        ShellSnapshot::decl(&config),
        WindowVisibility::decl(&config),
        AvatarPoint::decl(&config),
        HitRegion::decl(&config),
        GestureEvent::decl(&config),
        AvatarScaleEvent::decl(&config),
        GestureVelocity::decl(&config),
        serde_json::Value::decl(&config),
        AttemptState::decl(&config),
        Stage::decl(&config),
        ErrorCode::decl(&config),
        EventType::decl(&config),
        StartTaskInput::decl(&config),
        StartedTask::decl(&config),
        TaskResult::decl(&config),
        boetos_tasks::AttemptMetadata::decl(&config),
        Attempt::decl(&config),
        Task::decl(&config),
        TaskHistoryCursor::decl(&config),
        ActivitySnapshot::decl(&config),
        ActivityEvent::decl(&config),
        StreamChunk::decl(&config),
        TaskIpcError::decl(&config),
        CredentialStatus::decl(&config),
        CredentialIpcError::decl(&config),
        OutputModeSetting::decl(&config),
        LanguageSetting::decl(&config),
        contract::FileChangeKind::decl(&config),
        contract::FileChangeView::decl(&config),
        contract::FileSetState::decl(&config),
        contract::FileSetView::decl(&config),
        contract::FileConflictMode::decl(&config),
        contract::FileRestoreView::decl(&config),
        contract::ShortcutAction::decl(&config),
        contract::ShortcutSource::decl(&config),
        contract::ShortcutView::decl(&config),
        AppSettings::decl(&config),
        AppSettingsView::decl(&config),
        DestinationKind::decl(&config),
        DestinationView::decl(&config),
        ChangeKindView::decl(&config),
        OmissionReasonView::decl(&config),
        ManifestFileView::decl(&config),
        ReviewGroupView::decl(&config),
        OmissionView::decl(&config),
        ReviewPlanView::decl(&config),
        ReviewIpcError::decl(&config),
        boetos_tasks::Conversation::decl(&config),
        boetos_tasks::MessageRole::decl(&config),
        boetos_tasks::MessageStatus::decl(&config),
        boetos_tasks::Message::decl(&config),
        ConversationIpcError::decl(&config),
        ChatMemoryView::decl(&config),
        GoalView::decl(&config),
        BriefingSettings::decl(&config),
        BriefingPreference::decl(&config),
        BriefingRequest::decl(&config),
        BriefingView::decl(&config),
        SkillVersionView::decl(&config),
        LessonSettings::decl(&config),
        LessonRequest::decl(&config),
        LessonView::decl(&config),
        ConversationMatch::decl(&config),
        FeedbackIpcError::decl(&config),
        CatalogMetricsView::decl(&config),
        CatalogEntryView::decl(&config),
        ReasoningLevelView::decl(&config),
        ProfileKindView::decl(&config),
        CatalogKindView::decl(&config),
        ProfileView::decl(&config),
        ProfileInput::decl(&config),
        ProfileModelOptionView::decl(&config),
        ProfilesView::decl(&config),
        CatalogItemView::decl(&config),
        RevokedItemView::decl(&config),
        RevokedItemsView::decl(&config),
        ProfileIpcError::decl(&config),
        ExportFileInfo::decl(&config),
        ExportCaseIpcError::decl(&config),
        ReviewLanguage::decl(&config),
        ReviewChange::decl(&config),
        ReviewRisk::decl(&config),
        ReviewOutputBody::decl(&config),
        ReviewGroupsBody::decl(&config),
        ReviewEmptyBody::decl(&config),
        ReviewResultBody::decl(&config),
        ReviewChangeKind::decl(&config),
        ReviewLineRange::decl(&config),
        ReviewReference::decl(&config),
        ReviewValidationIssue::decl(&config),
        ReviewValidationWarning::decl(&config),
        ReviewValidationReport::decl(&config),
        ReviewCallKind::decl(&config),
        ReviewTokenUsage::decl(&config),
        ReviewCallMetrics::decl(&config),
        ReviewSubtask::decl(&config),
        ReviewValidation::decl(&config),
        ReviewOmissionReason::decl(&config),
        ReviewOmission::decl(&config),
    ];
    let mut output = String::from("// Generado desde src-tauri/src/contract.rs. No editar.\n");
    output.push_str("import type { Workflow } from './workflow-ipc/Workflow';\n");
    output.push_str("import type { Issue } from './workflow-ipc/Issue';\n");
    output.push_str("import type { ComponentSummary } from './workflow-ipc/ComponentSummary';\n");
    output.push_str("import type { ComponentSpec } from './workflow-ipc/ComponentSpec';\n");
    output.push_str("import type { Risk } from './workflow-ipc/Risk';\n");
    output.push_str(
        "import type { WorkflowVersionInfo } from './workflow-ipc/WorkflowVersionInfo';\n",
    );
    output.push_str("import type { WorkflowRecord } from './workflow-ipc/WorkflowRecord';\n");
    output.push_str("import type { TriggerDef } from './workflow-ipc/TriggerDef';\n");
    output.push_str("import type { WorkflowSummary } from './workflow-ipc/WorkflowSummary';\n");
    output.push_str("import type { RunRecord } from './workflow-ipc/RunRecord';\n");
    output.push_str("import type { RunState } from './workflow-ipc/RunState';\n");
    output.push_str("import type { StepRecord } from './workflow-ipc/StepRecord';\n");
    output.push_str("import type { SchedulerConfig } from './workflow-ipc/SchedulerConfig';\n");
    output.push_str(
        "import type { WorkflowTriggerView } from './workflow-ipc/WorkflowTriggerView';\n",
    );
    output.push_str(&format!(
        "export const WORKFLOW_CHANGED_EVENT = {:?};\n",
        contract::WORKFLOW_CHANGED_EVENT
    ));
    output.push_str(&format!(
        "export const REMOTE_CHANGED_EVENT = {:?};\n",
        contract::REMOTE_CHANGED_EVENT
    ));
    output.push_str(&format!(
        "export const SCHEMA_VERSION = {};\n",
        contract::SCHEMA_VERSION
    ));
    output.push_str(&format!(
        "export const TASK_SCHEMA_VERSION = {};\nexport const TASK_ACTIVITY_EVENT = {:?};\nexport const TASK_ACTIVITY_RESYNC = {:?};\nexport const CONVERSATION_MESSAGE_EVENT = {:?};\n",
        boetos_tasks::SCHEMA_VERSION,
        contract::TASK_ACTIVITY_EVENT,
        contract::TASK_ACTIVITY_RESYNC,
        contract::CONVERSATION_MESSAGE_EVENT,
    ));
    for declaration in declarations {
        output.push_str("export ");
        // ts-rs deja espacios antes de los comentarios de campos documentados.
        for line in declaration.lines() {
            output.push_str(line.trim_end());
            output.push('\n');
        }
    }
    if check {
        if fs::read_to_string(&path)?.replace("\r\n", "\n") != output {
            return Err(io::Error::other(format!(
                "contrato desactualizado: {}",
                path.display()
            )));
        }
        return Ok(());
    }
    fs::write(path, output)
}
