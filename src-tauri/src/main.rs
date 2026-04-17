#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::{DateTime, Datelike, Duration as ChronoDuration, NaiveDate, Utc};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartManagerExt};
use tauri_plugin_notification::NotificationExt;

const TRAY_ID: &str = "touchgrass-tray";
const TIMER_TICK_EVENT: &str = "timer-tick";
const PHASE_CHANGED_EVENT: &str = "phase-changed";
const SESSION_SAVED_EVENT: &str = "session-saved";
const CO2_GRAMS_PER_VERIFIED_MINUTE: f64 = 3.2;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Work,
    Break,
    Idle,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum TimerStatus {
    Running,
    Paused,
    Stopped,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Preset {
    Focus25,
    Deep50,
}

impl Preset {
    fn work_minutes(self) -> u32 {
        match self {
            Self::Focus25 => 25,
            Self::Deep50 => 50,
        }
    }

    fn break_minutes(self) -> u32 {
        match self {
            Self::Focus25 => 5,
            Self::Deep50 => 15,
        }
    }

    fn work_seconds(self) -> u64 {
        u64::from(self.work_minutes()) * 60
    }

    fn break_seconds(self) -> u64 {
        u64::from(self.break_minutes()) * 60
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStateSnapshot {
    phase: Phase,
    preset: Preset,
    timer_status: TimerStatus,
    remaining_seconds: u64,
    current_phase_total_seconds: u64,
    today_verified_minutes: u32,
    current_streak_days: u32,
    cumulative_verified_minutes: u32,
    cumulative_co2_saved_grams: f64,
    launch_at_login: bool,
    meme_mode_enabled: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionRecord {
    id: i64,
    started_at: String,
    ended_at: String,
    phase_type: Phase,
    preset_type: Preset,
    planned_work_minutes: u32,
    planned_break_minutes: u32,
    actual_break_seconds: u32,
    verified: bool,
    co2_saved_grams: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WeeklyInsightPoint {
    label: String,
    verified_minutes: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CumulativeInsightPoint {
    label: String,
    cumulative_verified_minutes: u32,
    cumulative_co2_saved_grams: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InsightsSnapshot {
    current_streak_days: u32,
    weekly_verified_minutes: u32,
    cumulative_verified_minutes: u32,
    cumulative_co2_saved_grams: f64,
    weekly_break_minutes: Vec<WeeklyInsightPoint>,
    cumulative_points: Vec<CumulativeInsightPoint>,
}

#[derive(Clone, Debug)]
struct CachedStats {
    today_verified_minutes: u32,
    current_streak_days: u32,
    cumulative_verified_minutes: u32,
    cumulative_co2_saved_grams: f64,
}

#[derive(Clone, Debug)]
struct Settings {
    launch_at_login: bool,
    selected_preset: Preset,
    meme_mode_enabled: bool,
}

#[derive(Clone, Debug)]
struct RuntimeState {
    phase: Phase,
    preset: Preset,
    timer_status: TimerStatus,
    remaining_seconds: u64,
    current_phase_total_seconds: u64,
    work_started_at: Option<DateTime<Utc>>,
    break_started_at: Option<DateTime<Utc>>,
    last_tick_at: Option<Instant>,
    launch_at_login: bool,
    meme_mode_enabled: bool,
    stats: CachedStats,
}

impl RuntimeState {
    fn new(settings: Settings, stats: CachedStats) -> Self {
        let preset = settings.selected_preset;
        Self {
            phase: Phase::Idle,
            preset,
            timer_status: TimerStatus::Stopped,
            remaining_seconds: preset.work_seconds(),
            current_phase_total_seconds: preset.work_seconds(),
            work_started_at: None,
            break_started_at: None,
            last_tick_at: None,
            launch_at_login: settings.launch_at_login,
            meme_mode_enabled: settings.meme_mode_enabled,
            stats,
        }
    }

    fn snapshot(&self) -> AppStateSnapshot {
        AppStateSnapshot {
            phase: self.phase,
            preset: self.preset,
            timer_status: self.timer_status,
            remaining_seconds: self.remaining_seconds,
            current_phase_total_seconds: self.current_phase_total_seconds,
            today_verified_minutes: self.stats.today_verified_minutes,
            current_streak_days: self.stats.current_streak_days,
            cumulative_verified_minutes: self.stats.cumulative_verified_minutes,
            cumulative_co2_saved_grams: self.stats.cumulative_co2_saved_grams,
            launch_at_login: self.launch_at_login,
            meme_mode_enabled: self.meme_mode_enabled,
        }
    }
}

#[derive(Clone)]
struct SharedState {
    runtime: Arc<Mutex<RuntimeState>>,
    db_path: Arc<PathBuf>,
}

fn default_settings() -> Settings {
    Settings {
        launch_at_login: false,
        selected_preset: Preset::Focus25,
        meme_mode_enabled: true,
    }
}

fn default_stats() -> CachedStats {
    CachedStats {
        today_verified_minutes: 0,
        current_streak_days: 0,
        cumulative_verified_minutes: 0,
        cumulative_co2_saved_grams: 0.0,
    }
}

fn open_connection(db_path: &Path) -> Result<Connection, String> {
    Connection::open(db_path).map_err(|error| error.to_string())
}

fn set_setting(connection: &Connection, key: &str, value: &str) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn get_setting(connection: &Connection, key: &str) -> Result<Option<String>, String> {
    connection
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| error.to_string())
}

fn preset_from_str(value: &str) -> Preset {
    match value {
        "deep50" => Preset::Deep50,
        _ => Preset::Focus25,
    }
}

fn preset_to_str(preset: Preset) -> &'static str {
    match preset {
        Preset::Focus25 => "focus25",
        Preset::Deep50 => "deep50",
    }
}

fn initialize_database(db_path: &Path) -> Result<(), String> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }

    let connection = open_connection(db_path)?;
    connection
        .execute_batch(
            "
            CREATE TABLE IF NOT EXISTS sessions (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              started_at TEXT NOT NULL,
              ended_at TEXT NOT NULL,
              phase_type TEXT NOT NULL,
              preset_type TEXT NOT NULL,
              planned_work_minutes INTEGER NOT NULL,
              planned_break_minutes INTEGER NOT NULL,
              actual_break_seconds INTEGER NOT NULL,
              verified INTEGER NOT NULL,
              co2_saved_grams REAL NOT NULL
            );

            CREATE TABLE IF NOT EXISTS settings (
              key TEXT PRIMARY KEY,
              value TEXT NOT NULL
            );
            ",
        )
        .map_err(|error| error.to_string())?;

    let defaults = default_settings();
    connection
        .execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            params![
                "launch_at_login",
                if defaults.launch_at_login {
                    "true"
                } else {
                    "false"
                }
            ],
        )
        .map_err(|error| error.to_string())?;
    connection
        .execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            params!["selected_preset", preset_to_str(defaults.selected_preset)],
        )
        .map_err(|error| error.to_string())?;
    connection
        .execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            params![
                "meme_mode_enabled",
                if defaults.meme_mode_enabled {
                    "true"
                } else {
                    "false"
                }
            ],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn load_settings(db_path: &Path) -> Result<Settings, String> {
    let defaults = default_settings();
    let connection = open_connection(db_path)?;
    let launch_at_login = get_setting(&connection, "launch_at_login")?
        .map(|value| value == "true")
        .unwrap_or(defaults.launch_at_login);
    let selected_preset = get_setting(&connection, "selected_preset")?
        .map(|value| preset_from_str(&value))
        .unwrap_or(defaults.selected_preset);
    let meme_mode_enabled = get_setting(&connection, "meme_mode_enabled")?
        .map(|value| value == "true")
        .unwrap_or(defaults.meme_mode_enabled);

    Ok(Settings {
        launch_at_login,
        selected_preset,
        meme_mode_enabled,
    })
}

fn save_selected_preset(db_path: &Path, preset: Preset) -> Result<(), String> {
    let connection = open_connection(db_path)?;
    set_setting(&connection, "selected_preset", preset_to_str(preset))
}

fn save_launch_at_login(db_path: &Path, enabled: bool) -> Result<(), String> {
    let connection = open_connection(db_path)?;
    set_setting(
        &connection,
        "launch_at_login",
        if enabled { "true" } else { "false" },
    )
}

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRecord> {
    let preset_value: String = row.get(4)?;
    Ok(SessionRecord {
        id: row.get(0)?,
        started_at: row.get(1)?,
        ended_at: row.get(2)?,
        phase_type: Phase::Break,
        preset_type: preset_from_str(&preset_value),
        planned_work_minutes: row.get(5)?,
        planned_break_minutes: row.get(6)?,
        actual_break_seconds: row.get(7)?,
        verified: row.get::<_, i64>(8)? == 1,
        co2_saved_grams: row.get(9)?,
    })
}

fn load_history(db_path: &Path) -> Result<Vec<SessionRecord>, String> {
    let connection = open_connection(db_path)?;
    let mut statement = connection
        .prepare(
            "SELECT id, started_at, ended_at, phase_type, preset_type, planned_work_minutes,
                    planned_break_minutes, actual_break_seconds, verified, co2_saved_grams
             FROM sessions
             ORDER BY ended_at DESC",
        )
        .map_err(|error| error.to_string())?;

    let rows = statement
        .query_map([], row_to_session)
        .map_err(|error| error.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

fn compute_stats_from_sessions(sessions: &[SessionRecord]) -> CachedStats {
    let today = Utc::now().date_naive();
    let mut today_verified_seconds = 0_u32;
    let mut cumulative_verified_seconds = 0_u32;
    let mut cumulative_co2_saved_grams = 0.0_f64;
    let mut verified_days = BTreeSet::new();

    for session in sessions.iter().filter(|session| session.verified) {
        let ended_at = DateTime::parse_from_rfc3339(&session.ended_at)
            .map(|value| value.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        let day = ended_at.date_naive();
        if day == today {
            today_verified_seconds =
                today_verified_seconds.saturating_add(session.actual_break_seconds);
        }
        cumulative_verified_seconds =
            cumulative_verified_seconds.saturating_add(session.actual_break_seconds);
        cumulative_co2_saved_grams += session.co2_saved_grams;
        verified_days.insert(day);
    }

    let mut current_streak_days = 0_u32;
    let mut cursor = today;
    loop {
        if verified_days.contains(&cursor) {
            current_streak_days += 1;
            cursor -= ChronoDuration::days(1);
        } else {
            break;
        }
    }

    CachedStats {
        today_verified_minutes: today_verified_seconds / 60,
        current_streak_days,
        cumulative_verified_minutes: cumulative_verified_seconds / 60,
        cumulative_co2_saved_grams,
    }
}

fn load_cached_stats(db_path: &Path) -> Result<CachedStats, String> {
    let sessions = load_history(db_path)?;
    Ok(compute_stats_from_sessions(&sessions))
}

fn load_insights_snapshot(db_path: &Path) -> Result<InsightsSnapshot, String> {
    let sessions = load_history(db_path)?;
    let stats = compute_stats_from_sessions(&sessions);
    let today = Utc::now().date_naive();
    let start = today - ChronoDuration::days(6);

    let mut weekly_map: BTreeMap<NaiveDate, u32> = BTreeMap::new();
    let mut cumulative_map: BTreeMap<NaiveDate, (u32, f64)> = BTreeMap::new();

    for day_offset in 0..7 {
        weekly_map.insert(start + ChronoDuration::days(day_offset), 0);
    }

    for session in sessions.into_iter().filter(|session| session.verified) {
        let ended_at = DateTime::parse_from_rfc3339(&session.ended_at)
            .map(|value| value.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());
        let day = ended_at.date_naive();
        if let Some(entry) = weekly_map.get_mut(&day) {
            *entry = entry.saturating_add(session.actual_break_seconds / 60);
        }
        let entry = cumulative_map.entry(day).or_insert((0, 0.0));
        entry.0 = entry.0.saturating_add(session.actual_break_seconds / 60);
        entry.1 += session.co2_saved_grams;
    }

    let weekly_break_minutes = weekly_map
        .iter()
        .map(|(day, minutes)| WeeklyInsightPoint {
            label: day.format("%a").to_string(),
            verified_minutes: *minutes,
        })
        .collect::<Vec<_>>();

    let weekly_verified_minutes = weekly_break_minutes
        .iter()
        .map(|point| point.verified_minutes)
        .sum();

    let mut cumulative_minutes = 0_u32;
    let mut cumulative_co2 = 0.0_f64;
    let cumulative_points = cumulative_map
        .into_iter()
        .map(|(day, values)| {
            cumulative_minutes = cumulative_minutes.saturating_add(values.0);
            cumulative_co2 += values.1;
            CumulativeInsightPoint {
                label: format!("{} {}", day.month(), day.day()),
                cumulative_verified_minutes: cumulative_minutes,
                cumulative_co2_saved_grams: cumulative_co2,
            }
        })
        .collect::<Vec<_>>();

    Ok(InsightsSnapshot {
        current_streak_days: stats.current_streak_days,
        weekly_verified_minutes,
        cumulative_verified_minutes: stats.cumulative_verified_minutes,
        cumulative_co2_saved_grams: stats.cumulative_co2_saved_grams,
        weekly_break_minutes,
        cumulative_points,
    })
}

fn insert_session(db_path: &Path, session: &SessionRecord) -> Result<i64, String> {
    let connection = open_connection(db_path)?;
    connection
        .execute(
            "INSERT INTO sessions (
                started_at,
                ended_at,
                phase_type,
                preset_type,
                planned_work_minutes,
                planned_break_minutes,
                actual_break_seconds,
                verified,
                co2_saved_grams
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                session.started_at,
                session.ended_at,
                "break",
                preset_to_str(session.preset_type),
                session.planned_work_minutes,
                session.planned_break_minutes,
                session.actual_break_seconds,
                if session.verified { 1_i64 } else { 0_i64 },
                session.co2_saved_grams,
            ],
        )
        .map_err(|error| error.to_string())?;

    Ok(connection.last_insert_rowid())
}

fn app_data_db_path(app: &AppHandle) -> Result<PathBuf, String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    Ok(path.join("touchgrass.sqlite"))
}

fn format_tray_title(snapshot: &AppStateSnapshot) -> String {
    match snapshot.phase {
        Phase::Break => format!("Break {}", format_mm_ss(snapshot.remaining_seconds)),
        Phase::Work => format_mm_ss(snapshot.remaining_seconds),
        Phase::Idle => format!("Ready {}", format_mm_ss(snapshot.remaining_seconds)),
    }
}

fn format_mm_ss(total_seconds: u64) -> String {
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    format!("{minutes:02}:{seconds:02}")
}

fn update_tray_display(app: &AppHandle, snapshot: &AppStateSnapshot) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_title(Some(format_tray_title(snapshot)));
        let _ = tray.set_tooltip(Some("TouchGrass Timer"));
        let _ = tray.set_visible(true);
    }
}

fn emit_snapshot(app: &AppHandle, event: &str, snapshot: &AppStateSnapshot) {
    let _ = app.emit(event, snapshot);
    update_tray_display(app, snapshot);
}

fn emit_session_saved(app: &AppHandle, session: &SessionRecord) {
    let _ = app.emit(SESSION_SAVED_EVENT, session);
}

fn notify_break_start(app: &AppHandle) {
    let _ = app
        .notification()
        .builder()
        .title("Go touch grass!")
        .body("Break started. Step away long enough to let the idle detector brag for you.")
        .show();
}

fn notify_work_resume(app: &AppHandle) {
    let _ = app
        .notification()
        .builder()
        .title("Break wrapped")
        .body("Verified or not, the next sprint is ready whenever you are.")
        .show();
}

fn toggle_main_window(app: &AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;

    if window.is_visible().map_err(|error| error.to_string())? {
        window.hide().map_err(|error| error.to_string())?;
    } else {
        window
            .show()
            .and_then(|_| window.set_focus())
            .map_err(|error| error.to_string())?;
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn get_idle_seconds() -> f64 {
    use objc2_core_graphics::CGEventType;
    CGEventSource::seconds_since_last_event_type(
        CGEventSourceStateID::CombinedSessionState,
        CGEventType(u32::MAX),
    )
}

#[cfg(not(target_os = "macos"))]
fn get_idle_seconds() -> f64 {
    0.0
}

fn finalize_break(
    app: &AppHandle,
    shared_state: &SharedState,
    runtime: &mut RuntimeState,
) -> Result<(SessionRecord, AppStateSnapshot), String> {
    if runtime.phase != Phase::Break {
        return Err("Break completion is only available during a break.".to_string());
    }

    let now = Utc::now();
    let started_at = runtime.break_started_at.unwrap_or(now);
    let elapsed_seconds = now.signed_duration_since(started_at).num_seconds().max(0) as u32;
    let planned_break_seconds = runtime.preset.break_seconds() as u32;
    let actual_break_seconds = elapsed_seconds.min(planned_break_seconds);
    let verified = get_idle_seconds() >= f64::from(planned_break_seconds);
    let co2_saved_grams = if verified {
        (f64::from(actual_break_seconds) / 60.0) * CO2_GRAMS_PER_VERIFIED_MINUTE
    } else {
        0.0
    };

    let mut session = SessionRecord {
        id: 0,
        started_at: started_at.to_rfc3339(),
        ended_at: now.to_rfc3339(),
        phase_type: Phase::Break,
        preset_type: runtime.preset,
        planned_work_minutes: runtime.preset.work_minutes(),
        planned_break_minutes: runtime.preset.break_minutes(),
        actual_break_seconds,
        verified,
        co2_saved_grams,
    };

    session.id = insert_session(shared_state.db_path.as_ref(), &session)?;
    runtime.stats = load_cached_stats(shared_state.db_path.as_ref())?;
    runtime.phase = Phase::Idle;
    runtime.timer_status = TimerStatus::Stopped;
    runtime.remaining_seconds = runtime.preset.work_seconds();
    runtime.current_phase_total_seconds = runtime.preset.work_seconds();
    runtime.work_started_at = None;
    runtime.break_started_at = None;
    runtime.last_tick_at = None;
    let snapshot = runtime.snapshot();
    emit_session_saved(app, &session);
    notify_work_resume(app);
    Ok((session, snapshot))
}

fn spawn_timer_loop(app: AppHandle, shared_state: SharedState) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(1));

        let mut emitted_snapshot = None::<AppStateSnapshot>;
        let mut phase_changed_snapshot = None::<AppStateSnapshot>;

        {
            let mut runtime = match shared_state.runtime.lock() {
                Ok(runtime) => runtime,
                Err(_) => continue,
            };

            if runtime.timer_status != TimerStatus::Running {
                continue;
            }

            let now_instant = Instant::now();
            let elapsed = runtime
                .last_tick_at
                .map(|last_tick| now_instant.saturating_duration_since(last_tick).as_secs())
                .unwrap_or(1)
                .max(1);
            runtime.last_tick_at = Some(now_instant);

            let step = elapsed.min(runtime.remaining_seconds);
            runtime.remaining_seconds = runtime.remaining_seconds.saturating_sub(step);

            if runtime.remaining_seconds == 0 {
                match runtime.phase {
                    Phase::Work => {
                        runtime.phase = Phase::Break;
                        runtime.timer_status = TimerStatus::Running;
                        runtime.remaining_seconds = runtime.preset.break_seconds();
                        runtime.current_phase_total_seconds = runtime.preset.break_seconds();
                        runtime.break_started_at = Some(Utc::now());
                        runtime.last_tick_at = Some(Instant::now());
                        let snapshot = runtime.snapshot();
                        emitted_snapshot = Some(snapshot.clone());
                        phase_changed_snapshot = Some(snapshot);
                    }
                    Phase::Break => match finalize_break(&app, &shared_state, &mut runtime) {
                        Ok((_, snapshot)) => {
                            emitted_snapshot = Some(snapshot.clone());
                            phase_changed_snapshot = Some(snapshot);
                        }
                        Err(error) => {
                            eprintln!("failed to finalize break: {error}");
                        }
                    },
                    Phase::Idle => {
                        emitted_snapshot = Some(runtime.snapshot());
                    }
                }
            } else {
                emitted_snapshot = Some(runtime.snapshot());
            }
        }

        if let Some(snapshot) = phase_changed_snapshot {
            if snapshot.phase == Phase::Break {
                notify_break_start(&app);
            }
            emit_snapshot(&app, PHASE_CHANGED_EVENT, &snapshot);
        }

        if let Some(snapshot) = emitted_snapshot {
            emit_snapshot(&app, TIMER_TICK_EVENT, &snapshot);
        }
    });
}

#[tauri::command]
fn get_app_state(state: State<'_, SharedState>) -> Result<AppStateSnapshot, String> {
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| "Timer state lock poisoned".to_string())?;
    Ok(runtime.snapshot())
}

#[tauri::command]
fn start_timer(app: AppHandle, state: State<'_, SharedState>) -> Result<AppStateSnapshot, String> {
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "Timer state lock poisoned".to_string())?;

    if runtime.timer_status == TimerStatus::Paused {
        runtime.timer_status = TimerStatus::Running;
        runtime.last_tick_at = Some(Instant::now());
        let snapshot = runtime.snapshot();
        drop(runtime);
        update_tray_display(&app, &snapshot);
        return Ok(snapshot);
    }

    if runtime.phase == Phase::Idle {
        runtime.phase = Phase::Work;
        runtime.remaining_seconds = runtime.preset.work_seconds();
        runtime.current_phase_total_seconds = runtime.preset.work_seconds();
        runtime.work_started_at = Some(Utc::now());
        runtime.break_started_at = None;
    }

    runtime.timer_status = TimerStatus::Running;
    runtime.last_tick_at = Some(Instant::now());
    let snapshot = runtime.snapshot();
    drop(runtime);
    update_tray_display(&app, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn pause_timer(app: AppHandle, state: State<'_, SharedState>) -> Result<AppStateSnapshot, String> {
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "Timer state lock poisoned".to_string())?;
    runtime.timer_status = TimerStatus::Paused;
    runtime.last_tick_at = None;
    let snapshot = runtime.snapshot();
    drop(runtime);
    update_tray_display(&app, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn reset_timer(app: AppHandle, state: State<'_, SharedState>) -> Result<AppStateSnapshot, String> {
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "Timer state lock poisoned".to_string())?;
    runtime.phase = Phase::Idle;
    runtime.timer_status = TimerStatus::Stopped;
    runtime.remaining_seconds = runtime.preset.work_seconds();
    runtime.current_phase_total_seconds = runtime.preset.work_seconds();
    runtime.work_started_at = None;
    runtime.break_started_at = None;
    runtime.last_tick_at = None;
    let snapshot = runtime.snapshot();
    drop(runtime);
    update_tray_display(&app, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn switch_preset(
    app: AppHandle,
    preset: Preset,
    state: State<'_, SharedState>,
) -> Result<AppStateSnapshot, String> {
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "Timer state lock poisoned".to_string())?;
    runtime.preset = preset;
    runtime.phase = Phase::Idle;
    runtime.timer_status = TimerStatus::Stopped;
    runtime.remaining_seconds = preset.work_seconds();
    runtime.current_phase_total_seconds = preset.work_seconds();
    runtime.work_started_at = None;
    runtime.break_started_at = None;
    runtime.last_tick_at = None;
    save_selected_preset(state.db_path.as_ref(), preset)?;
    let snapshot = runtime.snapshot();
    drop(runtime);
    update_tray_display(&app, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn complete_break(
    app: AppHandle,
    state: State<'_, SharedState>,
) -> Result<AppStateSnapshot, String> {
    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "Timer state lock poisoned".to_string())?;
    let (_, snapshot) = finalize_break(&app, &state, &mut runtime)?;
    drop(runtime);
    emit_snapshot(&app, PHASE_CHANGED_EVENT, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn get_history(state: State<'_, SharedState>) -> Result<Vec<SessionRecord>, String> {
    load_history(state.db_path.as_ref())
}

#[tauri::command]
fn get_insights(state: State<'_, SharedState>) -> Result<InsightsSnapshot, String> {
    load_insights_snapshot(state.db_path.as_ref())
}

#[tauri::command]
fn set_launch_at_login(
    app: AppHandle,
    enabled: bool,
    state: State<'_, SharedState>,
) -> Result<AppStateSnapshot, String> {
    if enabled {
        app.autolaunch()
            .enable()
            .map_err(|error| error.to_string())?;
    } else {
        app.autolaunch()
            .disable()
            .map_err(|error| error.to_string())?;
    }

    let mut runtime = state
        .runtime
        .lock()
        .map_err(|_| "Timer state lock poisoned".to_string())?;
    runtime.launch_at_login = enabled;
    save_launch_at_login(state.db_path.as_ref(), enabled)?;
    let snapshot = runtime.snapshot();
    drop(runtime);
    update_tray_display(&app, &snapshot);
    Ok(snapshot)
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None::<Vec<&'static str>>,
        ))
        .setup(|app| {
            let db_path = app_data_db_path(app.handle())?;
            initialize_database(&db_path)?;

            let mut settings = load_settings(&db_path)?;
            if let Ok(enabled) = app.autolaunch().is_enabled() {
                settings.launch_at_login = enabled;
                save_launch_at_login(&db_path, enabled)?;
            }

            let stats = load_cached_stats(&db_path).unwrap_or_else(|_| default_stats());
            let shared_state = SharedState {
                runtime: Arc::new(Mutex::new(RuntimeState::new(settings.clone(), stats))),
                db_path: Arc::new(db_path),
            };

            let initial_snapshot = {
                let runtime = shared_state
                    .runtime
                    .lock()
                    .map_err(|_| "Timer state lock poisoned".to_string())?;
                runtime.snapshot()
            };

            app.manage(shared_state.clone());
            let main_window = app
                .get_webview_window("main")
                .ok_or_else(|| "Main window not found".to_string())?;
            main_window.hide().map_err(|error| error.to_string())?;

            let tray_icon = app
                .default_window_icon()
                .ok_or_else(|| "Missing default window icon".to_string())?
                .clone();

            TrayIconBuilder::with_id(TRAY_ID)
                .icon(tray_icon)
                .icon_as_template(true)
                .show_menu_on_left_click(false)
                .tooltip("TouchGrass Timer")
                .title(format_tray_title(&initial_snapshot))
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let _ = toggle_main_window(tray.app_handle());
                    }
                })
                .build(app)
                .map_err(|error| error.to_string())?;

            update_tray_display(app.handle(), &initial_snapshot);
            spawn_timer_loop(app.handle().clone(), shared_state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_state,
            start_timer,
            pause_timer,
            reset_timer,
            switch_preset,
            complete_break,
            get_history,
            get_insights,
            set_launch_at_login
        ])
        .run(tauri::generate_context!())
        .expect("error while running TouchGrass Timer");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verified_session(day_offset: i64, minutes: u32) -> SessionRecord {
        let ended_at = (Utc::now() - ChronoDuration::days(day_offset)).to_rfc3339();
        SessionRecord {
            id: day_offset,
            started_at: ended_at.clone(),
            ended_at,
            phase_type: Phase::Break,
            preset_type: Preset::Focus25,
            planned_work_minutes: 25,
            planned_break_minutes: 5,
            actual_break_seconds: minutes * 60,
            verified: true,
            co2_saved_grams: f64::from(minutes) * CO2_GRAMS_PER_VERIFIED_MINUTE,
        }
    }

    #[test]
    fn stats_calculate_streak_and_totals() {
        let sessions = vec![
            verified_session(0, 5),
            verified_session(1, 5),
            verified_session(2, 15),
        ];

        let stats = compute_stats_from_sessions(&sessions);

        assert_eq!(stats.current_streak_days, 3);
        assert_eq!(stats.today_verified_minutes, 5);
        assert_eq!(stats.cumulative_verified_minutes, 25);
    }

    #[test]
    fn format_timer_title_reflects_phase() {
        let snapshot = AppStateSnapshot {
            phase: Phase::Break,
            preset: Preset::Focus25,
            timer_status: TimerStatus::Running,
            remaining_seconds: 275,
            current_phase_total_seconds: 300,
            today_verified_minutes: 0,
            current_streak_days: 0,
            cumulative_verified_minutes: 0,
            cumulative_co2_saved_grams: 0.0,
            launch_at_login: false,
            meme_mode_enabled: true,
        };

        assert_eq!(format_tray_title(&snapshot), "Break 04:35");
    }
}
