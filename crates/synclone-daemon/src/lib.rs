//! The Synclone daemon: supervises rclone, hosts the engine, runs the
//! background loops (ops, polling, local scans) and serves JSON-RPC to the
//! CLI and, later, the tray app (PLAN.md §2.1).

pub mod loops;
pub mod rpc;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};
use synclone_core::db::Db;
use synclone_core::engine::drives::service_name;
use synclone_core::provider::Provider;
use synclone_core::*;
use synclone_provider_stub::StubProvider;
use synclone_rclone::config_flow::{Answer, FlowEvent};
use synclone_rclone::{DaemonConfig, RcloneApi, RcloneDaemon};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, Notify};

/// Where everything lives. Every field can be overridden by environment
/// variables, which is how tests keep away from the user's real files.
#[derive(Debug, Clone)]
pub struct Config {
    /// `SYNCLONE_STATE_DIR`: DB, logs, staging.
    pub state_dir: PathBuf,
    /// `SYNCLONE_ROOT`: the folder holding one subfolder per cloud drive.
    pub sync_root: PathBuf,
    /// `SYNCLONE_SOCKET`: socket path (Unix) or pipe name (Windows).
    pub socket: String,
    /// `SYNCLONE_RCLONE_CONFIG` (or `RCLONE_CONFIG`): rclone config file.
    /// None: rclone's default, i.e. the user's existing config (§2.5).
    pub rclone_config: Option<PathBuf>,
    /// `SYNCLONE_RCLONE`: rclone binary.
    pub rclone: Option<PathBuf>,
    /// `SYNCLONE_RCLONE_ARGS`: extra rclone flags (space separated), e.g. `--bwlimit 1M`.
    pub rclone_args: Vec<String>,
    /// `SYNCLONE_SCAN_SECS`: how often to compare the drive folders with
    /// the DB. The stub has no watcher and relies on it (default 5 s); the
    /// Windows provider gets OS events and scans only as a safety net (60 s).
    pub scan_interval: Duration,
    /// `SYNCLONE_PROVIDER`: `native` (Windows Cloud Files; the default on
    /// Windows) or `stub` (plain folders; the default elsewhere until the
    /// macOS provider exists, and what the CLI tests use).
    pub provider: ProviderKind,
    /// `SYNCLONE_SYNC_ROOT_ACCOUNT` (Windows): which sync root registration
    /// to use. Tests and trials register their own and never touch the
    /// user's, [`DEFAULT_SYNC_ROOT_ACCOUNT`].
    pub sync_root_account: String,
    /// No Synclone folder chosen yet (no `folder.txt`, no `SYNCLONE_ROOT`):
    /// nothing is registered with the OS and no cloud is connected until
    /// the wizard's folder step answers (finding 2 of the 4 Dec retest).
    /// An install from before `folder.txt` existed, with drives, is not a
    /// first run: [`Daemon::start`] writes the file for it.
    pub first_run: bool,
    pub settings: EngineSettings,
}

/// The sync root account of the real app (Windows, D-022).
pub const DEFAULT_SYNC_ROOT_ACCOUNT: &str = "default";

impl Config {
    pub fn from_env() -> Self {
        // Overrides for tests and trials; a distribution build ignores them.
        let env = |k: &str| synclone_core::dev_env_os(k).map(PathBuf::from);
        let state_dir = env("SYNCLONE_STATE_DIR")
            .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join(APP_NAME));
        // The folder chosen on first run (retest item 8), else the default.
        let given = env("SYNCLONE_ROOT").or_else(|| chosen_location(&state_dir));
        let first_run = given.is_none();
        let sync_root = given.unwrap_or_else(default_sync_root);
        let socket = synclone_core::dev_env("SYNCLONE_SOCKET").unwrap_or_else(|| default_socket(&state_dir));
        let provider = match synclone_core::dev_env("SYNCLONE_PROVIDER").as_deref() {
            Some("stub") => ProviderKind::Stub,
            Some("native") => ProviderKind::Native,
            _ if cfg!(windows) => ProviderKind::Native,
            _ => ProviderKind::Stub,
        };
        let mut settings = EngineSettings::default();
        if let Some(ms) = synclone_core::dev_env("SYNCLONE_DEBOUNCE_MS").and_then(|s| s.parse().ok()) {
            settings.debounce_ms = ms;
        }
        // `SYNCLONE_HOT_POLL_SECS`: seconds between checks of open and
        // recently used folders; 0 turns them off (D-031).
        if let Some(s) = synclone_core::dev_env("SYNCLONE_HOT_POLL_SECS").and_then(|s| s.trim().parse().ok()) {
            settings.hot_poll_secs = Some(s);
        }
        // `SYNCLONE_ONLY_REMOTES`: comma-separated rclone remotes; only these
        // become drives on import (a trial against test aliases, D-030).
        settings.only_remotes = synclone_core::dev_env("SYNCLONE_ONLY_REMOTES").and_then(|v| {
            let list: Vec<String> = v
                .split(',')
                .map(|r| r.trim().trim_end_matches(':').to_string())
                .filter(|r| !r.is_empty())
                .collect();
            (!list.is_empty()).then_some(list)
        });
        Self {
            // RCLONE_CONFIG is rclone's own setting: honoured in every
            // build, so Synclone and the rclone CLI see the same config.
            rclone_config: env("SYNCLONE_RCLONE_CONFIG").or_else(|| {
                std::env::var_os("RCLONE_CONFIG")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            }),
            rclone: env("SYNCLONE_RCLONE"),
            rclone_args: synclone_core::dev_env("SYNCLONE_RCLONE_ARGS")
                .map(|s| s.split_whitespace().map(str::to_string).collect())
                .unwrap_or_default(),
            scan_interval: Duration::from_secs(
                synclone_core::dev_env("SYNCLONE_SCAN_SECS")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(if provider == ProviderKind::Native { 60 } else { 5 }),
            ),
            provider,
            state_dir,
            sync_root,
            socket,
            sync_root_account: synclone_core::dev_env("SYNCLONE_SYNC_ROOT_ACCOUNT")
                .unwrap_or_else(|| DEFAULT_SYNC_ROOT_ACCOUNT.to_string()),
            first_run,
            settings,
        }
    }
}

/// `%USERPROFILE%\Synclone` (PLAN.md §3.1). `SYNCLONE_DEFAULT_ROOT`
/// replaces it in tests, so a first-run test never touches the real one.
pub fn default_sync_root() -> PathBuf {
    if let Some(p) = synclone_core::dev_env_os("SYNCLONE_DEFAULT_ROOT") {
        return PathBuf::from(p);
    }
    dirs::home_dir().unwrap_or_else(std::env::temp_dir).join(APP_NAME)
}

/// Where the folder chosen on first run is written down (retest item 8).
pub fn location_file(state_dir: &Path) -> PathBuf {
    state_dir.join("folder.txt")
}

/// Why the folder chosen on first run could not be used (plain words for
/// the wizard); the service went back to the previous folder.
pub fn location_error_file(state_dir: &Path) -> PathBuf {
    state_dir.join("folder-error.txt")
}

/// The reason written by [`location_error_file`], if any.
pub fn location_error(state_dir: &Path) -> Option<String> {
    let s = std::fs::read_to_string(location_error_file(state_dir)).ok()?;
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// The Synclone folder chosen on first run, if one was.
pub fn chosen_location(state_dir: &Path) -> Option<PathBuf> {
    let s = std::fs::read_to_string(location_file(state_dir)).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

/// Whether `path` can be the Synclone folder; the folder to use, or a
/// plain reason why not. `own`: the current folder.
pub fn check_location(path: &Path, own: &Path) -> std::result::Result<PathBuf, String> {
    #[cfg(windows)]
    {
        synclone_provider_windows::location::check(path, Some(own))
    }
    #[cfg(not(windows))]
    {
        let _ = own;
        if !path.is_absolute() {
            return Err("Type a full folder path.".into());
        }
        if path.is_file() {
            return Err("That is a file, not a folder.".into());
        }
        if path.is_dir() && std::fs::read_dir(path).map(|mut r| r.next().is_some()).unwrap_or(true) {
            return Err("That folder is not empty. Choose an empty folder, or type the name of a new one.".into());
        }
        Ok(path.to_path_buf())
    }
}

/// rclone types that wrap other storage, or the local disk: created only
/// in advanced mode (PLAN.md §6.4), not offered by the default wizard.
pub const ADVANCED_ONLY_SERVICES: &[&str] = &[
    "alias", "cache", "chunker", "combine", "compress", "crypt", "hasher", "local", "memory", "union",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Stub,
    Native,
}

pub fn default_socket(state_dir: &Path) -> String {
    if cfg!(windows) {
        rpc::default_pipe_name()
    } else {
        state_dir.join("daemon.sock").display().to_string()
    }
}

/// How long a Refresh request waits for the work before it answers that
/// the work goes on (`wait_secs` in the request overrides it).
const REFRESH_ANSWER_SECS: u64 = 30;

pub struct Daemon {
    pub engine: Arc<Engine>,
    pub rclone: Arc<RcloneDaemon>,
    pub config: Config,
    wake: Arc<Notify>,
    stop: tokio::sync::watch::Sender<bool>,
    /// A new Synclone folder was chosen (first run): `run` returns and
    /// [`run_from_env`] starts again on it, in this same process.
    restart: std::sync::atomic::AtomicBool,
    restart_now: Arc<Notify>,
    /// Connections being served, to end when the service stops listening.
    conns: std::sync::Mutex<Vec<tokio::task::AbortHandle>>,
}

impl Daemon {
    /// Start rclone and the engine (no background loops yet).
    pub async fn start(config: Config) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&config.state_dir)?;
        let rclone_bin = config
            .rclone
            .clone()
            .or_else(|| {
                if synclone_core::DISTRIBUTION {
                    // The installed copy uses only the rclone it ships with.
                    synclone_rclone::locate::next_to_exe()
                } else {
                    synclone_rclone::locate::find_rclone()
                }
            })
            .ok_or_else(|| anyhow!("rclone was not found (set SYNCLONE_RCLONE or run scripts/fetch-rclone)"))?;
        let mut rc = DaemonConfig::new(rclone_bin);
        rc.config_file = config.rclone_config.clone();
        rc.log_file = Some(config.state_dir.join("logs").join("rclone.log"));
        rc.extra_args = config.rclone_args.clone();
        let rclone = RcloneDaemon::start(rc).await.context("starting rclone")?;
        let db = Arc::new(Db::open(&config.state_dir.join("state.db")).context("opening the state database")?);
        // Settings saved from the app.
        let mut config = config;
        if let Some(pats) = db
            .setting("extra_ignore")?
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        {
            config.settings.extra_ignore.extend(pats);
        }
        if let Some(secs) = db.setting("poll_interval_secs")?.and_then(|s| s.parse().ok()) {
            config.settings.default_poll_secs = secs;
        }
        if config.first_run && !db.drives()?.is_empty() {
            // Installed before the folder was written down, and in use: its
            // folder is the one it has (an upgrade, not a first run).
            std::fs::write(location_file(&config.state_dir), config.sync_root.display().to_string())?;
            config.first_run = false;
        }
        if config.first_run {
            tracing::info!(
                "first run: waiting for the Synclone folder to be chosen before connecting anything ({} suggested)",
                config.sync_root.display()
            );
            // A registration an uninstall left behind leaves its folder
            // unusable ("The cloud file provider is not running"): with
            // nothing registered until the folder is chosen, release it now
            // (finding 3 of the 4 Dec retest).
            #[cfg(windows)]
            if config.provider == ProviderKind::Native {
                match synclone_provider_windows::uninstall::release_own(&config.sync_root_account) {
                    Ok(Some((p, r))) => tracing::info!(
                        "released a Synclone folder left registered by an earlier install: {} ({} file(s) kept, {} cloud-only placeholder(s) removed)",
                        p.display(),
                        r.kept.len(),
                        r.placeholders_removed
                    ),
                    Ok(None) => {}
                    Err(e) => tracing::warn!("releasing a Synclone folder left registered by an earlier install: {e:#}"),
                }
            }
        }
        if let Some(rate) = db.setting("bandwidth_limit")? {
            if let Err(e) = rclone.client().bwlimit(&rate).await {
                tracing::warn!("could not apply the bandwidth limit {rate}: {e}");
            }
        }
        let provider: Arc<dyn Provider> = match config.provider {
            // First run: nothing on disk and nothing registered yet; a stub
            // in the state folder stands in until the folder is chosen
            // (it never has a drive: adding one is refused meanwhile).
            _ if config.first_run => Arc::new(StubProvider::new(
                config.state_dir.join("not-chosen-yet"),
                config.state_dir.join("recycle"),
            )),
            ProviderKind::Stub => Arc::new(StubProvider::new(&config.sync_root, config.state_dir.join("recycle"))),
            #[cfg(windows)]
            ProviderKind::Native => Arc::new(
                synclone_provider_windows::WindowsProvider::start(
                    {
                        let mut c = synclone_provider_windows::WindowsProviderConfig::new(&config.sync_root);
                        if config.sync_root_account != DEFAULT_SYNC_ROOT_ACCOUNT {
                            c.display_name = format!("{APP_NAME} ({})", config.sync_root_account);
                            c.account = config.sync_root_account.clone();
                        }
                        c
                    },
                    db.clone(),
                    rclone.endpoint().clone(),
                )
                .context("connecting the Synclone folder to Windows")?,
            ),
            // macOS arrives in Phase 6.
            #[cfg(not(windows))]
            ProviderKind::Native => {
                bail!("there is no native file provider for this OS yet; set SYNCLONE_PROVIDER=stub")
            }
        };
        let api: Arc<dyn RcloneApi> = rclone.client();
        let engine = Engine::new(
            db,
            api,
            provider,
            Arc::new(SystemClock),
            config.settings.clone(),
            config.state_dir.clone(),
        );
        let n = engine.recover()?;
        if n > 0 {
            tracing::info!("resuming {n} operation(s) interrupted by a restart");
        }
        let (stop, _) = tokio::sync::watch::channel(false);
        Ok(Arc::new(Self {
            engine,
            rclone,
            config,
            wake: Arc::new(Notify::new()),
            stop,
            restart: Default::default(),
            restart_now: Arc::new(Notify::new()),
            conns: Default::default(),
        }))
    }

    /// Run until `shutdown`: background loops plus the RPC server.
    pub async fn run(self: Arc<Self>) -> Result<()> {
        // Clouds already signed in become drives once the folder is chosen.
        if !self.config.first_run {
            if let Err(e) = self.engine.import_remotes().await {
                tracing::warn!("could not read the rclone config: {e:#}");
            }
        }
        for d in self.engine.drives()? {
            if d.state == DriveState::Connected {
                let _ = self.engine.provider.register_drive(&d);
                // Changes made while Synclone was not running.
                let _ = self.engine.scan_drive(d.id);
            }
        }
        // Drives an uninstall released, keeping Synclone's data: connect
        // them again (finding 1 of the 4 Dec retest).
        if !self.config.first_run {
            if let Err(e) = self.engine.resume_after_uninstall().await {
                tracing::warn!("connecting drives again after an uninstall: {e:#}");
            }
        }
        let mut tasks = Vec::new();
        // Which account each sign-in is for (D-061): asked in the
        // background, so nothing waits on the services.
        let e = self.engine.clone();
        tasks.push(tokio::spawn(async move { e.refresh_accounts().await }));
        let me = self.clone();
        tasks.push(tokio::spawn(async move { me.ops_loop().await }));
        let polling = loops::Polling::default();
        tasks.push(tokio::spawn(loops::poll_loop(
            self.engine.clone(),
            self.wake.clone(),
            polling.clone(),
        )));
        tasks.push(tokio::spawn(loops::hot_loop(
            self.engine.clone(),
            self.wake.clone(),
            polling,
        )));
        let me = self.clone();
        tasks.push(tokio::spawn(async move { me.scan_loop().await }));
        if let Some(rx) = self.engine.provider.take_events() {
            let me = self.clone();
            tasks.push(tokio::spawn(async move { me.event_loop(rx).await }));
        }
        let server = self.clone().serve();
        let mut stop = self.stop.subscribe();
        let result = tokio::select! {
            r = server => r,
            _ = stop.changed() => Ok(()),
            _ = self.restart_now.notified() => Ok(()),
        };
        for t in tasks {
            t.abort();
        }
        self.hang_up().await;
        // Let go of the Synclone folder first: a service started next (or
        // this one, on a newly chosen folder) can take it over at once.
        self.release();
        self.rclone.shutdown().await;
        result?;
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.config.socket);
        Ok(())
    }

    pub fn shutdown(&self) {
        self.stop.send_replace(true);
    }

    /// End the connections still open when the service stops listening.
    /// One being answered gets a moment to finish (the answer to choosing
    /// the folder is on its way just then); the rest are closed. Left
    /// open, a connection kept the pipe's name taken on Windows, and the
    /// service starting again on its new folder ended with "Access is
    /// denied" (the installer check in CI on 9 Dec, D-051).
    async fn hang_up(&self) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            let open = {
                let mut c = self.conns.lock().unwrap();
                c.retain(|h| !h.is_finished());
                c.len()
            };
            if open == 0 {
                return;
            }
            if std::time::Instant::now() >= until {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let left: Vec<_> = self.conns.lock().unwrap().drain(..).collect();
        for h in &left {
            h.abort();
        }
        // An aborted task lets go of its connection when it next yields.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while left.iter().any(|h| !h.is_finished()) && std::time::Instant::now() < until {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    fn keep_conn(&self, h: tokio::task::AbortHandle) {
        let mut c = self.conns.lock().unwrap();
        c.retain(|h| !h.is_finished());
        c.push(h);
    }

    /// Let go of the Synclone folder (Windows: disconnect from the sync
    /// root), so another service can connect to it straight away.
    pub fn release(&self) {
        self.engine.provider.disconnect();
    }

    /// Whether `run` returned to start again on a newly chosen folder.
    pub fn restart_requested(&self) -> bool {
        self.restart.load(std::sync::atomic::Ordering::SeqCst)
    }

    async fn ops_loop(&self) {
        loop {
            match self.engine.run_due().await {
                Ok(r) if r.executed > 0 => continue,
                Ok(_) => {}
                Err(e) => tracing::warn!("running operations: {e:#}"),
            }
            let wait = match self.engine.db.next_op_time() {
                Ok(Some(t)) => (t - self.engine.now()).clamp(50, 5_000) as u64,
                _ => 5_000,
            };
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(wait)) => {}
                _ = self.wake.notified() => {}
            }
        }
    }

    /// Compare the drive folders with the DB: the stub's only change
    /// detection, and a safety net for missed OS events otherwise.
    async fn scan_loop(&self) {
        loop {
            tokio::time::sleep(self.config.scan_interval).await;
            if let Ok(drives) = self.engine.drives() {
                for d in drives {
                    if d.state == DriveState::Connected {
                        if let Ok(n) = self.engine.scan_drive(d.id) {
                            if n > 0 {
                                self.wake.notify_one();
                            }
                        }
                    }
                }
            }
        }
    }

    async fn event_loop(&self, mut rx: mpsc::UnboundedReceiver<ProviderEvent>) {
        while let Some(ev) = rx.recv().await {
            if let Err(e) = self.engine.handle_event(ev) {
                tracing::warn!("handling a file event: {e:#}");
            }
            self.wake.notify_one();
        }
    }

    async fn serve(self: Arc<Self>) -> Result<()> {
        #[cfg(unix)]
        {
            let path = PathBuf::from(&self.config.socket);
            if path.exists() {
                // A stale socket from a crash, unless another daemon answers.
                if tokio::net::UnixStream::connect(&path).await.is_ok() {
                    bail!("another Synclone service is already running ({})", path.display());
                }
                std::fs::remove_file(&path)?;
            }
            if let Some(p) = path.parent() {
                std::fs::create_dir_all(p)?;
            }
            let listener = tokio::net::UnixListener::bind(&path)?;
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            }
            tracing::info!("listening on {}", path.display());
            loop {
                let (s, _) = listener.accept().await?;
                let me = self.clone();
                let t = tokio::spawn(async move { me.handle_conn(s).await });
                self.keep_conn(t.abort_handle());
            }
        }
        #[cfg(windows)]
        {
            use tokio::net::windows::named_pipe::ServerOptions;
            let name = self.config.socket.clone();
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&name)?;
            loop {
                server.connect().await?;
                let s = server;
                server = ServerOptions::new().reject_remote_clients(true).create(&name)?;
                let me = self.clone();
                let t = tokio::spawn(async move { me.handle_conn(s).await });
                self.keep_conn(t.abort_handle());
            }
        }
    }

    async fn handle_conn<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(self: Arc<Self>, s: S) {
        let (r, w) = tokio::io::split(s);
        let w = Arc::new(tokio::sync::Mutex::new(w));
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let req: rpc::Request = match serde_json::from_str(&line) {
                Ok(r) => r,
                Err(e) => {
                    let _ = write_line(
                        &w,
                        &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":e.to_string()}}),
                    )
                    .await;
                    continue;
                }
            };
            let (etx, mut erx) = mpsc::unbounded_channel::<Value>();
            let w2 = w.clone();
            let fwd = tokio::spawn(async move {
                while let Some(ev) = erx.recv().await {
                    let _ = write_line(&w2, &json!({"jsonrpc":"2.0","method":"event","params":ev})).await;
                }
            });
            let result = self.dispatch(&req.method, req.params.clone(), etx).await;
            let _ = fwd.await;
            let resp = match result {
                Ok(v) => json!({"jsonrpc":"2.0","id":req.id,"result":v}),
                Err(e) => json!({"jsonrpc":"2.0","id":req.id,"error":{"code":1,"message":format!("{e:#}")}}),
            };
            if write_line(&w, &resp).await.is_err() {
                return;
            }
            self.wake.notify_one();
        }
    }

    fn drive_names(&self) -> Result<std::collections::HashMap<DriveId, String>> {
        Ok(self
            .engine
            .drives()?
            .into_iter()
            .map(|d| (d.id, d.display_name))
            .collect())
    }

    fn settings_json(&self) -> Result<Value> {
        let db = &self.engine.db;
        let poll = db
            .setting("poll_interval_secs")?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(self.engine.settings.default_poll_secs);
        let ignore: Vec<String> = db
            .setting("extra_ignore")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Ok(json!({
            "bandwidth_limit": db.setting("bandwidth_limit")?.unwrap_or_else(|| "off".into()),
            "poll_minutes": poll / 60,
            "ignore": ignore,
            "builtin_ignore": synclone_core::ignore::DEFAULT_PATTERNS,
            "sync_root": self.config.sync_root,
            // Chosen on first run only, before any cloud is added (item 8).
            "sync_root_can_change": self.config.first_run || self.engine.drives()?.is_empty(),
            // The wizard starts with the folder step (finding 2).
            "first_run": self.config.first_run,
            // The folder chosen on first run could not be connected (D-039).
            "location_error": location_error(&self.config.state_dir),
            "state_dir": self.config.state_dir,
        }))
    }

    /// A drive's folder on disk.
    pub fn folder(&self, d: &Drive) -> PathBuf {
        self.engine.provider.content_path(d, &RelPath::root())
    }

    fn drive_json(&self, d: &Drive) -> Value {
        json!({
            "id": d.id,
            "name": d.display_name,
            "folder": self.folder(d),
            "cloud_folder": d.root_path,
            "location": d.location(),
        })
    }

    fn drive_arg(&self, p: &Value) -> Result<Drive> {
        if let Some(id) = p.get("drive_id").and_then(Value::as_i64) {
            return self.engine.drive(id);
        }
        let name = p
            .get("drive")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("which cloud drive?"))?;
        self.engine.drive_by_name(name)
    }

    fn path_arg(p: &Value) -> Result<RelPath> {
        let s = p.get("path").and_then(Value::as_str).unwrap_or("");
        RelPath::new(s).ok_or_else(|| anyhow!("invalid path {s:?}"))
    }

    /// One RPC method. `events` receives notifications for the caller.
    pub async fn dispatch(&self, method: &str, p: Value, events: mpsc::UnboundedSender<Value>) -> Result<Value> {
        let e = &self.engine;
        // Nothing is connected before the Synclone folder is chosen
        // (finding 2 of the 4 Dec retest).
        if self.config.first_run && matches!(method, "drive.add" | "drive.sign_in" | "drive.connect" | "drive.import") {
            bail!("Choose where your Synclone folder goes first.");
        }
        Ok(match method {
            "status" => {
                let drives = e.drives()?;
                let pending = e.db.ops(Some("pending"))?.len();
                let failed = e.failed_steps()?.len();
                let conflicts = e.open_conflicts()?.len();
                let mut unsyncable = 0;
                for d in &drives {
                    unsyncable += e.db.unsyncable_items(d.id)?.len();
                }
                let all_paused = !drives.is_empty() && drives.iter().all(|d| d.paused);
                let held = drives
                    .iter()
                    .filter(|d| d.state == DriveState::Connected && d.attention.is_some())
                    .count();
                // Services that refuse an account as a whole for now
                // (D-055): said in the headline, and not as something
                // that needs the user.
                let mut waiting: Vec<String> = drives
                    .iter()
                    .filter(|d| d.state == DriveState::Connected && !d.paused && e.waiting_for_service(d.id).is_some())
                    .map(|d| synclone_core::engine::drives::service_name(&d.provider_type).to_string())
                    .collect();
                waiting.sort_unstable();
                waiting.dedup();
                // A sign-in the user has to make again (D-056) does need
                // the user.
                let sign_in = drives
                    .iter()
                    .filter(|d| d.state == DriveState::Connected && e.sign_in_needed(d.id).is_some())
                    .count();
                // A drive whose cloud shows nothing any more (D-061).
                let empty = drives
                    .iter()
                    .filter(|d| e.shows_nothing(d).ok().flatten().is_some())
                    .count();
                // A download Windows asked for has no step waiting, and is
                // still work going on (D-062).
                let moving = e
                    .transfers
                    .list()
                    .iter()
                    .filter(|t| t.state == synclone_core::engine::progress::TransferState::Running)
                    .count();
                let state = headline_state(
                    failed > 0 || conflicts > 0 || unsyncable > 0 || held > 0 || sign_in > 0 || empty > 0,
                    all_paused,
                    &waiting,
                    pending + moving,
                );
                json!({
                    "app": APP_NAME,
                    "version": VERSION,
                    "commit": synclone_core::BUILD_COMMIT,
                    "state": state,
                    "pending": pending,
                    "failed": failed,
                    "drives": drives.len(),
                    "trash": e.trash_summary()?,
                    // The newest trash entry: the tray tells the user once per
                    // new delete (item 16 of the alpha.1 trial list).
                    "trash_latest": e.trash_list()?.iter().map(|t| t.id).max().unwrap_or(0),
                    "conflicts": conflicts,
                    "unsyncable": unsyncable,
                    "drives_needing_attention": held + sign_in + empty,
                    "waiting_for": waiting,
                    // Files moving now, and one line for the tray (D-062).
                    "transfers": e.transfers.list(),
                    "transfer_line": e.transfers.summary(),
                    "rclone": format!("{:?}", self.rclone.state()),
                    "sync_root": self.config.sync_root,
                })
            }
            "drive.list" => {
                let mut out = Vec::new();
                for d in e.drives()? {
                    out.push(json!({
                        "id": d.id,
                        "name": d.display_name,
                        "service": synclone_core::engine::drives::service_name(&d.provider_type),
                        "remote": d.remote_name,
                        "type": d.provider_type,
                        "state": d.state,
                        "paused": d.paused,
                        "imported": d.imported,
                        "folder": self.folder(&d),
                        // The folder of the cloud it shows ("" = all of it).
                        "cloud_folder": d.root_path,
                        // How it tells a changed file from an unchanged
                        // one (D-050): a word for programs, a sentence
                        // for the drive's details.
                        "compared_by": self.engine.compare_method(&d).key(),
                        "compared_by_text": self.engine.compare_method(&d).describe(),
                        "location": d.location(),
                        "attention": d.attention,
                        // The service refuses the account for now: plain
                        // words, or null (D-055).
                        "waiting": e.waiting_for_service(d.id),
                        // The account the sign-in is for, as the service
                        // names it, or null (D-061).
                        "account": e.account_of(&d).map(|a| a.name),
                        "account_kind": e.account_of(&d).map(|a| a.kind),
                    }));
                }
                Value::Array(out)
            }
            "drive.services" => {
                let provs = e.api.config_providers().await?;
                // Wrappers and the local disk are advanced mode (§6.4).
                let advanced = p.get("advanced").and_then(Value::as_bool).unwrap_or(false);
                Value::Array(
                    provs
                        .into_iter()
                        .filter(|p| !p.hide && (advanced || !ADVANCED_ONLY_SERVICES.contains(&p.name.as_str())))
                        .map(|p| json!({"type": p.name, "name": synclone_core::engine::drives::service_name(&p.name), "description": p.description}))
                        .collect(),
                )
            }
            "drive.add" | "drive.sign_in" => {
                let kind = p
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("which kind of cloud storage?"))?;
                let name = p.get("name").and_then(Value::as_str);
                let root = p.get("root_path").and_then(Value::as_str).unwrap_or("");
                let params: Map<String, Value> =
                    p.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
                let mut unanswered = Vec::new();
                let mut ask = |q: &synclone_rclone::ConfigQuestion| {
                    unanswered.push(q.name.clone());
                    Answer::Cancel
                };
                let ev = events.clone();
                let mut on_event = move |fe: FlowEvent| {
                    if let FlowEvent::OpenBrowser(url) = fe {
                        let _ = ev.send(json!({"open_browser": url}));
                    }
                };
                // `drive.sign_in`: the wizard signs in first and picks the
                // whole cloud or one folder afterwards (D-034).
                let r = if method == "drive.sign_in" {
                    e.sign_in(kind, service_name(kind), params, &mut ask, &mut on_event)
                        .await
                        .map(|remote| json!({"remote": remote}))
                } else {
                    e.add_drive(kind, name, params, root, &mut ask, &mut on_event)
                        .await
                        .map(|d| self.drive_json(&d))
                };
                match r {
                    Ok(v) => v,
                    Err(err) if !unanswered.is_empty() => {
                        bail!(
                            "{err:#}. Provide these settings with --param name=value: {}",
                            unanswered.join(", ")
                        )
                    }
                    Err(err) => return Err(err),
                }
            }
            // The button of the "Sign in to ... again" item (D-056).
            "drive.sign_in_again" => {
                let id = p
                    .get("drive_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| anyhow!("which cloud?"))?;
                let ev = events.clone();
                let mut on_event = move |fe: FlowEvent| {
                    if let FlowEvent::OpenBrowser(url) = fe {
                        let _ = ev.send(json!({"open_browser": url}));
                    }
                };
                let d = e.sign_in_again(id, &mut |_| Answer::Cancel, &mut on_event).await?;
                self.drive_json(&d)
            }
            "drive.connect" if p.get("drive_id").is_some() => {
                // A disconnected drive, again: its own account and folder.
                let d = self.drive_arg(&p)?;
                let d = e.reconnect(d.id).await?;
                self.drive_json(&d)
            }
            "drive.connect" => {
                let spec = p
                    .get("remote")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("which remote?"))?;
                // `remote`, or the rclone form `remote:Folder/Subfolder`.
                let (remote, mut root) = synclone_core::scope::parse_location(spec)?;
                if let Some(r) = p.get("root_path").and_then(Value::as_str) {
                    root = synclone_core::scope::normalize_root(r)?;
                }
                let d = e
                    .connect_folder(&remote, &root, p.get("name").and_then(Value::as_str))
                    .await?;
                self.drive_json(&d)
            }
            "drive.accounts" => {
                let kind = p.get("type").and_then(Value::as_str).unwrap_or("");
                serde_json::to_value(e.accounts(kind).await?)?
            }
            "drive.folders" => {
                let remote = p
                    .get("remote")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("which remote?"))?;
                let path = p.get("path").and_then(Value::as_str).unwrap_or("");
                let path = synclone_core::scope::normalize_root(path)?;
                json!({"path": path, "folders": e.list_folders(remote, &path).await?})
            }
            "drive.check_folder" => {
                let remote = p
                    .get("remote")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("which remote?"))?;
                let root = p.get("root_path").and_then(Value::as_str).unwrap_or("");
                serde_json::to_value(e.check_folder(remote, root).await?)?
            }
            "drive.import" => {
                let added = e.import_remotes().await?;
                Value::Array(
                    added
                        .into_iter()
                        .map(|d| json!({"id": d.id, "name": d.display_name}))
                        .collect(),
                )
            }
            "drive.remove" => {
                let d = self.drive_arg(&p)?;
                let recover = p.get("recover").and_then(Value::as_bool).unwrap_or(false);
                let forget = p.get("forget").and_then(Value::as_bool).unwrap_or(false);
                let sign_out = p.get("sign_out").and_then(Value::as_bool).unwrap_or(false);
                let recovered = if d.state == DriveState::Connected {
                    e.disconnect(d.id, recover).await?
                } else {
                    None
                };
                if forget || sign_out {
                    e.forget_drive(d.id, sign_out).await?;
                }
                json!({"name": d.display_name, "recovered": recovered})
            }
            // Remove for good (D-061): what it will do, then do it.
            "drive.remove_preview" => {
                let d = self.drive_arg(&p)?;
                serde_json::to_value(e.remove_preview(d.id)?)?
            }
            // What needs attention: the drive's cloud was emptied on purpose.
            "drive.emptied_ok" => {
                let d = self.drive_arg(&p)?;
                e.emptied_on_purpose(d.id)?;
                json!({ "ok": true })
            }
            "drive.remove_for_good" => {
                let d = self.drive_arg(&p)?;
                let keep = p.get("keep_unsynced").and_then(Value::as_bool).unwrap_or(false);
                serde_json::to_value(e.remove_drive(d.id, keep).await?)?
            }
            "drive.rename" => {
                let d = self.drive_arg(&p)?;
                let new = p
                    .get("new_name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("new name?"))?;
                let old_dir = self.folder(&d);
                let nd = e.rename_drive(d.id, new)?;
                if old_dir.exists() {
                    std::fs::rename(&old_dir, self.folder(&nd))?;
                }
                json!({"name": nd.display_name})
            }
            "drive.pause" | "drive.resume" => {
                let d = self.drive_arg(&p)?;
                e.set_paused(d.id, method == "drive.pause")?;
                json!({"name": d.display_name, "paused": method == "drive.pause"})
            }
            "pause_all" | "resume_all" => {
                for d in e.drives()? {
                    e.set_paused(d.id, method == "pause_all")?;
                }
                json!({"paused": method == "pause_all"})
            }
            "ls" => {
                let d = self.drive_arg(&p)?;
                let path = Self::path_arg(&p)?;
                if e.db.listed_at(d.id, &path)?.is_none() {
                    e.index_dir(&d, &path).await?;
                }
                let kids = e.db.children(d.id, &path)?;
                Value::Array(
                    kids.into_iter()
                        .map(|i| {
                            json!({
                                "name": i.path.name(),
                                "is_dir": i.is_dir,
                                "size": i.remote.as_ref().map(|r| r.size),
                                "state": i.local_state,
                                "pinned": i.pinned,
                                "unsyncable": i.unsyncable,
                            })
                        })
                        .collect(),
                )
            }
            "open" => {
                let d = self.drive_arg(&p)?;
                let path = Self::path_arg(&p)?;
                e.handle_event(ProviderEvent::HydrationRequested {
                    drive: d.id,
                    path: path.clone(),
                })?;
                e.run_until_idle(false, 50).await?;
                json!({"path": self.engine.provider.content_path(&d, &path)})
            }
            "download" => {
                let d = self.drive_arg(&p)?;
                let path = Self::path_arg(&p)?;
                let recursive = p.get("recursive").and_then(Value::as_bool).unwrap_or(true);
                e.pin(d.id, &path, recursive).await?;
                if p.get("wait").and_then(Value::as_bool).unwrap_or(true) {
                    e.run_until_idle(false, 10_000).await?;
                }
                json!({"path": self.engine.provider.content_path(&d, &path)})
            }
            "free" => {
                let d = self.drive_arg(&p)?;
                let path = Self::path_arg(&p)?;
                let recursive = p.get("recursive").and_then(Value::as_bool).unwrap_or(true);
                let kept = e.free(d.id, &path, recursive)?;
                json!({"kept": kept})
            }
            "sync" => {
                let ids: Vec<DriveId> = match self.drive_arg(&p) {
                    Ok(d) => vec![d.id],
                    Err(_) => e
                        .drives()?
                        .into_iter()
                        .filter(|d| d.state == DriveState::Connected)
                        .map(|d| d.id)
                        .collect(),
                };
                // Answered in bounded time whatever the drives are doing
                // (B2 of the 8 Dec retest, D-051): the work runs beside this
                // request and goes on after the answer when it takes longer.
                let wait = p
                    .get("wait_secs")
                    .and_then(Value::as_u64)
                    .unwrap_or(REFRESH_ANSWER_SECS)
                    .min(600);
                let (eng, drives) = (e.clone(), ids.clone());
                let work = tokio::spawn(async move { eng.refresh(&drives, Duration::from_secs(wait)).await });
                let reports: Vec<Value> = ids.iter().map(|id| json!({"drive_id": id})).collect();
                match tokio::time::timeout(Duration::from_secs(wait + 5), work).await {
                    Ok(done) => {
                        let run = done.context("Refresh stopped")??;
                        json!({"drives": reports, "ops": run, "still_working": run.waiting > 0})
                    }
                    Err(_) => {
                        tracing::info!("Refresh answered after {wait} s; the work goes on");
                        self.wake.notify_one();
                        json!({"drives": reports, "still_working": true})
                    }
                }
            }
            "drive.service_options" => {
                let kind = p
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("which kind of cloud storage?"))?;
                let provs = e.api.config_providers().await?;
                let prov = provs
                    .into_iter()
                    .find(|x| x.name == kind)
                    .ok_or_else(|| anyhow!("unknown kind of cloud storage {kind:?}"))?;
                let mut form = service_form(&prov);
                if kind == "drive" && !e.google_available() {
                    form["unavailable"] = json!(synclone_core::oauth::GOOGLE_UNAVAILABLE);
                }
                form
            }
            "drive.suggest_name" => {
                let kind = p.get("type").and_then(Value::as_str).unwrap_or("");
                json!({"name": e.unique_display_name(synclone_core::engine::drives::service_name(kind))?})
            }
            "drive.cancel_signin" => {
                e.api.oauth_stop().await?;
                json!({"cancelled": true})
            }
            "settings.get" => self.settings_json()?,
            "settings.set" => {
                if let Some(rate) = p.get("bandwidth_limit").and_then(Value::as_str) {
                    let rate = if rate.trim().is_empty() { "off" } else { rate.trim() };
                    e.api.bwlimit(rate).await?;
                    e.db.set_setting("bandwidth_limit", rate)?;
                }
                if let Some(mins) = p.get("poll_minutes").and_then(Value::as_i64) {
                    let secs = mins.clamp(1, 24 * 60) * 60;
                    e.db.set_setting("poll_interval_secs", &secs.to_string())?;
                    for mut d in e.drives()? {
                        d.poll_interval_secs = secs;
                        e.db.update_drive(&d)?;
                    }
                }
                if let Some(list) = p.get("ignore").and_then(Value::as_array) {
                    let pats: Vec<String> = list
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                    e.db.set_setting("extra_ignore", &serde_json::to_string(&pats)?)?;
                }
                self.settings_json()?
            }
            "trash.list" => {
                let names = self.drive_names()?;
                serde_json::to_value(
                    e.trash_list()?
                        .into_iter()
                        .map(|t| json!({"id": t.id, "drive_id": t.drive_id, "drive": names.get(&t.drive_id), "path": t.path, "is_dir": t.is_dir, "size": t.size, "deleted_at": t.deleted_at}))
                        .collect::<Vec<_>>(),
                )?
            }
            "trash.restore" => {
                if p.get("all").and_then(Value::as_bool).unwrap_or(false) {
                    json!({"restored": e.restore_all()?})
                } else {
                    let id = p
                        .get("id")
                        .and_then(Value::as_i64)
                        .ok_or_else(|| anyhow!("which trash entry?"))?;
                    e.restore_trash(id, None)?;
                    json!({"restored": 1})
                }
            }
            "trash.empty" => {
                // With `ids`: only those entries ("Delete selected from
                // the cloud"); the question counts what will be deleted.
                let ids: Option<Vec<i64>> = match p.get("ids") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(serde_json::from_value(v.clone()).context("which trash entries?")?),
                };
                let entries = match &ids {
                    Some(ids) => e.trash_selection(ids)?,
                    None => e.trash_list()?,
                };
                let summary = synclone_core::engine::trash::TrashSummary {
                    count: entries.len(),
                    total_size: entries.iter().map(|t| t.size).sum(),
                };
                if !p.get("confirm").and_then(Value::as_bool).unwrap_or(false) {
                    bail!(
                        "this deletes {} item(s), {} bytes, from the cloud (to the service's own trash where it has one). Confirm with --yes",
                        summary.count,
                        summary.total_size
                    );
                }
                e.request_empty_trash_of(ids.as_deref())?;
                e.run_until_idle(false, 10_000).await?;
                // What was really deleted: an item that changed in the
                // cloud meanwhile is put back instead.
                let mut deleted = 0;
                for t in &entries {
                    if e.db.trash_entry(t.id)?.is_some_and(|t| t.status == "emptied") {
                        deleted += 1;
                    }
                }
                json!({"emptied": summary, "deleted": deleted, "left": e.trash_summary()?})
            }
            "conflicts.list" => {
                let all = p.get("all").and_then(Value::as_bool).unwrap_or(false);
                let mut out = Vec::new();
                let list = if all {
                    e.db.conflicts(true)?
                } else {
                    e.open_conflicts()?
                };
                for c in list {
                    let d = e.drive(c.drive_id).ok();
                    let mut v = serde_json::to_value(&c)?;
                    v["drive"] = json!(d.as_ref().map(|d| d.display_name.clone()));
                    // For "Show in folder".
                    v["copy_local_path"] = json!(d.map(|d| e.provider.content_path(&d, &c.conflict_copy_path)));
                    out.push(v);
                }
                Value::Array(out)
            }
            "conflicts.resolve" => {
                let id = p
                    .get("id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| anyhow!("which conflict?"))?;
                e.db.resolve_conflict(id)?;
                json!({"resolved": id})
            }
            // Requests to each cloud sign-in since the service started,
            // for the test kit's account of a round (D-055).
            "cloud.calls" => serde_json::to_value(e.api.calls_by_remote())?,
            "transfers" => serde_json::to_value(e.transfers.list())?,
            "activity" => {
                let n = p.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize;
                // Each line names its cloud drive: two drives can both have
                // a "Deck Photos" folder (N7 of the 6 Dec retest).
                let names = self.drive_names()?;
                let mut list = Vec::new();
                for a in e.db.activity(n)? {
                    let drive = a.drive_id.and_then(|id| names.get(&id).cloned());
                    let line = synclone_core::activity_line(drive.as_deref(), &a.message);
                    let mut v = serde_json::to_value(&a)?;
                    v["drive"] = json!(drive);
                    v["line"] = json!(line);
                    list.push(v);
                }
                Value::Array(list)
            }
            "unsyncable" => {
                let mut out = Vec::new();
                for d in e.drives()? {
                    for i in e.db.unsyncable_items(d.id)? {
                        out.push(json!({"drive": d.display_name, "path": i.path, "reason": i.unsyncable}));
                    }
                }
                Value::Array(out)
            }
            // What "Attention needed" is about, in plain words (bug 9 of
            // the alpha.1 trial: the tray said so and nothing more).
            "attention" => {
                let names = self.drive_names()?;
                let name = |id: DriveId| names.get(&id).cloned().unwrap_or_else(|| "a cloud drive".into());
                let mut items = Vec::new();
                for d in e.drives()? {
                    if d.state == DriveState::Connected {
                        if let Some(why) = &d.attention {
                            items.push(json!({
                                "kind": "drive",
                                "drive_id": d.id,
                                "title": format!("{} is not syncing", d.display_name),
                                "text": why,
                            }));
                        }
                    }
                }
                // A sign-in that works and sees nothing at all where the
                // drive held files (D-061).
                for d in e.drives()? {
                    if let Some(held) = e.shows_nothing(&d).ok().flatten() {
                        let service = service_name(&d.provider_type);
                        let who = e.account_of(&d).map(|a| format!(" as {}", a.name)).unwrap_or_default();
                        let place = if d.root_path.is_empty() {
                            format!("in {service}")
                        } else {
                            format!("in the folder \u{201c}{}\u{201d} of {service}", d.root_path)
                        };
                        items.push(json!({
                            "kind": "empty",
                            "drive_id": d.id,
                            "title": format!("{} shows nothing in the cloud", d.display_name),
                            "text": format!(
                                "Synclone is signed in to {service}{who} and finds nothing at all {place}, where there {}. Nothing was deleted from {service}. If you emptied it yourself, choose \u{201c}I emptied it\u{201d}. If you expected your files here, this may be another account than the one you meant: remove {} and add it again, signing in to the right account.",
                                if held == 1 { "was 1 file".to_string() } else { format!("were {held} files") },
                                d.display_name
                            ),
                        }));
                    }
                }
                // A sign-in that has to be made again: one item per
                // sign-in, whatever number of folders is connected on it.
                let mut asked: Vec<String> = Vec::new();
                for d in e.drives()? {
                    if d.state != DriveState::Connected || asked.contains(&d.remote_name) {
                        continue;
                    }
                    if let Some(text) = e.sign_in_needed(d.id) {
                        asked.push(d.remote_name.clone());
                        let service = service_name(&d.provider_type);
                        items.push(json!({
                            "kind": "sign_in",
                            "drive_id": d.id,
                            "service": service,
                            "title": format!("Sign in to {service} again"),
                            "text": text,
                        }));
                    }
                }
                for op in e.failed_steps()? {
                    let what = synclone_core::engine::ops::failed_action(&op.kind);
                    let shown = if op.path.is_root() {
                        name(op.drive_id)
                    } else {
                        op.path.to_string()
                    };
                    items.push(json!({
                        "kind": "failed",
                        "id": op.id,
                        "title": format!("Could not {what} \u{201c}{shown}\u{201d} in {}", name(op.drive_id)),
                        "text": "Synclone tried several times and stopped. Nothing was deleted. Try again, for example once you are back online.",
                        "details": op.last_error,
                    }));
                }
                let conflicts = e.open_conflicts()?.len();
                if conflicts > 0 {
                    items.push(json!({
                        "kind": "conflicts",
                        "title": format!("{conflicts} file{} changed in two places", if conflicts == 1 { "" } else { "s" }),
                        "text": "These files changed on this computer and in the cloud at the same time. Synclone kept both versions. Open Conflicts to see them, and mark each one done when you have checked it.",
                    }));
                }
                for d in e.drives()? {
                    for i in e.db.unsyncable_items(d.id)? {
                        items.push(json!({
                            "kind": "unsyncable",
                            "title": format!("\u{201c}{}\u{201d} in {} is not synced", i.path, d.display_name),
                            "text": i.unsyncable,
                        }));
                    }
                }
                json!({ "items": items })
            }
            // Where the Synclone folder lives: chosen on first run, before
            // any cloud is added (retest item 8). The service then starts
            // again on it, in this same process (D-039): it lets go of the
            // old folder itself, so nothing races for Windows' registration.
            "location.check" | "location.set" => {
                let path = p
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .ok_or_else(|| anyhow!("which folder?"))?;
                let same = |a: &Path, b: &Path| {
                    a.display().to_string().trim_end_matches(['\\', '/']).to_lowercase()
                        == b.display().to_string().trim_end_matches(['\\', '/']).to_lowercase()
                };
                let current = self.config.sync_root.clone();
                let keep = same(Path::new(path), &current);
                // On a first run even the suggested folder is checked (it may
                // already hold other files) and then written down.
                if keep && !self.config.first_run {
                    return Ok(json!({ "ok": true, "path": current, "changed": false }));
                }
                let checked = if keep {
                    // First run, the suggested folder kept: it is checked
                    // like any other (nothing is there yet).
                    match check_location(Path::new(path), &self.config.state_dir.join("not-chosen-yet")) {
                        Ok(p) => p,
                        Err(reason) => return Ok(json!({ "ok": false, "reason": reason })),
                    }
                } else {
                    match check_location(Path::new(path), &current) {
                        Ok(p) => p,
                        Err(reason) => return Ok(json!({ "ok": false, "reason": reason })),
                    }
                };
                if method == "location.check" {
                    return Ok(json!({ "ok": true, "path": checked, "changed": true }));
                }
                if !e.drives()?.is_empty() {
                    bail!("The Synclone folder can be chosen only before the first cloud storage is added.");
                }
                std::fs::create_dir_all(&checked).with_context(|| format!("creating {}", checked.display()))?;
                std::fs::create_dir_all(&self.config.state_dir)?;
                std::fs::write(location_file(&self.config.state_dir), checked.display().to_string())?;
                let _ = std::fs::remove_file(location_error_file(&self.config.state_dir));
                tracing::info!("the Synclone folder will be {}", checked.display());
                // After this answer is on its way.
                self.restart.store(true, std::sync::atomic::Ordering::SeqCst);
                let now = self.restart_now.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    now.notify_one();
                });
                json!({ "ok": true, "path": checked, "changed": true })
            }
            "attention.retry" => {
                let id = p.get("id").and_then(Value::as_i64);
                json!({ "retried": e.db.retry_failed(id)? })
            }
            "ops" => serde_json::to_value(e.db.ops(None)?)?,
            "shutdown" => {
                self.shutdown();
                json!({"stopping": true})
            }
            other => bail!("unknown method {other}"),
        })
    }
}

async fn write_line<W: AsyncWrite + Unpin>(w: &tokio::sync::Mutex<W>, v: &Value) -> std::io::Result<()> {
    let mut s = serde_json::to_string(v).unwrap_or_default();
    s.push('\n');
    let mut g = w.lock().await;
    g.write_all(s.as_bytes()).await?;
    g.flush().await
}

/// Log to stderr (RUST_LOG controls the level; default info).
pub fn init_logging() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .try_init();
}

/// Entry point used by both `synclone-daemon` and `synclonectl daemon`.
pub async fn run_from_env() -> Result<()> {
    let mut moved = false;
    loop {
        let config = Config::from_env();
        let logs = config.state_dir.join("logs");
        std::fs::create_dir_all(&logs)?;
        let state_dir = config.state_dir.clone();
        let d = match Daemon::start(config).await {
            Ok(d) => d,
            // The folder just chosen on first run cannot be used: say why,
            // in plain words, and carry on with the previous one (D-039).
            Err(e) if moved && location_file(&state_dir).exists() => {
                tracing::error!("{e:#}");
                let _ = std::fs::write(location_error_file(&state_dir), plain_location_error(&e));
                let _ = std::fs::remove_file(location_file(&state_dir));
                moved = false;
                continue;
            }
            Err(e) => return Err(e),
        };
        let d2 = d.clone();
        let ctrl_c = tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            d2.shutdown();
        });
        let r = d.clone().run().await;
        ctrl_c.abort();
        if r.is_ok() && d.restart_requested() {
            tracing::info!("starting again on the newly chosen Synclone folder");
            moved = true;
            continue;
        }
        return r;
    }
}

/// What the wizard says when the folder chosen on first run could not be
/// connected to Windows. No codes, paths or commands (PLAN.md section 6.4).
pub fn plain_location_error(e: &anyhow::Error) -> String {
    let busy = e.chain().any(|c| {
        let s = c.to_string();
        s.contains("0x8007017C") || s.contains("cloud operation is invalid")
    });
    if busy {
        "Windows is still busy with the previous Synclone folder, so the new one could not be set up yet. \
         Synclone kept the previous folder. Wait a moment, then try again."
            .into()
    } else {
        "Synclone could not set up its folder there, so it kept the previous one. \
         Try again, or choose another folder."
            .into()
    }
}

/// What the "Add cloud storage" wizard needs to sign in to a service
/// (PLAN.md §6.2): browser sign-in, a pasted token, or a form built from
/// the service's options (required ones first; the rest under Advanced).
pub fn service_form(prov: &synclone_rclone::ProviderInfo) -> Value {
    let has = |n: &str| prov.options.iter().any(|o| o.name == n);
    let auth = if prov.name == "drime" || (has("access_token") && !has("token")) {
        "token"
    } else if has("token") && has("client_id") {
        "browser"
    } else {
        "form"
    };
    // Handled by the sign-in itself, or never wanted (D-008).
    let skip = |n: &str| {
        matches!(
            n,
            "token" | "auth_url" | "token_url" | "config_is_local" | "hard_delete"
        ) || (auth == "token" && n == "access_token")
    };
    let options: Vec<Value> = prov
        .options
        .iter()
        .filter(|o| o.hide == 0 && !skip(&o.name))
        .map(|o| {
            let advanced = o.advanced || (auth == "browser" && !o.required) || matches!(o.name.as_str(), "client_id" | "client_secret");
            json!({
                "name": o.name,
                "help": o.help.lines().next().unwrap_or(""),
                "required": o.required,
                "advanced": advanced,
                "password": o.is_password || o.sensitive,
                "default": o.default,
                "kind": o.kind,
                "examples": o.examples.as_ref().map(|ex| ex.iter().map(|e| json!({"value": e.value, "help": e.help})).collect::<Vec<_>>()),
            })
        })
        .collect();
    // "Where do I find this?": the page rclone's own help for the token
    // option points to, if it names one.
    let token_help = prov
        .options
        .iter()
        .find(|o| o.name == "access_token")
        .and_then(|o| o.help.split_whitespace().find(|w| w.starts_with("https://")))
        .map(|u| u.trim_end_matches(['.', ',', ')', '"']).to_string());
    json!({
        "type": prov.name,
        "name": synclone_core::engine::drives::service_name(&prov.name),
        "description": prov.description,
        "auth": auth,
        "token_option": if auth == "token" { Some("access_token") } else { None },
        "token_help_url": token_help,
        "options": options,
    })
}

/// The one line the tray shows first. Something that needs the user comes
/// before everything; a service that refuses an account for now (D-055) is
/// said by name, because "Syncing" would not be true and "Attention
/// needed" would ask the user for something they cannot do.
pub fn headline_state<S: AsRef<str>>(attention: bool, all_paused: bool, waiting_for: &[S], pending: usize) -> String {
    if attention {
        "Attention needed".into()
    } else if all_paused {
        "Paused".into()
    } else if let [one] = waiting_for {
        format!("Waiting for {}", one.as_ref())
    } else if !waiting_for.is_empty() {
        "Waiting for cloud services".into()
    } else if pending > 0 {
        "Syncing".into()
    } else {
        "Up to date".into()
    }
}

#[cfg(test)]
mod headline_tests {
    use super::headline_state;

    #[test]
    fn a_service_that_refuses_for_now_is_named_and_is_not_attention() {
        assert_eq!(headline_state(false, false, &["OneDrive"], 4), "Waiting for OneDrive");
        assert_eq!(headline_state(false, false, &["OneDrive"], 0), "Waiting for OneDrive");
        assert_eq!(
            headline_state(false, false, &["Google Drive", "OneDrive"], 0),
            "Waiting for cloud services"
        );
    }

    #[test]
    fn the_other_headlines_are_as_before() {
        assert_eq!(headline_state(true, false, &["OneDrive"], 4), "Attention needed");
        assert_eq!(headline_state::<&str>(false, true, &[], 4), "Paused");
        assert_eq!(headline_state::<&str>(false, false, &[], 4), "Syncing");
        assert_eq!(headline_state::<&str>(false, false, &[], 0), "Up to date");
    }
}
