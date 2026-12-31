//! Topes por ejecución y retención del historial (solo panel).
//!
//! La retención vive en la preferencia `retention` (`{"keep_days": n}`); sin `keep_days` se
//! conserva todo, que es como viene. La purga corre al rato de abrir la app y una vez por día,
//! por lotes, para no frenar lo que se esté haciendo.

use crate::clock::unix_now;

use std::{sync::Arc, time::Duration};

use boetos_tasks::ConversationRepository as _;
use boetos_tasks::{
    HistoryCount, PreferencesPatch, PreferencesRepository, RepositoryError, RunLimits,
    SqliteRepository, TaskService, utc_from_secs,
};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

use crate::{
    contract::{HistoryCountView, LimitsView, ORCHESTRA_EVENT, PANEL_LABEL},
    shell,
    task_ipc::DesktopTasks,
};

type Reply<T> = Result<T, &'static str>;

const DAY: u64 = 24 * 60 * 60;
/// Días de historial que se pueden elegir. El piso evita borrar lo de la semana por error.
const KEEP_DAYS: std::ops::RangeInclusive<u32> = 7..=3650;
const MAX_MINUTES: std::ops::RangeInclusive<u32> = 1..=1440;
const MAX_TOKENS: std::ops::RangeInclusive<u64> = 10_000..=100_000_000;
/// Lo que se espera tras arrancar: abrir la app no compite con la limpieza.
const FIRST_PURGE: Duration = Duration::from_secs(30);
/// Cada cuánto se mira si pasó un día. Un temporizador de 24 h no cuenta el tiempo suspendido.
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
/// Filas de cada tipo por lote y respiro entre lotes.
const BATCH: u32 = 100;
const PAUSE: Duration = Duration::from_millis(20);

pub struct LimitsService {
    db: Arc<SqliteRepository>,
    /// Una purga a la vez.
    purging: tokio::sync::Mutex<()>,
}

/// Registra el servicio y la limpieza diaria. Necesita [`DesktopTasks`] ya registrado.
pub fn setup(app: &AppHandle, db: Arc<SqliteRepository>) {
    app.manage(LimitsService {
        db,
        purging: tokio::sync::Mutex::default(),
    });
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_PURGE).await;
        let mut last = 0;
        loop {
            if unix_now() >= last + DAY {
                last = unix_now();
                purge_expired(&app).await;
                let copies = app
                    .try_state::<crate::orchestrator::Orchestrator>()
                    .and_then(|engine| engine.file_copies());
                sweep_images(&app).await;
                if let Some(copies) = copies {
                    shell::report(
                        tokio::task::spawn_blocking(move || copies.sweep(unix_now())).await,
                    );
                }
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

/// Días que se conservan; `None` (todo) si falta o no se entiende: ante la duda, no se borra.
fn keep_days(retention: &Value) -> Option<u32> {
    let days = u32::try_from(retention["keep_days"].as_u64()?).ok()?;
    KEEP_DAYS.contains(&days).then_some(days)
}

/// Lo terminado antes de este instante está vencido.
fn cutoff(days: u32, now: u64) -> u64 {
    now.saturating_sub(u64::from(days) * DAY)
}

/// Borra por lotes lo terminado antes de `cutoff` y devuelve cuánto fue.
///
/// # Errores
/// Un fallo de la base corta la purga; lo ya borrado queda borrado y el resto espera a la próxima.
async fn purge(
    db: &SqliteRepository,
    tasks: &TaskService,
    cutoff: u64,
) -> Result<HistoryCount, RepositoryError> {
    let gone = tasks.purge_history_before(&utc_from_secs(cutoff)).await?;
    let mut total = HistoryCount {
        tasks: gone.len() as u64,
        ..HistoryCount::default()
    };
    loop {
        let batch = db.purge_runs_before(cutoff, BATCH).await?;
        if batch.is_empty() {
            return Ok(total);
        }
        total += batch;
        tokio::time::sleep(PAUSE).await;
    }
}

/// Aplica la retención guardada, si hay una, y avisa al panel si algo cambió.
async fn purge_expired(app: &AppHandle) {
    let service = app.state::<LimitsService>();
    let _turn = service.purging.lock().await;
    let days = match service.db.load().await {
        Ok(preferences) => keep_days(&preferences.retention),
        Err(error) => {
            log_warn!("retención: no se pudo leer: {error}");
            return;
        }
    };
    let Some(days) = days else { return };
    let tasks = app.state::<DesktopTasks>().service().clone();
    match purge(&service.db, &tasks, cutoff(days, unix_now())).await {
        Ok(gone) if gone.is_empty() => {}
        Ok(gone) => {
            log_info!(
                "retención de {days} días: se borraron {} tareas, {} ejecuciones, {} llamadas MCP, {} ejecuciones de workflows y {} recordatorios",
                gone.tasks,
                gone.runs,
                gone.tool_calls,
                gone.workflow_runs,
                gone.reminders
            );
            shell::report(app.emit_to(PANEL_LABEL, ORCHESTRA_EVENT, ()));
        }
        Err(error) => log_warn!("retención: la limpieza quedó a medias: {error}"),
    }
}

/// Borra las imágenes de chats eliminados y, con retención, las vencidas.
async fn sweep_images(app: &AppHandle) {
    let Some(images) = app
        .try_state::<crate::orchestrator::Orchestrator>()
        .and_then(|engine| engine.chat_images())
    else {
        return;
    };
    let db = Arc::clone(&app.state::<LimitsService>().db);
    let (Ok(conversations), Ok(preferences)) = (db.list_conversations().await, db.load().await)
    else {
        return;
    };
    let alive = conversations.into_iter().map(|chat| chat.id).collect();
    let age = keep_days(&preferences.retention)
        .map(|days| std::time::Duration::from_secs(u64::from(days) * DAY));
    shell::report(tokio::task::spawn_blocking(move || images.sweep(&alive, age)).await);
}

/// Segunda barrera además de la capability: la etiqueta proviene de Tauri.
fn panel(label: &str) -> Reply<()> {
    if label == PANEL_LABEL {
        Ok(())
    } else {
        Err("denied")
    }
}

/// Minutos, tokens y días dentro de lo admitido.
fn valid(limits: &LimitsView) -> bool {
    MAX_MINUTES.contains(&limits.max_minutes)
        && MAX_TOKENS.contains(&limits.max_tokens)
        && limits
            .keep_days
            .is_none_or(|days| KEEP_DAYS.contains(&days))
}

async fn view(db: &SqliteRepository) -> Reply<LimitsView> {
    let limits = db.run_limits().await.map_err(|_| "storage")?;
    let preferences = db.load().await.map_err(|_| "storage")?;
    Ok(LimitsView {
        max_minutes: u32::try_from(limits.max_secs.div_ceil(60)).unwrap_or(u32::MAX),
        max_tokens: limits.max_tokens,
        keep_days: keep_days(&preferences.retention),
    })
}

async fn save(db: &SqliteRepository, limits: &LimitsView) -> Reply<LimitsView> {
    if !valid(limits) {
        return Err("invalid_input");
    }
    db.set_run_limits(RunLimits {
        max_secs: u64::from(limits.max_minutes) * 60,
        max_tokens: limits.max_tokens,
    })
    .await
    .map_err(|_| "storage")?;
    let retention = match limits.keep_days {
        Some(days) => json!({ "keep_days": days }),
        None => json!({}),
    };
    db.update(&PreferencesPatch {
        retention: Some(retention),
        ..PreferencesPatch::default()
    })
    .await
    .map_err(|_| "storage")?;
    view(db).await
}

/// Topes por ejecución y retención vigentes.
///
/// # Errores
/// `denied` fuera del panel; `storage`.
#[tauri::command]
pub async fn get_limits(
    window: WebviewWindow,
    service: State<'_, LimitsService>,
) -> Reply<LimitsView> {
    panel(window.label())?;
    view(&service.db).await
}

/// Guarda los tres valores y devuelve los vigentes. Los topes rigen desde la próxima ejecución
/// o respuesta. Con una retención, lo vencido se empieza a borrar enseguida, en segundo plano:
/// el panel muestra antes [`preview_retention`] y pide confirmación.
///
/// # Errores
/// `denied` fuera del panel; `invalid_input` fuera de rango (no cambia nada); `storage`.
#[tauri::command]
pub async fn set_limits(
    window: WebviewWindow,
    app: AppHandle,
    service: State<'_, LimitsService>,
    limits: LimitsView,
) -> Reply<LimitsView> {
    panel(window.label())?;
    let saved = save(&service.db, &limits).await?;
    if saved.keep_days.is_some() {
        tauri::async_runtime::spawn(async move {
            purge_expired(&app).await;
            sweep_images(&app).await;
        });
    }
    Ok(saved)
}

/// Cuánto se borraría ahora si se conservaran solo los últimos `days` días. No borra nada.
///
/// # Errores
/// `denied` fuera del panel; `invalid_input` fuera de rango; `storage`.
#[tauri::command]
pub async fn preview_retention(
    window: WebviewWindow,
    service: State<'_, LimitsService>,
    days: u32,
) -> Reply<HistoryCountView> {
    panel(window.label())?;
    if !KEEP_DAYS.contains(&days) {
        return Err("invalid_input");
    }
    let count = service
        .db
        .history_before(cutoff(days, unix_now()))
        .await
        .map_err(|_| "storage")?;
    Ok(HistoryCountView {
        tasks: count.tasks,
        runs: count.runs,
        tool_calls: count.tool_calls,
        workflow_runs: count.workflow_runs,
        reminders: count.reminders,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use boetos_tasks::{ControlledExecutor, RunAuthority, RunSource, RunState, TimeLimits};

    #[test]
    fn an_absent_or_strange_retention_keeps_everything() {
        for value in [
            json!({}),
            json!({"keep_days": 0}),
            json!({"keep_days": -3}),
            json!({"keep_days": "30"}),
            json!({"keep_days": 99_999}),
            json!([1]),
        ] {
            assert_eq!(keep_days(&value), None, "{value}");
        }
        assert_eq!(keep_days(&json!({"keep_days": 30})), Some(30));
        assert_eq!(cutoff(7, 10), 0, "un reloj mal puesto no da la vuelta");
    }

    #[test]
    fn only_the_panel_may_change_limits() {
        assert!(panel("panel").is_ok());
        assert!(panel("avatar").is_err());
        assert!(panel("workflows").is_err());
    }

    #[tokio::test]
    async fn a_saved_retention_deletes_only_what_expired() {
        let dir = std::env::temp_dir().join(format!("boetos-limits-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(SqliteRepository::open(dir.join("t.sqlite")).await.unwrap());
        let start = view(&db).await.unwrap();
        assert_eq!(
            (start.max_minutes, start.max_tokens, start.keep_days),
            (30, 1_000_000, None),
            "de fábrica se conserva todo"
        );
        let agent = db
            .ensure_main_agent("B".into(), "x".into(), 1)
            .await
            .unwrap();
        let mut ids = Vec::new();
        for age in [40, 5] {
            let at = unix_now() - age * DAY;
            let run = db
                .create_run(
                    agent.id.clone(),
                    None,
                    RunSource::Chat,
                    "x".into(),
                    RunAuthority::default(),
                    at,
                )
                .await
                .unwrap();
            db.finish_run(run.id.clone(), RunState::Completed, None, None, at)
                .await
                .unwrap();
            ids.push(run.id);
        }
        for bad in [
            LimitsView {
                keep_days: Some(1),
                ..start.clone()
            },
            LimitsView {
                max_minutes: 0,
                ..start.clone()
            },
            LimitsView {
                max_tokens: 5,
                ..start.clone()
            },
        ] {
            assert_eq!(save(&db, &bad).await.unwrap_err(), "invalid_input");
        }
        let saved = save(
            &db,
            &LimitsView {
                max_minutes: 10,
                max_tokens: 200_000,
                keep_days: Some(30),
            },
        )
        .await
        .unwrap();
        assert_eq!((saved.max_minutes, saved.keep_days), (10, Some(30)));

        let (executor, _runs) = ControlledExecutor::new();
        let tasks = TaskService::new(db.clone(), Arc::new(executor), TimeLimits::default());
        let gone = purge(&db, &tasks, cutoff(30, unix_now())).await.unwrap();
        assert_eq!(gone.runs, 1);
        assert!(db.run(ids[0].clone()).await.is_err());
        assert!(db.run(ids[1].clone()).await.is_ok());

        let back = LimitsView {
            keep_days: None,
            ..saved
        };
        assert_eq!(save(&db, &back).await.unwrap().keep_days, None);
        drop((tasks, db));
        let _ = std::fs::remove_dir_all(dir);
    }
}
