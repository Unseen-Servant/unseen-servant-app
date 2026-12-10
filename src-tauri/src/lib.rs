use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError, RwLock};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

mod app_context;
mod boot;
mod command;
mod file_menu;
mod legend_lore;
mod panels;
mod sse;

// ---------------------------------------------------------------------------
// Sidecar state — holds the Python child process handle and any startup
// failure payload. The failure is stashed so the frontend can pull it on
// mount even though the emit happens during setup() (before the webview
// has loaded a listener).
// ---------------------------------------------------------------------------

struct SidecarState(Mutex<Option<Child>>);

struct SidecarFailureState(Mutex<Option<SidecarFailedPayload>>);

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
struct SidecarFailedPayload {
    log_path: String,
    message: String,
}

// ---------------------------------------------------------------------------
// Tool window
// ---------------------------------------------------------------------------

/// Create the main window, hidden, from its tauri.conf.json entry
/// (`create: false` keeps Tauri from opening it at launch). The boot calls
/// this once the sidecar has settled and shows it when the splash closes.
///
/// It opens maximized; the entry's width/height are only what un-maximizing
/// returns to.
fn open_tool_window(app: &tauri::AppHandle) {
    let Some(config) = app.config().app.windows.iter().find(|w| w.label == "main") else {
        return;
    };
    if let Err(e) = tauri::WebviewWindowBuilder::from_config(app, config).and_then(|b| b.build()) {
        eprintln!("Failed to open the main window: {}", e);
    }
}

/// Bring the main window forward from wherever it is: hidden to the tray,
/// minimized, or behind other windows.
fn show_tool_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// A second launch lands here, in the app that is already running: it
/// comes forward and the new process exits. During the boot that's the
/// splash, since the main window isn't ready to be seen yet.
#[cfg(all(desktop, not(debug_assertions)))]
fn on_second_launch(app: &tauri::AppHandle) {
    if let Some(splash) = app.get_webview_window(boot::SPLASH_LABEL) {
        let _ = splash.set_focus();
        return;
    }
    show_tool_window(app);
}

// ---------------------------------------------------------------------------
// Sidecar port and health checks (sidecar, models, MCP). legend_lore.rs
// reaches the sidecar through sidecar_url() as well.
// ---------------------------------------------------------------------------

/// Port the sidecar bound at startup, published via ``data_dir/sidecar.port``.
/// Zero means the sidecar has not come up yet — every command that calls it
/// will fail-fast with a connection error in that case, which is the same
/// outcome as a sidecar crash mid-session.
static SIDECAR_PORT: AtomicU16 = AtomicU16::new(0);

fn sidecar_url() -> String {
    format!("http://127.0.0.1:{}", SIDECAR_PORT.load(Ordering::Relaxed))
}

/// The one client every call to the sidecar goes through, rebuilt with the
/// launch token once the boot has read it (`set_sidecar_token`).
static SIDECAR_CLIENT: OnceLock<RwLock<reqwest::Client>> = OnceLock::new();

/// A client for the sidecar and nothing else.
///
/// No proxy: reqwest otherwise follows `HTTP_PROXY` and the system proxy,
/// neither of which excepts loopback, and would hand search queries and note
/// text to the proxy's host. No idle pool, so each call opens its own
/// connection, as it did when each built its own client. `token` rides on
/// every request: the sidecar refuses one without it.
fn build_sidecar_client(token: Option<&str>) -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    let bearer =
        token.and_then(|t| reqwest::header::HeaderValue::from_str(&format!("Bearer {t}")).ok());
    if let Some(mut bearer) = bearer {
        bearer.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, bearer);
    }
    reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .default_headers(headers)
        .build()
        // What reqwest::Client::new() does when the TLS backend won't load.
        .expect("failed to build the sidecar HTTP client")
}

fn sidecar_client_slot() -> &'static RwLock<reqwest::Client> {
    SIDECAR_CLIENT.get_or_init(|| RwLock::new(build_sidecar_client(None)))
}

/// Cheap: a reqwest client is a handle on shared state.
fn sidecar_client() -> reqwest::Client {
    sidecar_client_slot()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn set_sidecar_token(token: &str) {
    *sidecar_client_slot()
        .write()
        .unwrap_or_else(PoisonError::into_inner) = build_sidecar_client(Some(token));
}

/// This launch's token, from the file the sidecar writes beside its port
/// file (`write_token_file` in server.py).
fn read_sidecar_token(token_file: &Path) -> Result<String, String> {
    let unreadable = |why: String| {
        format!(
            "Can't read the sidecar's token at {}: {}",
            token_file.display(),
            why
        )
    };
    let raw = std::fs::read_to_string(token_file).map_err(|e| unreadable(e.to_string()))?;
    let token = raw.trim();
    if token.is_empty() {
        return Err(unreadable("the file is empty".into()));
    }
    Ok(token.to_string())
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct ModelStatus {
    role: String,
    runtime: String,
    model: String,
    runtime_up: bool,
    ready: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct ModelsStatus {
    models: Vec<ModelStatus>,
}

/// Readiness of the ML models the sidecar depends on, one row per role.
/// The sidecar owns the probe (it knows which runtime serves which
/// model); this is a plain proxy, like `check_mcp_status`.
#[tauri::command]
async fn check_models_status() -> Result<ModelsStatus, String> {
    let client = sidecar_client();
    match client
        .get(format!("{}/api/models/status", sidecar_url()))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp
            .json::<ModelsStatus>()
            .await
            .map_err(|e| format!("Failed to parse models status: {}", e)),
        _ => Ok(ModelsStatus { models: vec![] }),
    }
}

#[tauri::command]
async fn check_sidecar_health() -> Result<bool, String> {
    let client = sidecar_client();
    match client
        .get(format!("{}/health", sidecar_url()))
        .timeout(std::time::Duration::from_secs(3))
        .send()
        .await
    {
        Ok(resp) => Ok(resp.status().is_success()),
        Err(_) => Ok(false),
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct McpStatus {
    connected: bool,
    active: bool,
}

#[tauri::command]
async fn check_mcp_status() -> Result<McpStatus, String> {
    let client = sidecar_client();
    match client
        .get(format!("{}/api/mcp-status", sidecar_url()))
        .timeout(std::time::Duration::from_secs(3))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            resp.json::<McpStatus>().await.map_err(|e| e.to_string())
        }
        _ => Ok(McpStatus {
            connected: false,
            active: false,
        }),
    }
}

#[tauri::command]
fn get_data_dir(app: tauri::AppHandle) -> Result<String, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data directory: {}", e))?;
    Ok(dir.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------
// Tauri commands — MCP config generation
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_mcp_config(app_handle: tauri::AppHandle) -> Result<String, String> {
    // MCP server is launched in a separate process by Claude Desktop, so it
    // can't share our in-memory port. We hand it the data dir instead and let
    // it read sidecar.port at startup — that file follows the ephemeral port
    // the sidecar binds at every launch.
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data directory: {}", e))?
        .join("chroma_db")
        .to_string_lossy()
        .into_owned();

    let (command, args) = if cfg!(debug_assertions) {
        // Dev mode: use source-tree Python.
        //
        // Canonicalize the sidecar directory (resolves `..` and gives us an
        // absolute path) BUT NOT the venv python binary itself: that binary
        // is a symlink to the system Python, and following the symlink
        // breaks venv activation. CPython locates pyvenv.cfg by walking up
        // from sys.executable; if sys.executable is the canonicalized
        // homebrew path it never finds the venv, so installed packages
        // (httpx, mcp, …) aren't on sys.path.
        let sidecar_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../sidecar")
            .canonicalize()
            .map_err(|e| format!("Cannot find sidecar dir: {}", e))?;

        let mcp_server_py = sidecar_dir
            .join("mcp_server.py")
            .to_string_lossy()
            .into_owned();

        let venv_python = sidecar_dir.join(".venv/bin/python3");
        let python_path = if venv_python.exists() {
            venv_python.to_string_lossy().into_owned()
        } else {
            "python3".to_string()
        };

        (
            python_path,
            vec![mcp_server_py, "--data-dir".to_string(), data_dir],
        )
    } else {
        // Production: bundled externalBin sidecar
        let binary = sidecar_binary_path("legend-lore-mcp")?
            .to_string_lossy()
            .into_owned();
        (binary, vec!["--data-dir".to_string(), data_dir])
    };

    let config = serde_json::json!({
        "mcpServers": {
            "Unseen Servant": {
                "command": command,
                "args": args,
            }
        }
    });

    serde_json::to_string_pretty(&config).map_err(|e| format!("Failed to serialize config: {}", e))
}

// ---------------------------------------------------------------------------
// Bundled binary resolution
// ---------------------------------------------------------------------------

/// Resolve a Tauri `externalBin` sidecar binary at runtime.
///
/// Tauri strips the target-triple suffix at bundle time and places the binary
/// next to the main app executable (Contents/MacOS/ on macOS, alongside the
/// main exe on Windows and Linux). So we find it by walking out of the current
/// executable's directory.
fn sidecar_binary_path(name: &str) -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("Failed to resolve current executable: {}", e))?;
    let exe_dir = exe
        .parent()
        .ok_or_else(|| "Current executable has no parent directory".to_string())?;

    let filename = if cfg!(windows) {
        format!("{}.exe", name)
    } else {
        name.to_string()
    };
    let path = exe_dir.join(&filename);

    if !path.exists() {
        return Err(format!(
            "Sidecar binary '{}' not found at {}",
            name,
            path.display()
        ));
    }
    Ok(path)
}

// ---------------------------------------------------------------------------
// Sidecar lifecycle
// ---------------------------------------------------------------------------

/// Return the stashed startup-failure payload, if any. The frontend calls
/// this on mount to recover from the race where the boot emits
/// ``sidecar://failed`` before the webview has loaded a listener.
#[tauri::command]
fn get_sidecar_failure(state: tauri::State<SidecarFailureState>) -> Option<SidecarFailedPayload> {
    state.0.lock().ok().and_then(|g| g.clone())
}

/// Stash a startup failure for the Legend Lore window's late mount AND emit
/// it for any listener that's already attached.
fn record_sidecar_failure(app: &tauri::AppHandle, payload: SidecarFailedPayload) {
    if let Some(state) = app.try_state::<SidecarFailureState>() {
        if let Ok(mut guard) = state.0.lock() {
            *guard = Some(payload.clone());
        }
    }
    let _ = app.emit("sidecar://failed", &payload);
}

/// Block until the sidecar publishes its port file and accepts a TCP
/// connection, then return the bound port. Errors carry a single
/// human-readable message — the caller is responsible for surfacing it.
///
/// The sidecar binds with ``--port 0`` so the OS assigns a free port; we
/// learn what that port is by polling for ``data_dir/sidecar.port`` to
/// appear.
///
/// The budget is generous because a miss lasts the whole session. A cold
/// start of the bundled ``--onefile`` sidecar unpacks it and imports the
/// extraction stack before the port file lands: 6–8 s on an M-series Mac,
/// more on the first launch of a downloaded app (Gatekeeper checks the
/// binary), a slower machine, or under an antivirus scan, and a dev venv
/// compiles its bytecode on first import. ``exited`` ends the wait at once
/// when the sidecar quits, so a crash doesn't sit out the budget.
///
/// ``on_port`` fires once, when the port file first parses: Python is up.
/// The socket only accepts later, once the store is open and the app serves.
fn wait_for_sidecar(
    port_file: &Path,
    log_path: &Path,
    mut on_port: impl FnMut(),
    mut exited: impl FnMut() -> bool,
) -> Result<u16, String> {
    use std::net::TcpStream;
    use std::time::Duration;

    let max_attempts: u32 = if cfg!(debug_assertions) { 300 } else { 600 };
    let connect_timeout = Duration::from_millis(200);
    let mut port_seen = false;

    for attempt in 1..=max_attempts {
        if exited() {
            return Err(sidecar_not_ready_message(log_path));
        }
        if let Ok(contents) = std::fs::read_to_string(port_file) {
            if let Ok(port) = contents.trim().parse::<u16>() {
                if !port_seen {
                    port_seen = true;
                    on_port();
                }
                let addr = format!("127.0.0.1:{}", port);
                if let Ok(socket_addr) = addr.parse() {
                    if TcpStream::connect_timeout(&socket_addr, connect_timeout).is_ok() {
                        println!("Sidecar ready on port {} after {} attempts", port, attempt);
                        return Ok(port);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    Err(sidecar_not_ready_message(log_path))
}

/// The error when the sidecar never came up: where its log is, plus the
/// log's last 20 lines when there are any.
fn sidecar_not_ready_message(log_path: &Path) -> String {
    let mut log_tail = String::new();
    if let Ok(log_contents) = std::fs::read_to_string(log_path) {
        if !log_contents.is_empty() {
            log_tail = log_contents
                .lines()
                .rev()
                .take(20)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
        }
    }

    let mut msg = format!(
        "Sidecar did not become ready within timeout. Check log at {}",
        log_path.display()
    );
    if !log_tail.is_empty() {
        msg.push_str(&format!("\n--- last 20 lines ---\n{}", log_tail));
    }
    msg
}

/// What the app says when another sidecar has the data dir.
pub(crate) const DATA_DIR_IN_USE: &str =
    "Another copy of Unseen Servant is running and has this library open. Close it, then start the app again.";

/// How long a launch waits for the data dir: a sidecar whose app crashed
/// notices within 2 seconds, then shuts down.
const DATA_DIR_WAIT: std::time::Duration = std::time::Duration::from_secs(6);

/// Whether a sidecar has this data dir right now. It keeps ``sidecar.lock``
/// locked for as long as it runs (`hold_data_dir` in server.py), and the
/// lock dies with the process, so a crash never leaves it behind. Anything
/// but a plain "locked" answer counts as free: a file system without locks
/// starts the sidecar as it always did.
fn data_dir_in_use(data_dir: &Path) -> bool {
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("sidecar.lock"))
    else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(_)) => false,
    }
}

/// True once the data dir is free, false when it's still taken at the end
/// of ``wait``.
fn wait_for_data_dir(data_dir: &Path, wait: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + wait;
    while data_dir_in_use(data_dir) {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    true
}

fn start_sidecar(
    data_dir: &Path,
    models_dir: Option<&Path>,
    llama_server: Option<&Path>,
) -> Result<Child, String> {
    start_sidecar_within(data_dir, models_dir, llama_server, DATA_DIR_WAIT)
}

/// Move a finished run's log aside, over the one before it. A log that
/// isn't there, or can't move, is no reason not to start.
fn keep_previous_log(log: &Path, previous: &Path) {
    if log.exists() {
        let _ = std::fs::rename(log, previous);
    }
}

/// ``start_sidecar`` with its wait for the data dir spelled out.
fn start_sidecar_within(
    data_dir: &Path,
    models_dir: Option<&Path>,
    llama_server: Option<&Path>,
    data_dir_wait: std::time::Duration,
) -> Result<Child, String> {
    let (program, base_args): (std::path::PathBuf, Vec<String>) = if cfg!(debug_assertions) {
        // Dev mode: use source-tree Python
        let sidecar_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sidecar");
        let server_py = sidecar_dir.join("server.py");

        if !server_py.exists() {
            return Err(format!("Sidecar not found at: {}", server_py.display()));
        }

        let venv_python = sidecar_dir.join(".venv/bin/python3");
        let python = if venv_python.exists() {
            venv_python
        } else {
            std::path::PathBuf::from("python3")
        };

        (python, vec![server_py.to_string_lossy().into_owned()])
    } else {
        // Production: bundled externalBin sidecar
        let binary = sidecar_binary_path("legend-lore-sidecar")?;
        (binary, vec![])
    };

    // Two sidecars on one data dir write one library store, and the second
    // would take the first one's port and token files. Checked before
    // anything of the running one is touched: its log, then those files.
    if !wait_for_data_dir(data_dir, data_dir_wait) {
        return Err(DATA_DIR_IN_USE.to_string());
    }

    // Log sidecar stderr to a file for diagnostics (especially useful in
    // production builds where there is no terminal to observe output).
    // The last run's log is kept as sidecar.prev.log: a relaunch is what
    // every error asks for, and it mustn't take the failure's log with it.
    let log_dir = data_dir.parent().unwrap_or(data_dir);
    keep_previous_log(
        &log_dir.join("sidecar.log"),
        &log_dir.join("sidecar.prev.log"),
    );
    let log_file = std::fs::File::create(log_dir.join("sidecar.log"))
        .map_err(|e| format!("Failed to create sidecar log file: {}", e))?;
    let stderr_file = log_file
        .try_clone()
        .map_err(|e| format!("Failed to clone log file handle: {}", e))?;

    // Stale port file from a previous run would mislead wait_for_sidecar.
    // Sidecar will rewrite it after it binds, but clear it now to be safe.
    // The token file goes with it: the sidecar writes a new one first.
    let _ = std::fs::remove_file(data_dir.join("sidecar.port"));
    let _ = std::fs::remove_file(data_dir.join("sidecar.token"));

    let mut cmd = Command::new(&program);
    cmd.args(&base_args)
        .arg("--port")
        .arg("0") // ephemeral — sidecar publishes the actual port to data_dir/sidecar.port
        .arg("--data-dir")
        .arg(data_dir.to_string_lossy().as_ref())
        // The sidecar's watchdog exits once this PID is gone. Its own
        // getppid() can't tell: the bundled sidecar's parent is
        // PyInstaller's bootloader, which outlives a crashed app.
        .arg("--parent-pid")
        .arg(std::process::id().to_string())
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(stderr_file));
    if let Some(dir) = models_dir {
        cmd.arg("--models-dir").arg(dir);
    }
    // The sidecar starts llama-server to embed.
    if let Some(path) = llama_server {
        cmd.arg("--llama-server").arg(path);
    }

    // Put sidecar in its own process group so we can kill the entire group on exit
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start sidecar with {}: {}", program.display(), e))?;

    Ok(child)
}

fn stop_sidecar(state: &SidecarState) {
    if let Ok(mut guard) = state.0.lock() {
        if let Some(ref mut child) = *guard {
            // Send SIGTERM to the sidecar's process group for graceful shutdown
            #[cfg(unix)]
            {
                let pid = child.id() as i32;
                unsafe {
                    libc::kill(-pid, libc::SIGTERM);
                }
            }
            // Windows: child.kill() only terminates the immediate process via
            // TerminateProcess and leaves any subprocesses orphaned. taskkill
            // /T walks the process tree by parent PID, /F skips graceful exit.
            #[cfg(not(unix))]
            {
                let _ = Command::new("taskkill")
                    .args(["/T", "/F", "/PID", &child.id().to_string()])
                    .status();
            }

            // Wait up to 3 seconds for graceful exit, then force kill
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// App entry point
// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// v3.0.0 renamed the bundle identifier from `games.unseenservant.legendlore`
/// to `games.unseenservant.app`, which moves the app-data directory. Move the
/// old one across once so the index, settings and window geometry survive.
fn migrate_legacy_data_dir(app_data_dir: &Path) {
    if app_data_dir.exists() {
        return;
    }
    let Some(parent) = app_data_dir.parent() else {
        return;
    };
    let legacy = parent.join("games.unseenservant.legendlore");
    if legacy.is_dir() {
        if let Err(e) = std::fs::rename(&legacy, app_data_dir) {
            eprintln!(
                "Failed to migrate data dir from {}: {}",
                legacy.display(),
                e
            );
        }
    }
}

pub fn run() {
    let builder = tauri::Builder::default();
    // First in the chain, as the plugin asks: a second launch hands over to
    // the app that is already running before anything of its own starts.
    // macOS already refuses a second copy of an installed app; Windows and
    // Linux don't. A dev build stays out of it, or an installed app that is
    // running would swallow it.
    #[cfg(all(desktop, not(debug_assertions)))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        on_second_launch(app)
    }));
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .on_menu_event(|app, event| file_menu::on_event(app, event.id().as_ref()))
        .invoke_handler(tauri::generate_handler![
            legend_lore::select_folder,
            legend_lore::list_files,
            legend_lore::list_tree,
            legend_lore::count_pdfs_recursive,
            legend_lore::rename_file,
            legend_lore::unindex_file,
            legend_lore::rename_folder,
            legend_lore::unindex_folder,
            check_models_status,
            check_sidecar_health,
            check_mcp_status,
            legend_lore::get_index_status,
            legend_lore::sync_index,
            legend_lore::reindex_all,
            legend_lore::reindex_file,
            legend_lore::get_document_stats,
            legend_lore::get_stats,
            legend_lore::delete_index,
            get_data_dir,
            legend_lore::get_known_game_systems,
            legend_lore::set_game_systems,
            legend_lore::create_custom_game_system,
            legend_lore::update_custom_game_system,
            legend_lore::delete_custom_game_system,
            legend_lore::toggle_builtin_game_system,
            get_mcp_config,
            legend_lore::get_collections,
            legend_lore::create_collection,
            legend_lore::update_collection,
            legend_lore::rename_collection,
            legend_lore::delete_collection,
            get_sidecar_failure,
            boot::get_boot_state,
            legend_lore::search_index,
            legend_lore::get_search_settings,
            legend_lore::update_search_settings,
            app_context::get_app_context,
            app_context::set_active_campaign,
            app_context::set_active_session,
            panels::get_popped_panels,
            panels::pop_out_panel,
            panels::dock_panel,
            panels::focus_search,
            command::command_get_settings,
            command::command_choose_root,
            command::command_add_place,
            command::command_forget_place,
            command::command_get_place,
            command::command_list_campaigns,
            command::command_open_untitled,
            command::command_rename_campaign,
            command::command_get_campaign,
            command::command_create_track,
            command::command_rename_track,
            command::command_order_tracks,
            command::command_pigment_track,
            command::command_order_notes,
            command::command_read_note,
            command::command_save_note,
            command::command_hold_note,
            command::command_create_note,
            command::command_rename_note,
            command::command_move_note,
            command::command_create_beat,
            command::command_set_member,
            command::command_order_beats,
            command::command_create_session,
            command::command_edit_plan,
            command::command_set_spent,
            command::command_read_encounter,
            command::command_save_encounter,
            command::command_create_encounter,
            command::command_save_encounter_columns,
            command::command_open_note,
            command::command_open_encounter,
            command::command_set_spend_on_launch,
            command::command_get_board,
            command::command_edit_board,
            command::command_arrange_board,
            command::command_get_live,
            command::command_launch,
            command::command_set_live,
            command::command_order_live,
            command::command_stop,
            command::command_jot,
            command::command_send_targets,
            command::command_draw_tracks,
            command::command_send,
            command::command_add_image,
            command::command_pick_images,
            command::command_send_image,
            command::command_kind_track,
            command::command_copy_note,
            command::command_trash
        ])
        .setup(|app| {
            // Determine where the sidecar keeps its data (library store, manifest)
            let app_data_dir = app
                .path()
                .app_data_dir()
                .expect("Failed to resolve app data directory");
            migrate_legacy_data_dir(&app_data_dir);
            std::fs::create_dir_all(&app_data_dir).ok();

            let chroma_dir = app_data_dir.join("chroma_db");
            // The models the sidecar loads from disk: the app's Resources in
            // a build, the repo's models/ (scripts/fetch-models.mjs) in dev.
            let models_dir = if cfg!(debug_assertions) {
                Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../models"))
            } else {
                app.path().resource_dir().ok().map(|dir| dir.join("models"))
            };
            // llama-server: on Windows a folder of the exe and the ggml DLLs
            // it loads, bundled as a resource (tauri.windows.conf.json); on
            // macOS an externalBin, which Tauri puts beside the app's own
            // binary in dev builds as in bundles.
            let llama_server = if cfg!(windows) {
                let dir = if cfg!(debug_assertions) {
                    Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries"))
                } else {
                    app.path().resource_dir().ok()
                };
                dir.map(|dir| dir.join("llama-server").join("llama-server.exe"))
            } else {
                sidecar_binary_path("llama-server")
                    .map_err(|e| eprintln!("Warning: {}", e))
                    .ok()
            };

            app.manage(SidecarFailureState(Mutex::new(None)));
            app.manage(boot::BootState::new());
            app.manage(app_context::AppContext::default());
            app.manage(command::HeldNotes::default());
            app.manage(panels::PoppedPanels::default());
            // Losing the File menu is no reason not to start: log it.
            #[cfg(target_os = "macos")]
            if let Err(e) = file_menu::install(app.handle()) {
                eprintln!("Could not build the File menu: {}", e);
            }

            // The splash draws its own rounded corners on a transparent window.
            // macOS shapes the shadow to them; Windows would frame the square
            // window in a 1px white border instead, so it goes without.
            #[cfg(windows)]
            if let Some(splash) = app.get_webview_window(boot::SPLASH_LABEL) {
                let _ = splash.set_shadow(false);
            }

            // Spawning is quick; waiting for the sidecar to serve is not, so
            // that part runs in the boot thread behind the splash window.
            let started =
                start_sidecar(&chroma_dir, models_dir.as_deref(), llama_server.as_deref());
            let spawned = match started {
                Ok(child) => {
                    println!("Sidecar started (PID: {})", child.id());
                    app.manage(SidecarState(Mutex::new(Some(child))));
                    Ok(())
                }
                Err(e) => {
                    eprintln!("Warning: Could not start sidecar: {}", e);
                    eprintln!("Indexing features will be unavailable.");
                    app.manage(SidecarState(Mutex::new(None)));
                    Err(format!("Could not start sidecar: {}", e))
                }
            };
            boot::start(app.handle().clone(), spawned, app_data_dir);

            // ---------------------------------------------------------------
            // System tray
            // ---------------------------------------------------------------
            let show_item = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            TrayIconBuilder::new()
                .icon(tauri::include_image!("icons/tray-icon.png"))
                .icon_as_template(true)
                .tooltip("Unseen Servant")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_tool_window(app),
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_tool_window(tray.app_handle());
                    }
                })
                .build(app)?;

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error building tauri application")
        .run(|app_handle, event| {
            match event {
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    ..
                } if panels::panel_of_label(&label).is_none() => {
                    // Hide window instead of closing — app stays alive in tray
                    api.prevent_close();
                    if let Some(window) = app_handle.get_webview_window(&label) {
                        let _ = window.hide();
                    }
                }
                // A pop-out's close goes through, unlike the arm above: the
                // window is destroyed and its panel docks back.
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Destroyed,
                    ..
                } => {
                    command::on_window_destroyed(app_handle, &label);
                    panels::on_window_destroyed(app_handle, &label);
                }
                tauri::RunEvent::ExitRequested { api, code, .. } => {
                    // Some(_) is app.exit() (tray Quit or Cmd+Q) — let it proceed.
                    if code.is_none() {
                        // Triggered by last window hiding — keep app alive in tray
                        api.prevent_exit();
                    }
                }
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => {
                    // macOS: user clicked dock icon while app is running
                    show_tool_window(app_handle);
                }
                tauri::RunEvent::Exit => {
                    // What an editor hadn't saved yet, typed in the moment
                    // before the quit. Before the sidecar stops.
                    tauri::async_runtime::block_on(command::save_all_held(app_handle));
                    // A blank Untitled goes with the app, as it does when the
                    // GM switches away from it. Before the sidecar stops.
                    if let Some(campaign) = app_handle.state::<app_context::AppContext>().campaign()
                    {
                        tauri::async_runtime::block_on(command::discard_if_blank(&campaign));
                    }
                    let state = app_handle.state::<SidecarState>();
                    stop_sidecar(state.inner());
                    println!("Sidecar stopped.");
                }
                _ => {}
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory under the system temp dir, unique to this test.
    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "unseen-servant-test-{}-{}",
            std::process::id(),
            name
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The lock a running sidecar keeps on its data dir.
    fn held_lock(dir: &Path) -> std::fs::File {
        let file = std::fs::File::create(dir.join("sidecar.lock")).unwrap();
        file.try_lock().unwrap();
        file
    }

    #[test]
    fn a_data_dir_is_in_use_only_while_a_sidecar_holds_its_lock() {
        let dir = scratch_dir("lock-held");
        assert!(!data_dir_in_use(&dir));

        let sidecar = held_lock(&dir);
        assert!(data_dir_in_use(&dir));

        // A sidecar that ended, however it ended, holds nothing.
        drop(sidecar);
        assert!(!data_dir_in_use(&dir));
        // Asking leaves nothing held either.
        assert!(!data_dir_in_use(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_data_dir_that_does_not_exist_yet_is_free() {
        let dir = scratch_dir("lock-first-run").join("chroma_db");
        assert!(!data_dir_in_use(&dir));
        assert!(wait_for_data_dir(&dir, std::time::Duration::ZERO));
    }

    #[test]
    fn a_launch_waits_out_a_sidecar_that_is_shutting_down() {
        let dir = scratch_dir("lock-wait");
        let sidecar = held_lock(&dir);
        let ending = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(sidecar);
        });

        assert!(wait_for_data_dir(&dir, std::time::Duration::from_secs(5)));
        ending.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_launch_gives_up_on_a_data_dir_that_stays_taken() {
        let dir = scratch_dir("lock-taken");
        let _sidecar = held_lock(&dir);
        let started = std::time::Instant::now();

        assert!(!wait_for_data_dir(
            &dir,
            std::time::Duration::from_millis(300)
        ));
        assert!(started.elapsed() >= std::time::Duration::from_millis(300));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_refused_launch_touches_nothing_of_the_running_sidecar() {
        let app_dir = scratch_dir("lock-refused");
        let dir = app_dir.join("chroma_db");
        std::fs::create_dir_all(&dir).unwrap();
        let _sidecar = held_lock(&dir);
        std::fs::write(dir.join("sidecar.port"), "4242").unwrap();
        std::fs::write(dir.join("sidecar.token"), "s3cret").unwrap();
        std::fs::write(app_dir.join("sidecar.log"), "serving").unwrap();

        let refused = start_sidecar_within(&dir, None, None, std::time::Duration::ZERO);

        assert_eq!(refused.err().as_deref(), Some(DATA_DIR_IN_USE));
        let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap();
        assert_eq!(read(dir.join("sidecar.port")), "4242");
        assert_eq!(read(dir.join("sidecar.token")), "s3cret");
        assert_eq!(read(app_dir.join("sidecar.log")), "serving");
        std::fs::remove_dir_all(&app_dir).unwrap();
    }

    #[test]
    fn the_previous_log_is_kept_beside_the_new_one() {
        let dir = scratch_dir("prev-log");
        let log = dir.join("sidecar.log");
        let previous = dir.join("sidecar.prev.log");
        std::fs::write(&previous, "older").unwrap();
        std::fs::write(&log, "Traceback: the crash").unwrap();

        keep_previous_log(&log, &previous);

        assert!(!log.exists());
        assert_eq!(
            std::fs::read_to_string(&previous).unwrap(),
            "Traceback: the crash"
        );
        keep_previous_log(&log, &previous);
        assert_eq!(
            std::fs::read_to_string(&previous).unwrap(),
            "Traceback: the crash"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn wait_for_sidecar_returns_the_published_port_once_it_accepts() {
        let dir = scratch_dir("wait-ready");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(dir.join("sidecar.port"), format!("{port}\n")).unwrap();
        let mut port_seen = 0;

        let got = wait_for_sidecar(
            &dir.join("sidecar.port"),
            &dir.join("sidecar.log"),
            || port_seen += 1,
            || false,
        );

        assert_eq!(got, Ok(port));
        assert_eq!(port_seen, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn wait_for_sidecar_stops_at_once_when_the_sidecar_quits() {
        let dir = scratch_dir("wait-exited");
        std::fs::write(dir.join("sidecar.log"), "ImportError: no module named fitz").unwrap();
        let started = std::time::Instant::now();

        let got = wait_for_sidecar(
            &dir.join("sidecar.port"),
            &dir.join("sidecar.log"),
            || {},
            || true,
        );

        let msg = got.unwrap_err();
        assert!(msg.contains("ImportError: no module named fitz"), "{msg}");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn not_ready_message_names_the_log_and_quotes_its_last_20_lines() {
        let dir = scratch_dir("not-ready-tail");
        let log = dir.join("sidecar.log");
        let lines: Vec<String> = (1..=25).map(|i| format!("line {i}")).collect();
        std::fs::write(&log, lines.join("\n")).unwrap();

        let msg = sidecar_not_ready_message(&log);

        assert!(msg.contains(&log.display().to_string()), "{msg}");
        assert!(
            msg.contains("line 6\n") && msg.ends_with("line 25"),
            "{msg}"
        );
        assert!(!msg.contains("line 5\n"), "{msg}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn not_ready_message_without_a_log_has_no_tail() {
        let dir = scratch_dir("not-ready-nolog");
        let msg = sidecar_not_ready_message(&dir.join("missing.log"));
        assert!(msg.starts_with("Sidecar did not become ready"), "{msg}");
        assert!(!msg.contains("last 20 lines"), "{msg}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_sidecar_token_trims_the_file_and_refuses_an_empty_or_missing_one() {
        let dir = scratch_dir("token");
        let file = dir.join("sidecar.token");
        std::fs::write(&file, "s3cret-token\n").unwrap();
        assert_eq!(read_sidecar_token(&file), Ok("s3cret-token".to_string()));

        std::fs::write(&file, "  \n").unwrap();
        let empty = read_sidecar_token(&file).unwrap_err();
        assert!(empty.contains("sidecar.token"), "{empty}");
        assert!(read_sidecar_token(&dir.join("missing.token")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The request a client sends to a one-shot local server, as raw text.
    fn request_sent_by(client: reqwest::Client) -> String {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/health", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .unwrap();
            String::from_utf8_lossy(&request).to_lowercase()
        });
        tauri::async_runtime::block_on(client.get(url).send()).unwrap();
        server.join().unwrap()
    }

    #[test]
    fn the_sidecar_client_carries_the_launch_token_on_every_request() {
        let sent = request_sent_by(build_sidecar_client(Some("s3cret-token")));
        assert!(
            sent.contains("authorization: bearer s3cret-token"),
            "{sent}"
        );
        assert!(sent.starts_with("get /health "), "{sent}");
    }

    #[test]
    fn the_sidecar_client_sends_no_token_before_the_boot_has_read_one() {
        let sent = request_sent_by(build_sidecar_client(None));
        assert!(!sent.contains("authorization"), "{sent}");
    }

    #[test]
    fn migrate_legacy_data_dir_moves_the_old_identifier_dir_once() {
        let root = scratch_dir("migrate");
        let legacy = root.join("games.unseenservant.legendlore");
        let current = root.join("games.unseenservant.app");
        std::fs::create_dir(&legacy).unwrap();
        std::fs::write(legacy.join("settings.json"), b"{}").unwrap();

        migrate_legacy_data_dir(&current);

        assert!(current.join("settings.json").is_file());
        assert!(!legacy.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn migrate_legacy_data_dir_leaves_both_alone_when_the_new_dir_exists() {
        let root = scratch_dir("migrate-exists");
        let legacy = root.join("games.unseenservant.legendlore");
        let current = root.join("games.unseenservant.app");
        std::fs::create_dir(&legacy).unwrap();
        std::fs::create_dir(&current).unwrap();

        migrate_legacy_data_dir(&current);

        assert!(legacy.is_dir() && current.is_dir());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
