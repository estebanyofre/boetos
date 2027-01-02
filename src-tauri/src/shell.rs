use std::{
    env,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[cfg(target_os = "windows")]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{
    App, AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
    ipc::Channel,
    menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu},
    tray::TrayIconBuilder,
};

use crate::{
    autostart_ipc, chat_ipc, chat_memory, chatgpt_ipc,
    contract::{
        AVATAR_LABEL, AVATAR_VANISH_EVENT, AvatarPoint, DEMO_ACTIVITY_EVENT, DemoActivity,
        DemoState, GestureVelocity, HitRegion, PANEL_LABEL, PUSH_TO_TALK_EVENT, SCHEMA_VERSION,
        ShellSnapshot, ShortcutAction, WINDOW_VISIBILITY_EVENT, WindowVisibility,
    },
    conversation_ipc,
    credential_ipc::{self, DesktopCredentials},
    data_dir, desktop_host, export_case_ipc, feedback_ipc,
    gesture::{self, Avatar},
    host_text::{self, Text},
    log, mcp_ipc, memory_ipc, native, orchestra_ipc, orchestrator, picker_ipc,
    placement::Destination,
    profile_ipc,
    review_executor::{PlanLimits, ReviewExecutor},
    review_ipc, skill_ipc, splash,
    task_ipc::{self, DesktopTasks},
    theme_ipc, ui_settings, voice_ipc, workflow_ipc,
};

pub const AVATAR_SIZE: f64 = 256.0;
const TRAY_ID: &str = "boetos";
/// Plazo de cada parte para detener lo suyo al cerrar la app.
const STOP_LIMIT: Duration = Duration::from_secs(4);

/// Permite sonar sin un gesto previo en la página: la ventana del avatar no recibe clics (es
/// transparente a ellos), así que sin esto el navegador embebido le bloquearía sus sonidos.
/// WebView2 exige los mismos argumentos en todas las ventanas que comparten datos, por eso
/// se aplica a las tres. Son los argumentos por defecto de Tauri más la política de audio.
pub(crate) fn with_audio_policy<'a, R: tauri::Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    #[cfg(windows)]
    {
        builder.additional_browser_args(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required",
        )
    }
    #[cfg(not(windows))]
    {
        builder
    }
}
/// Destinos del submenú «Mover avatar», en orden; el texto lo da [`label`].
pub const PLACES: [&str; 6] = [
    "top-left",
    "top-right",
    "bottom-left",
    "bottom-right",
    "center",
    "reset-avatar",
];
const PLACES_MENU: &str = "avatar-places-menu";
const SIZES_MENU: &str = "avatar-size-menu";

/// Texto de un ítem de menú según su id. Los tamaños y el estado no están: se arman aparte.
pub(crate) fn label(id: &str) -> Option<Text> {
    Some(match id {
        "open-panel" => Text::OpenPanel,
        "open-workflows" => Text::Workflows,
        "toggle-avatar" => Text::ToggleAvatar,
        "hide-avatar" => Text::HideAvatar,
        PLACES_MENU => Text::MoveAvatar,
        "top-left" => Text::TopLeft,
        "top-right" => Text::TopRight,
        "bottom-left" => Text::BottomLeft,
        "bottom-right" => Text::BottomRight,
        "center" => Text::Center,
        "reset-avatar" => Text::ResetPosition,
        SIZES_MENU => Text::AvatarSize,
        "cancel-task" => Text::CancelReview,
        "exit" => Text::Exit,
        "toggle-observe" => Text::ToggleObserve,
        _ => return None,
    })
}

/// [`label`] ya resuelto; un id sin texto se muestra tal cual, para que se note.
pub(crate) fn title(id: &str) -> &str {
    match label(id) {
        Some(text) => text.get(),
        None => id,
    }
}

#[derive(Default)]
struct Shell {
    activity: Mutex<ActivityProjection>,
    panel_opening: AtomicBool,
    panel_visible: AtomicBool,
    shutting_down: AtomicBool,
    shutdown_complete: AtomicBool,
}

#[derive(Default)]
struct ActivityProjection {
    demo: DemoActivity,
    task: Option<DemoActivity>,
}

struct TaskMenu {
    menu: Menu<tauri::Wry>,
    status: MenuItem<tauri::Wry>,
    cancel: MenuItem<tauri::Wry>,
}

/// Marcas del submenú «Tamaño del avatar»; se actualizan al cambiar de preset.
struct AvatarSizeMenu {
    sizes: Vec<(u32, CheckMenuItem<tauri::Wry>)>,
}

pub fn run() -> tauri::Result<()> {
    log::init();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            report(open_panel(app));
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(Shell::default())
        .invoke_handler(tauri::generate_handler![
            get_shell_snapshot,
            set_demo_activity,
            hide_panel,
            set_avatar_hit_mask,
            begin_gesture,
            show_avatar_menu,
            task_ipc::start_task,
            task_ipc::retry_task,
            task_ipc::cancel_task,
            task_ipc::get_task,
            task_ipc::get_activity,
            task_ipc::subscribe_stream,
            task_ipc::unsubscribe_stream,
            credential_ipc::credential_status,
            credential_ipc::save_credential,
            credential_ipc::delete_credential,
            review_ipc::get_settings,
            review_ipc::set_settings,
            review_ipc::prepare_review,
            review_ipc::discard_review_plan,
            conversation_ipc::list_conversations,
            conversation_ipc::rename_conversation,
            conversation_ipc::search_conversations,
            chat_memory::get_chat_memory,
            chat_memory::set_chat_memory_excluded,
            chat_memory::chat_embedding_enabled,
            chat_memory::set_chat_embedding,
            conversation_ipc::save_conversation_markdown,
            conversation_ipc::get_messages,
            conversation_ipc::create_conversation,
            conversation_ipc::append_message,
            conversation_ipc::get_chat_image,
            set_capture_exclusion,
            crate::chat_ipc::chat_vision,
            crate::chat_ipc::risk_reviews,
            crate::goal::goal_get,
            crate::goal::goal_save,
            crate::goal::goal_control,
            crate::briefing::briefing,
            crate::lessons::lessons,
            conversation_ipc::delete_conversation,
            conversation_ipc::set_conversation_pinned,
            conversation_ipc::set_conversation_approval,
            conversation_ipc::set_conversation_project,
            conversation_ipc::attach_task,
            profile_ipc::list_profiles,
            chat_ipc::chat_get_config,
            chat_ipc::chat_set_config,
            chat_ipc::chat_forget_key,
            chat_ipc::chat_list_models,
            chat_ipc::workflow_list_models,
            chat_ipc::workflow_output_cap,
            chat_ipc::chat_reply,
            chat_ipc::chat_repeat,
            chat_ipc::chat_cancel,
            picker_ipc::pick_path,
            chatgpt_ipc::chatgpt_get,
            chatgpt_ipc::chatgpt_login,
            chatgpt_ipc::chatgpt_cancel,
            chatgpt_ipc::chatgpt_logout,
            chatgpt_ipc::chatgpt_ack,
            chatgpt_ipc::chatgpt_open_usage,
            skill_ipc::skill_manage,
            crate::remote_ipc::remote_manage,
            autostart_ipc::get_autostart,
            autostart_ipc::set_autostart,
            crate::shortcuts::get_shortcuts,
            crate::shortcuts::set_shortcut,
            crate::shortcuts::capture_shortcut,
            crate::file_changes_ipc::get_file_changes,
            crate::file_changes_ipc::get_file_change_diff,
            crate::file_changes_ipc::restore_file_changes,
            theme_ipc::get_active_theme,
            theme_ipc::theme_manage,
            memory_ipc::memory_manage,
            voice_ipc::voice_get_config,
            voice_ipc::voice_set_config,
            voice_ipc::voice_delete_credential,
            voice_ipc::voice_transcribe,
            voice_ipc::voice_speak,
            voice_ipc::voice_speaking,
            voice_ipc::voice_stop,
            crate::limits_ipc::get_limits,
            crate::limits_ipc::set_limits,
            crate::limits_ipc::preview_retention,
            orchestra_ipc::orchestra_manage,
            orchestra_ipc::orchestra_run_steps,
            orchestra_ipc::reminder_list,
            orchestra_ipc::reminder_remove,
            orchestra_ipc::computer_get,
            orchestra_ipc::computer_set,
            orchestra_ipc::observe_get,
            orchestra_ipc::observe_set,
            orchestra_ipc::observe_dismiss,
            orchestra_ipc::observe_clear,
            crate::contacts_ipc::contacts_manage,
            crate::browser::browser_manage,
            orchestra_ipc::cron_preview,
            crate::local_triggers::workflow_webhook_token,
            crate::local_triggers::workflow_webhook_status,
            crate::workflow_ipc::workflow_answer,
            crate::workflow_ipc::workflow_pauses,
            crate::workflow_ipc::workflow_waiting,
            crate::workflow_ipc::workflow_manage,
            crate::workflow_ipc::workflow_run,
            crate::workflow_ipc::workflow_runs,
            crate::workflow_ipc::workflow_cancel,
            crate::workflow_ipc::workflow_scheduler,
            crate::workflow_ipc::workflow_scheduler_set,
            crate::workflows_window::open_workflows,
            log::client_log,
            mcp_ipc::mcp_manage,
            mcp_ipc::mcp_run,
            mcp_ipc::mcp_respond,
            profile_ipc::create_profile,
            profile_ipc::update_profile,
            profile_ipc::delete_profile,
            profile_ipc::list_catalog,
            profile_ipc::effective_catalog_items,
            profile_ipc::assign_catalog_item,
            profile_ipc::revoke_catalog_item,
            profile_ipc::revoke_catalog_item_everywhere,
            desktop_host::proposal_resolve,
            desktop_host::setting_undo,
            desktop_host::mcp_grants,
            desktop_host::get_language,
            desktop_host::set_language,
            ui_settings::ui_settings_get,
            ui_settings::ui_settings_set,
            feedback_ipc::save_feedback,
            feedback_ipc::get_feedback,
            export_case_ipc::preview_export_case,
            export_case_ipc::export_case,
        ])
        .on_menu_event(|app, event| report(menu_action(app, event.id().as_ref())))
        .setup(setup)
        .build(tauri::generate_context!())?
        .run(|app, event| {
            if let RunEvent::ExitRequested { api, .. } = event
                && app.try_state::<DesktopTasks>().is_some()
            {
                let state = app.state::<Shell>();
                if state.shutdown_complete.load(Ordering::Acquire) {
                    return;
                }
                api.prevent_exit();
                if !state.shutting_down.swap(true, Ordering::AcqRel) {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        log_info!("cierre solicitado");
                        // El avatar se desvanece mientras se detiene el trabajo. Cada parte tiene
                        // un plazo: algo que no responde no puede impedir el cierre.
                        let vanish = async {
                            if app.emit_to(AVATAR_LABEL, AVATAR_VANISH_EVENT, ()).is_ok() {
                                tokio::time::sleep(Duration::from_millis(900)).await;
                            }
                        };
                        let agents = async {
                            if let Some(engine) = app.try_state::<orchestrator::Orchestrator>() {
                                engine.shutdown(STOP_LIMIT).await;
                            }
                        };
                        let workflows = async {
                            if let Some(service) = app.try_state::<workflow_ipc::WorkflowService>()
                            {
                                service.engine().shutdown(STOP_LIMIT).await;
                            }
                        };
                        let tasks = async {
                            let tasks = app.state::<DesktopTasks>();
                            match tokio::time::timeout(STOP_LIMIT, tasks.shutdown()).await {
                                Ok(done) => report(done),
                                Err(_) => log_warn!("las tareas no se detuvieron a tiempo"),
                            }
                        };
                        let voice = async {
                            if let Some(voice) = app.try_state::<voice_ipc::VoiceService>()
                                && tokio::time::timeout(STOP_LIMIT, voice.shutdown())
                                    .await
                                    .is_err()
                            {
                                log_warn!("la voz no se detuvo a tiempo");
                            }
                        };
                        let remote = async {
                            if let Some(service) =
                                app.try_state::<crate::remote_ipc::RemoteService>()
                                && tokio::time::timeout(STOP_LIMIT, service.shutdown())
                                    .await
                                    .is_err()
                            {
                                log_warn!("el acceso desde el celular no se cerró a tiempo");
                            }
                        };
                        tokio::join!(vanish, agents, workflows, tasks, voice, remote);
                        log_info!("cierre completo");
                        app.state::<Shell>()
                            .shutdown_complete
                            .store(true, Ordering::Release);
                        app.exit(0);
                    });
                }
            }
        });
    Ok(())
}

fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    // Las preferencias viven en la base de tareas: se abre antes de crear el
    // avatar para que nazca con el tamaño guardado y sin parpadeo de escala.
    let plan_limits = PlanLimits::default();
    let reviews = Arc::new(ReviewExecutor::new(plan_limits));
    // Review setup reads the credential state immediately, before any window opens.
    if let Err(error) = data_dir::resolve(app).map(|dir| log::attach(&dir)) {
        log_warn!("no se pudo resolver el directorio de registro: {error}");
    }
    log_info!("setup: inicio");
    if let Err(error) = splash::show(app.handle(), !env_flag("BOETOS_LAZY_PANEL")) {
        log_warn!("no se pudo mostrar la pantalla de bienvenida: {error}");
    }
    app.manage(log::stage("credenciales", DesktopCredentials::native)?);
    let repository = log::stage("base de tareas", || {
        DesktopTasks::setup(app.handle(), Arc::clone(&reviews))
    })?;
    // Antes de armar menús y ajustes por defecto, para que nazcan en el idioma elegido.
    let preferences = app.state::<DesktopTasks>().preferences();
    host_text::set_language(&tauri::async_runtime::block_on(preferences.load())?.language);
    log::stage("revisión", || {
        review_ipc::setup(app.handle(), reviews, plan_limits, Arc::clone(&repository))
    })?;
    log::stage("conversaciones", || {
        conversation_ipc::setup(app.handle(), Arc::clone(&repository))
    })?;
    log::stage("perfiles", || {
        profile_ipc::setup(app.handle(), Arc::clone(&repository))
    })?;
    log::stage("mcp", || {
        mcp_ipc::setup(app.handle(), Arc::clone(&repository))
    })?;
    log::stage("chat", || {
        chatgpt_ipc::setup(app.handle())?;
        chat_ipc::setup(app.handle(), Arc::clone(&repository))
    })?;
    voice_ipc::setup(app.handle())?;
    memory_ipc::setup(app.handle(), Arc::clone(&repository))?;
    skill_ipc::setup(app.handle(), Arc::clone(&repository))?;
    crate::limits_ipc::setup(app.handle(), Arc::clone(&repository));
    theme_ipc::setup(app.handle())?;
    ui_settings::setup(app.handle())?;
    log::stage("orquestación", || {
        orchestra_ipc::setup(app.handle(), Arc::clone(&repository))?;
        orchestrator::setup(app.handle(), Arc::clone(&repository))?;
        crate::briefing::setup(app.handle())?;
        crate::lessons::setup(app.handle())?;
        crate::workflow_ipc::setup(app.handle(), Arc::clone(&repository))?;
        let host = desktop_host::DesktopHost::setup(app.handle(), Arc::clone(&repository));
        app.state::<orchestrator::Orchestrator>().set_host(host);
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    // Después del orquestador: un celular puede pedir una respuesta apenas se abre la red.
    crate::remote_ipc::setup(app.handle(), Arc::clone(&repository))?;
    feedback_ipc::setup(app.handle(), repository)?;
    export_case_ipc::setup(app.handle())?;
    log_info!("setup: módulos listos, creando ventanas");
    let size_percent = {
        let preferences = app.state::<DesktopTasks>().preferences();
        let stored = tauri::async_runtime::block_on(preferences.load())?;
        gesture::parse_size_percent(&stored.shell)
    };
    let avatar_size = gesture::size_css(size_percent);

    let avatar = with_audio_policy(WebviewWindowBuilder::new(
        app,
        AVATAR_LABEL,
        WebviewUrl::App("avatar.html".into()),
    ))
    .on_page_load(trace_page_load)
    .on_navigation(allow_desktop_navigation)
    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
    .title("Boetos · Avatar")
    .inner_size(avatar_size, avatar_size)
    .decorations(false)
    .shadow(false)
    .visible(false)
    .focused(false)
    .focusable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .accept_first_mouse(true)
    .transparent(true)
    .build()?;
    // Win32 puede ensanchar el HWND al crearlo hasta el mínimo del sistema.
    // Reaplicar el tamaño cliente con la ventana oculta, antes de medirla.
    #[cfg(target_os = "windows")]
    avatar.set_size(tauri::LogicalSize::new(avatar_size, avatar_size))?;
    avatar.set_ignore_cursor_events(true)?;
    app.manage(Avatar::new(&avatar)?);
    native::install(&avatar)?;
    {
        let window = avatar.clone();
        avatar.on_window_event(move |event| match event {
            WindowEvent::Moved(_)
            | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. } => {
                // El sondeo del puntero lee posición, tamaño y DPI de aquí.
                report(gesture::update_window_metrics(&window));
            }
            _ => {}
        });
    }
    gesture::init_size(&avatar, size_percent);
    gesture::update_window_metrics(&avatar)?;
    native::spawn_pointer_poll(avatar.clone());
    if !env_flag("BOETOS_TRAY_ONLY") {
        // Sin poder ubicarlo aparece donde Windows lo creó: no es motivo para no abrir la app.
        report(gesture::place(&avatar, None));
        gesture::set_visible(&avatar, true)?;
    }
    build_tray(app.handle())?;
    if !env_flag("BOETOS_LAZY_PANEL") {
        build_panel(app.handle())?;
    }

    crate::shortcuts::setup(app.handle())?;
    Ok(())
}

/// Lo que hace cada atajo global al apretarlo y, para dictar, al soltarlo.
pub(crate) fn shortcut(app: &AppHandle, action: ShortcutAction, pressed: bool) {
    match action {
        ShortcutAction::Panel if pressed => report(open_panel(app)),
        // Push-to-talk: el panel (aunque esté oculto) empieza a dictar al apretar y envía al soltar.
        ShortcutAction::Talk => report(app.emit_to(
            PANEL_LABEL,
            PUSH_TO_TALK_EVENT,
            serde_json::json!({ "pressed": pressed }),
        )),
        ShortcutAction::Move if pressed => {
            let app_handle = app.clone();
            report(
                app.run_on_main_thread(move || {
                    report(move_avatar(&app_handle, Destination::Center))
                }),
            );
        }
        _ => {}
    }
}

fn env_flag(name: &str) -> bool {
    env::var(name).is_ok_and(|value| value == "1")
}

pub fn report(result: Result<(), impl std::fmt::Display>) {
    if let Err(error) = result {
        log_error!("{error}");
    }
}

pub(crate) fn allow_desktop_navigation(url: &tauri::Url) -> bool {
    matches!(
        (url.scheme(), url.host_str(), url.port()),
        ("tauri", Some("localhost"), None) | ("http", Some("tauri.localhost"), None)
    ) || (cfg!(not(feature = "custom-protocol"))
        && (url.scheme(), url.host_str(), url.port()) == ("http", Some("localhost"), Some(1420)))
}

/// Anota el inicio y el fin de la carga de cada página; permite ver demoras de WebView2.
pub(crate) fn trace_page_load(window: WebviewWindow, payload: tauri::webview::PageLoadPayload<'_>) {
    if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
        splash::page_loaded(window.app_handle(), window.label());
    }
    log_info!(
        "{}: página {:?} {}",
        window.label(),
        payload.event(),
        payload.url()
    );
}

fn build_panel(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let panel = with_audio_policy(WebviewWindowBuilder::new(
        app,
        PANEL_LABEL,
        WebviewUrl::App("panel.html".into()),
    ))
    .on_navigation(allow_desktop_navigation)
    .on_page_load(trace_page_load)
    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
    // Sin el manejador nativo, la página recibe los archivos que se arrastran (imágenes).
    .disable_drag_drop_handler()
    // La escucha activa sigue con el panel oculto. Solo lo aplica macOS 14+; en Windows la
    // ventana oculta no se frena (medido en el TK #80).
    .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
    .title("Boetos")
    // The web header is the panel's title bar, including its hide control.
    .decorations(false)
    // Without the native shadow: with it, tao only resizes undecorated
    // windows from the top edge, and its insets offset the client rect.
    .shadow(false)
    // 14 px de margen por lado alojan la sombra de la tarjeta (CSS); la ventana es transparente.
    .transparent(true)
    .inner_size(848.0, 698.0)
    .min_inner_size(428.0, 448.0)
    .center()
    .visible(false)
    .focused(false)
    .build()?;
    let window = panel.clone();
    panel.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            report(hide_panel_window(&window));
        }
        WindowEvent::Resized(_) | WindowEvent::Focused(_) => {
            // Sin foco no hay quién capture: los atajos vuelven aunque el panel no avise.
            if matches!(event, WindowEvent::Focused(false)) {
                crate::shortcuts::resume(window.app_handle());
            }
            report(
                panel_is_visible(&window)
                    .and_then(|visible| set_panel_visibility(&window, visible)),
            );
        }
        _ => {}
    });
    Ok(panel)
}

fn window(app: &AppHandle, label: &str) -> tauri::Result<WebviewWindow> {
    app.get_webview_window(label)
        .ok_or(tauri::Error::WindowNotFound)
}

fn panel_is_visible(panel: &WebviewWindow) -> tauri::Result<bool> {
    Ok(panel.is_visible()? && !panel.is_minimized()?)
}

pub fn emit_visibility(window: &WebviewWindow, visible: bool) -> tauri::Result<()> {
    window.emit_to(
        window.label(),
        WINDOW_VISIBILITY_EVENT,
        WindowVisibility { visible },
    )
}

fn set_panel_visibility(panel: &WebviewWindow, visible: bool) -> tauri::Result<()> {
    let state = panel.state::<Shell>();
    if state.panel_visible.swap(visible, Ordering::AcqRel) != visible {
        emit_visibility(panel, visible)?;
    }
    Ok(())
}

fn show_panel_window(panel: &WebviewWindow) -> tauri::Result<()> {
    panel.show()?;
    if panel.is_minimized()? {
        panel.unminimize()?;
    }
    panel.set_focus()?;
    set_panel_visibility(panel, true)
}

fn hide_panel_window(panel: &WebviewWindow) -> tauri::Result<()> {
    panel.hide()?;
    set_panel_visibility(panel, false)
}

pub fn open_panel(app: &AppHandle) -> tauri::Result<()> {
    if let Some(panel) = app.get_webview_window(PANEL_LABEL) {
        return show_panel_window(&panel);
    }
    let state = app.state::<Shell>();
    if state.panel_opening.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    // WebView2 creation cannot block the thread running the Windows loop.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = build_panel(&app).and_then(|panel| show_panel_window(&panel));
        app.state::<Shell>()
            .panel_opening
            .store(false, Ordering::Release);
        report(result);
    });
    Ok(())
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let panel = item(app, "open-panel")?;
    let workflows = item(app, "open-workflows")?;
    let avatar = item(app, "toggle-avatar")?;
    let places = places_menu(app)?;
    let sizes = size_menu(app)?;
    let status = MenuItem::with_id(app, "demo-status", Text::Review.get(), false, None::<&str>)?;
    let observe = item(app, "toggle-observe")?;
    let exit = item(app, "exit")?;
    let cancel = MenuItem::with_id(
        app,
        "cancel-task",
        title("cancel-task"),
        false,
        None::<&str>,
    )?;
    let menu = Menu::with_items(
        app,
        &[
            &panel,
            &workflows,
            &avatar,
            &places,
            &sizes,
            &status,
            &cancel,
            &observe,
            &PredefinedMenuItem::separator(app)?,
            &exit,
        ],
    )?;

    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Boetos")
        .menu(&menu)
        .on_tray_icon_event(|tray, event| {
            #[cfg(target_os = "windows")]
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                report(open_panel(tray.app_handle()));
            }
            #[cfg(not(target_os = "windows"))]
            let _ = (tray, event);
        });
    #[cfg(target_os = "windows")]
    {
        tray = tray.show_menu_on_left_click(false);
    }
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    app.manage(TaskMenu {
        menu,
        status,
        cancel,
    });
    refresh_texts(app);
    Ok(())
}

/// Vuelve a escribir la bandeja en el idioma vigente, con el estado actual. El menú del avatar
/// no hace falta: se arma cada vez que se abre.
pub(crate) fn refresh_texts(app: &AppHandle) {
    fn rename(items: tauri::Result<Vec<MenuItemKind<tauri::Wry>>>) {
        match items {
            Ok(items) => {
                for kind in items {
                    match kind {
                        MenuItemKind::MenuItem(item) => {
                            if let Some(text) = label(item.id().as_ref()) {
                                report(item.set_text(text.get()));
                            }
                        }
                        MenuItemKind::Submenu(submenu) => {
                            if let Some(text) = label(submenu.id().as_ref()) {
                                report(submenu.set_text(text.get()));
                            }
                            rename(submenu.items());
                        }
                        _ => {}
                    }
                }
            }
            Err(error) => log_warn!("no se pudieron leer los ítems del menú: {error}"),
        }
    }
    if let Some(tray) = app.try_state::<TaskMenu>() {
        rename(tray.menu.items());
    }
    let state = app.state::<Shell>();
    let shown = state
        .activity
        .lock()
        .map(|shown| (shown.task.unwrap_or(shown.demo), shown.task.is_some()));
    if let Ok((activity, persisted)) = shown {
        paint_status(app, activity, persisted);
    }
}

/// Submenú «Tamaño del avatar»: presets 25/50/75/100 % con la marca activa.
fn size_menu(app: &AppHandle) -> tauri::Result<Submenu<tauri::Wry>> {
    let current = app
        .get_webview_window(AVATAR_LABEL)
        .map(|avatar| gesture::current_size_percent(&avatar))
        .unwrap_or(gesture::DEFAULT_SIZE_PERCENT);
    let submenu = Submenu::with_id(app, SIZES_MENU, title(SIZES_MENU), true)?;
    let mut sizes = Vec::new();
    for percent in gesture::AVATAR_SIZES {
        let item = CheckMenuItem::with_id(
            app,
            format!("avatar-size-{percent}"),
            format!("{percent} %"),
            true,
            percent == current,
            None::<&str>,
        )?;
        sizes.push((percent, item));
    }
    let items: Vec<&dyn IsMenuItem<tauri::Wry>> = sizes
        .iter()
        .map(|(_, item)| item as &dyn IsMenuItem<tauri::Wry>)
        .collect();
    submenu.append_items(&items)?;
    app.manage(AvatarSizeMenu { sizes });
    Ok(submenu)
}

/// Sincroniza la marca activa del submenú de tamaños.
pub fn sync_avatar_size_menu(app: &AppHandle, percent: u32) {
    if let Some(state) = app.try_state::<AvatarSizeMenu>() {
        for (value, item) in &state.sizes {
            report(item.set_checked(*value == percent));
        }
    }
}

/// Ítem de menú habilitado; su texto sale de [`label`].
pub fn item(app: &AppHandle, id: &str) -> tauri::Result<MenuItem<tauri::Wry>> {
    MenuItem::with_id(app, id, title(id), true, None::<&str>)
}

pub fn places_menu(app: &AppHandle) -> tauri::Result<Submenu<tauri::Wry>> {
    let places = Submenu::with_id(app, PLACES_MENU, title(PLACES_MENU), true)?;
    for id in PLACES {
        places.append(&item(app, id)?)?;
    }
    Ok(places)
}

fn move_avatar(app: &AppHandle, destination: Destination) -> Result<(), String> {
    let avatar = window(app, AVATAR_LABEL).map_err(|error| error.to_string())?;
    gesture::place(&avatar, Some(destination))?;
    if !native::display_visible(&avatar)? {
        gesture::set_visible(&avatar, true)?;
    }
    Ok(())
}

fn menu_action(app: &AppHandle, id: &str) -> Result<(), String> {
    match id {
        "open-panel" => open_panel(app).map_err(|e| e.to_string())?,
        "open-workflows" => crate::workflows_window::open(app, None).map_err(|e| e.to_string())?,
        "toggle-avatar" | "hide-avatar" => {
            let avatar = window(app, AVATAR_LABEL).map_err(|e| e.to_string())?;
            let visible = id == "toggle-avatar" && !native::display_visible(&avatar)?;
            gesture::set_visible(&avatar, visible)?;
        }
        "top-left" => move_avatar(app, Destination::TopLeft)?,
        "top-right" => move_avatar(app, Destination::TopRight)?,
        "bottom-left" => move_avatar(app, Destination::BottomLeft)?,
        "bottom-right" | "reset-avatar" => move_avatar(app, Destination::BottomRight)?,
        "center" => move_avatar(app, Destination::Center)?,
        id if id.starts_with("avatar-size-") => {
            let percent: u32 = id["avatar-size-".len()..]
                .parse()
                .map_err(|_| "Identificador de tamaño inválido".to_owned())?;
            let avatar = window(app, AVATAR_LABEL).map_err(|e| e.to_string())?;
            gesture::set_avatar_size(&avatar, percent)?;
        }
        "cancel-task" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                report(app.state::<DesktopTasks>().cancel_active().await);
            });
        }
        "exit" => app.exit(0),
        "toggle-observe" => {
            let observer = app.state::<std::sync::Arc<crate::observe::Observer>>();
            let mut settings = observer.settings();
            settings.paused = !settings.paused;
            observer
                .save_settings(&settings)
                .map_err(|e| e.to_string())?;
        }
        _ => {}
    }
    Ok(())
}

fn require(window: &WebviewWindow, label: &str) -> Result<(), String> {
    if window.label() == label {
        Ok(())
    } else {
        Err("Ventana sin permiso para este comando".into())
    }
}

/// All native AppKit/window mutations are serialized on the desktop thread.
async fn on_main<T: Send + 'static>(
    window: WebviewWindow,
    action: impl FnOnce(&WebviewWindow) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (sender, mut receiver) = tauri::async_runtime::channel(1);
    let target = window.clone();
    window
        .run_on_main_thread(move || {
            // Capacity is one and there is exactly one sender.
            let _ = sender.try_send(action(&target));
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv()
        .await
        .ok_or_else(|| "El host cerró la ventana".to_owned())?
}

/// Saca las ventanas de Boetos de las capturas de pantalla mientras dura una, y las repone.
///
/// # Errores
/// `denied` fuera del panel; `unavailable` si el sistema no deja excluirlas: no se captura.
#[tauri::command]
fn set_capture_exclusion(
    window: WebviewWindow,
    app: AppHandle,
    active: bool,
) -> Result<(), &'static str> {
    if window.label() != PANEL_LABEL {
        return Err("denied");
    }
    let mut done = Ok(());
    for other in app.webview_windows().values() {
        if other.set_content_protected(active).is_err() {
            done = Err("unavailable");
        }
    }
    done
}

#[tauri::command]
async fn get_shell_snapshot(window: WebviewWindow) -> Result<ShellSnapshot, String> {
    on_main(window, |window| {
        let visible = match window.label() {
            AVATAR_LABEL => native::display_visible(window),
            PANEL_LABEL => panel_is_visible(window).map_err(|error| error.to_string()),
            _ => return Err("Ventana sin acceso al snapshot".into()),
        }?;
        let shell = window.state::<Shell>();
        let projection = shell.activity.lock().map_err(|e| e.to_string())?;
        let activity = projection.task.unwrap_or(projection.demo);
        Ok(ShellSnapshot {
            schema_version: SCHEMA_VERSION,
            visible,
            activity,
        })
    })
    .await
}

#[tauri::command]
async fn set_demo_activity(window: WebviewWindow, activity: DemoActivity) -> Result<(), String> {
    require(&window, PANEL_LABEL)?;
    if (activity.state == DemoState::Running) != activity.stage.is_some() {
        return Err("La simulación solo admite una etapa para el estado running".into());
    }
    on_main(window, move |window| {
        let app = window.app_handle();
        let shell = app.state::<Shell>();
        let manual = {
            let mut projection = shell.activity.lock().map_err(|e| e.to_string())?;
            projection.demo = activity;
            projection.task.is_none()
        };
        if manual {
            emit_activity(app, activity, false)?;
        }
        Ok(())
    })
    .await
}

pub fn set_task_projection(app: &AppHandle, task: Option<DemoActivity>) -> Result<(), String> {
    let state = app.state::<Shell>();
    let activity = {
        let mut projection = state.activity.lock().map_err(|e| e.to_string())?;
        projection.task = task;
        task.unwrap_or(projection.demo)
    };
    emit_activity(app, activity, task.is_some())
}

/// Muestra en la bandeja cómo va la revisión de cambios; solo una persistida se puede cancelar.
fn paint_status(app: &AppHandle, activity: DemoActivity, persisted: bool) {
    let status = match activity.state {
        DemoState::Idle => Text::Idle,
        DemoState::Queued => Text::Queued,
        DemoState::Running => Text::Running,
        DemoState::Cancelling => Text::Cancelling,
        DemoState::Completed => Text::Completed,
        DemoState::Failed => Text::Failed,
        DemoState::Cancelled => Text::Cancelled,
        DemoState::Interrupted => Text::Interrupted,
    }
    .get();
    if let Some(menu) = app.try_state::<TaskMenu>() {
        report(
            menu.status
                .set_text(format!("{} · {status}", Text::Review.get())),
        );
        report(menu.cancel.set_enabled(
            persisted && matches!(activity.state, DemoState::Queued | DemoState::Running),
        ));
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        report(tray.set_tooltip(Some(format!("Boetos · {status}"))));
    }
}

fn emit_activity(app: &AppHandle, activity: DemoActivity, persisted: bool) -> Result<(), String> {
    paint_status(app, activity, persisted);
    app.emit_to(AVATAR_LABEL, DEMO_ACTIVITY_EVENT, activity)
        .map_err(|e| e.to_string())?;
    app.emit_to(PANEL_LABEL, DEMO_ACTIVITY_EVENT, activity)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn hide_panel(window: WebviewWindow) -> Result<(), String> {
    require(&window, PANEL_LABEL)?;
    on_main(window, |window| {
        hide_panel_window(window).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn set_avatar_hit_mask(window: WebviewWindow, regions: Vec<HitRegion>) -> Result<(), String> {
    require(&window, AVATAR_LABEL)?;
    on_main(window, move |window| gesture::set_mask(window, regions)).await
}

#[tauri::command]
async fn begin_gesture(
    window: WebviewWindow,
    grip: AvatarPoint,
    velocity: Channel<GestureVelocity>,
) -> Result<(), String> {
    require(&window, AVATAR_LABEL)?;
    on_main(window, move |window| gesture::begin(window, grip, velocity)).await
}

#[tauri::command]
async fn show_avatar_menu(window: WebviewWindow) -> Result<(), String> {
    require(&window, AVATAR_LABEL)?;
    on_main(window, native::show_context_menu).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_id_has_a_text() {
        for id in PLACES.into_iter().chain([
            "open-panel",
            "open-workflows",
            "toggle-avatar",
            "hide-avatar",
            PLACES_MENU,
            SIZES_MENU,
            "cancel-task",
            "exit",
        ]) {
            assert!(label(id).is_some(), "{id}");
        }
    }
}
