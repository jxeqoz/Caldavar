use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::config::Config;
use crate::crypto::random_hex;
use crate::state::AppState;
use crate::store::AccountType;

const EXECUTABLE: &str = "hon_x64.exe";
const VARIANT: &str = "was";
const BASE_GAME_PORT: u32 = 11235;
const BASE_VOICE_PORT: u32 = 11435;
const PING_PORT: u32 = 11234;
const HOST_LOGIN: &str = "CALDAVAR_HOST";
const RESTART_DELAY: Duration = Duration::from_secs(5);
const SYNC_MARKER: &str = "caldavar-manifest.txt";

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(rename = "hashAlgorithm")]
    hash_algorithm: String,
    files: BTreeMap<String, ManifestEntry>,
}

#[derive(Deserialize)]
struct ManifestEntry {
    size: u64,
    hash: String,
}

#[derive(Serialize, Deserialize)]
struct HostCredentials {
    login: String,
    password: String,
}

#[derive(Default)]
struct Launcher {
    child: Mutex<Option<Child>>,
    wanted: AtomicBool,
    syncing: AtomicBool,
    windows_shown: AtomicBool,
    hidden_windows: Mutex<Vec<(isize, u32)>>,
}

#[cfg(windows)]
mod desktop {
    use std::collections::HashSet;

    const SNAPSHOT_PROCESSES: u32 = 0x2;
    const INVALID_HANDLE: isize = -1;
    const HIDE: i32 = 0;
    const SHOW_WITHOUT_ACTIVATING: i32 = 4;
    const KILL_ON_JOB_CLOSE: u32 = 0x2000;
    const EXTENDED_LIMIT_INFORMATION: i32 = 9;

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        per_process_user_time: i64,
        per_job_user_time: i64,
        flags: u32,
        minimum_working_set: usize,
        maximum_working_set: usize,
        active_processes: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io: [u64; 6],
        process_memory: usize,
        job_memory: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }

    #[repr(C)]
    struct ProcessEntry {
        size: u32,
        usage: u32,
        process_id: u32,
        default_heap_id: usize,
        module_id: u32,
        threads: u32,
        parent_process_id: u32,
        priority: i32,
        flags: u32,
        exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> isize;
        fn Process32FirstW(snapshot: isize, entry: *mut ProcessEntry) -> i32;
        fn Process32NextW(snapshot: isize, entry: *mut ProcessEntry) -> i32;
        fn CloseHandle(handle: isize) -> i32;
        fn CreateJobObjectW(attributes: *const std::ffi::c_void, name: *const u16) -> isize;
        fn SetInformationJobObject(job: isize, class: i32, information: *const std::ffi::c_void, length: u32) -> i32;
        fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        fn GetCurrentProcess() -> isize;
    }

    pub fn kill_children_on_exit() -> bool {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job == 0 {
                return false;
            }
            let mut limits = ExtendedLimits::default();
            limits.basic.flags = KILL_ON_JOB_CLOSE;
            let information = &limits as *const ExtendedLimits as *const std::ffi::c_void;
            let assigned = SetInformationJobObject(job, EXTENDED_LIMIT_INFORMATION, information, size_of::<ExtendedLimits>() as u32) != 0
                && AssignProcessToJobObject(job, GetCurrentProcess()) != 0;
            if !assigned {
                CloseHandle(job);
            }
            assigned
        }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(callback: unsafe extern "system" fn(isize, isize) -> i32, parameter: isize) -> i32;
        fn GetWindowThreadProcessId(window: isize, process_id: *mut u32) -> u32;
        fn IsWindowVisible(window: isize) -> i32;
        fn ShowWindow(window: isize, command: i32) -> i32;
    }

    fn process_tree(root: u32) -> HashSet<u32> {
        let mut pairs = Vec::new();
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(SNAPSHOT_PROCESSES, 0);
            if snapshot != INVALID_HANDLE {
                let mut entry: ProcessEntry = std::mem::zeroed();
                entry.size = size_of::<ProcessEntry>() as u32;
                let mut more = Process32FirstW(snapshot, &mut entry) != 0;
                while more {
                    pairs.push((entry.process_id, entry.parent_process_id));
                    more = Process32NextW(snapshot, &mut entry) != 0;
                }
                CloseHandle(snapshot);
            }
        }
        let mut tree = HashSet::from([root]);
        loop {
            let before = tree.len();
            for &(process, parent) in &pairs {
                if process != 0 && tree.contains(&parent) {
                    tree.insert(process);
                }
            }
            if tree.len() == before {
                return tree;
            }
        }
    }

    fn owner(window: isize) -> u32 {
        let mut process_id = 0;
        unsafe { GetWindowThreadProcessId(window, &mut process_id) };
        process_id
    }

    struct Search {
        processes: HashSet<u32>,
        found: Vec<(isize, u32)>,
    }

    unsafe extern "system" fn collect_visible(window: isize, parameter: isize) -> i32 {
        let search = unsafe { &mut *(parameter as *mut Search) };
        let process_id = owner(window);
        if search.processes.contains(&process_id) && unsafe { IsWindowVisible(window) } != 0 {
            search.found.push((window, process_id));
        }
        1
    }

    // CSystem::InitDedicatedConsole `0x1809E4870`
    pub fn hide_tree(root: u32, hidden: &mut Vec<(isize, u32)>) {
        let mut search = Search { processes: process_tree(root), found: Vec::new() };
        unsafe { EnumWindows(collect_visible, &mut search as *mut Search as isize) };
        for &(window, _) in &search.found {
            unsafe { ShowWindow(window, HIDE) };
        }
        hidden.retain(|(_, process_id)| search.processes.contains(process_id));
        hidden.extend(search.found);
    }

    pub fn show_tree(root: u32, hidden: &mut Vec<(isize, u32)>) {
        let processes = process_tree(root);
        for (window, process_id) in hidden.drain(..) {
            if processes.contains(&process_id) && owner(window) == process_id {
                unsafe { ShowWindow(window, SHOW_WITHOUT_ACTIVATING) };
            }
        }
    }
}

#[cfg(not(windows))]
mod desktop {
    pub fn kill_children_on_exit() -> bool {
        false
    }
    pub fn hide_tree(_root: u32, _hidden: &mut Vec<(isize, u32)>) {}
    pub fn show_tree(_root: u32, _hidden: &mut Vec<(isize, u32)>) {}
}

static LAUNCHER: OnceLock<Launcher> = OnceLock::new();

fn launcher() -> &'static Launcher {
    LAUNCHER.get_or_init(Launcher::default)
}

fn directory(config: &Config) -> PathBuf {
    let folder = PathBuf::from(&config.match_server_dir);
    std::path::absolute(&folder).unwrap_or(folder)
}

fn executable(config: &Config) -> PathBuf {
    directory(config).join(EXECUTABLE)
}

fn data_directory(config: &Config) -> PathBuf {
    Path::new(&config.accounts_file).parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

fn base_url(config: &Config) -> String {
    let base = config.match_server_cdn.trim().trim_end_matches('/');
    let base = if base.contains("://") { base.to_string() } else { format!("https://{base}") };
    format!("{base}/{VARIANT}/")
}

#[derive(Default)]
struct Progress {
    total: AtomicU64,
    done: AtomicU64,
    files_total: AtomicUsize,
    files_done: AtomicUsize,
    current: Mutex<(&'static str, String)>,
    finished: AtomicBool,
}

impl Progress {
    fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    fn set_current(&self, phase: &'static str, file: &str) {
        *self.current.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = (phase, file.to_string());
    }

    fn line(&self, started: Instant) -> String {
        const WIDTH: usize = 28;
        let total = self.total.load(Ordering::Relaxed).max(1);
        let done = self.done.load(Ordering::Relaxed).min(total);
        let fraction = done as f64 / total as f64;
        let filled = ((fraction * WIDTH as f64).round() as usize).min(WIDTH);
        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        let rate = done as f64 / elapsed;
        let eta = if rate > 0.0 { ((total - done) as f64 / rate) as u64 } else { 0 };
        let (phase, file) = self.current.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        let file: String = file.rsplit('/').next().unwrap_or_default().chars().take(28).collect();
        format!(
            "  [{}{}] {:>5.1}%  {:.2}/{:.2} GB  {:>5.1} MB/s  ETA {}:{:02}  {} {}/{} {}",
            "█".repeat(filled),
            "░".repeat(WIDTH - filled),
            fraction * 100.0,
            done as f64 / 1e9,
            total as f64 / 1e9,
            rate / 1e6,
            eta / 60,
            eta % 60,
            phase,
            self.files_done.load(Ordering::Relaxed),
            self.files_total.load(Ordering::Relaxed),
            file
        )
    }
}

fn sha256_file(path: &Path, progress: Option<&Progress>) -> anyhow::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        if let Some(progress) = progress {
            progress.add(read as u64);
        }
    }
    Ok(hex::encode(hasher.finalize()))
}

fn up_to_date(path: &Path, entry: &ManifestEntry, progress: Option<&Progress>) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.len() == entry.size)
        && sha256_file(path, progress).is_ok_and(|hash| hash.eq_ignore_ascii_case(&entry.hash))
}

fn escape_path(relative: &str) -> String {
    relative
        .split('/')
        .map(|segment| form_urlencoded::byte_serialize(segment.as_bytes()).collect::<String>().replace('+', "%20"))
        .collect::<Vec<_>>()
        .join("/")
}

fn download(url: &str, target: &Path, entry: &ManifestEntry, progress: Option<&Progress>) -> anyhow::Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = target.with_extension("caldavar-part");
    let mut response = ureq::get(url).header("User-Agent", "CALDAVAR").call().with_context(|| format!("GET {url}"))?;
    let mut reader = response.body_mut().with_config().limit(entry.size + 1).reader();
    let mut file = std::fs::File::create(&partial)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut written = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])?;
        written += read as u64;
        if let Some(progress) = progress {
            progress.add(read as u64);
        }
    }
    file.flush()?;
    drop(file);
    let hash = hex::encode(hasher.finalize());
    if written != entry.size || !hash.eq_ignore_ascii_case(&entry.hash) {
        let _ = std::fs::remove_file(&partial);
        bail!("{url}: got {written} bytes with hash {hash}, expected {} bytes with hash {}", entry.size, entry.hash);
    }
    std::fs::rename(&partial, target)?;
    Ok(())
}

fn marker(config: &Config) -> PathBuf {
    directory(config).join(SYNC_MARKER)
}

pub fn installed(config: &Config) -> bool {
    executable(config).exists() && marker(config).exists()
}

fn run_sync(config: &Config, progress: Option<&Progress>) -> anyhow::Result<()> {
    let root = directory(config);
    std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
    let base = base_url(config);
    let text = ureq::get(&format!("{base}manifest.json"))
        .header("User-Agent", "CALDAVAR")
        .call()?
        .body_mut()
        .read_to_string()?;
    let manifest: Manifest = serde_json::from_str(&text).context("parsing manifest.json")?;
    if !manifest.hash_algorithm.replace('-', "").eq_ignore_ascii_case("sha256") {
        bail!("unsupported manifest hash algorithm {}", manifest.hash_algorithm);
    }
    let total: u64 = manifest.files.values().map(|entry| entry.size).sum();
    if let Some(progress) = progress {
        progress.total.store(total, Ordering::Relaxed);
        progress.files_total.store(manifest.files.len(), Ordering::Relaxed);
    } else {
        info!("match server files {}: {} file(s), {:.2} GB in total", manifest.version, manifest.files.len(), total as f64 / 1e9);
    }
    let mut fetched = 0u64;
    let mut checked = 0usize;
    for (relative, entry) in &manifest.files {
        checked += 1;
        let target = root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
        let before = progress.map(|progress| progress.done.load(Ordering::Relaxed)).unwrap_or_default();
        if let Some(progress) = progress {
            progress.set_current("checking", relative);
        }
        if up_to_date(&target, entry, progress) {
            if let Some(progress) = progress {
                progress.files_done.store(checked, Ordering::Relaxed);
            }
            continue;
        }
        match progress {
            Some(progress) => {
                progress.done.store(before, Ordering::Relaxed);
                progress.set_current("downloading", relative);
            }
            None => info!("[{checked}/{}] downloading {relative} ({:.1} MB)", manifest.files.len(), entry.size as f64 / 1e6),
        }
        download(&format!("{base}{}", escape_path(relative)), &target, entry, progress)?;
        fetched += entry.size;
        if let Some(progress) = progress {
            progress.files_done.store(checked, Ordering::Relaxed);
        }
    }
    std::fs::write(marker(config), &manifest.version)?;
    if progress.is_none() {
        info!("match server files are up to date ({:.2} GB downloaded)", fetched as f64 / 1e9);
    }
    Ok(())
}

pub fn synchronise(config: &Config) -> anyhow::Result<()> {
    run_sync(config, None)
}

pub fn setup(config: &Config) -> bool {
    installed(config) || synchronise_with_progress(config)
}

pub fn synchronise_with_progress(config: &Config) -> bool {
    use std::io::IsTerminal;

    let interactive = std::io::stdout().is_terminal();
    #[cfg(windows)]
    let interactive = interactive && nu_ansi_term::enable_ansi_support().is_ok();
    let folder = directory(config);
    println!();
    println!("  CALDAVAR setup: checking the HoN match server files");
    println!("  folder  {}", folder.display());
    println!("  source  {}", base_url(config));
    println!("  checking and downloading about 2.3 GB, the server starts when this finishes");
    println!();

    let progress = Progress::default();
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut last_reported = 0;
            while !progress.finished.load(Ordering::Relaxed) {
                if interactive {
                    print!("\r\x1b[2K{}", progress.line(started));
                    let _ = std::io::stdout().flush();
                } else {
                    let total = progress.total.load(Ordering::Relaxed).max(1);
                    let percent = progress.done.load(Ordering::Relaxed) * 100 / total;
                    if percent >= last_reported + 5 {
                        last_reported = percent;
                        println!("{}", progress.line(started));
                    }
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        let result = run_sync(config, Some(&progress));
        progress.finished.store(true, Ordering::Relaxed);
        result
    });
    if interactive {
        print!("\r\x1b[2K");
    }
    match result {
        Ok(()) => {
            println!("{}", progress.line(started));
            println!("  match server ready in {} s", started.elapsed().as_secs());
            println!();
            true
        }
        Err(error) => {
            println!("  match server download failed: {error:#}");
            println!("  hosted games stay unavailable until the files are in place: start CALDAVAR again or type msync");
            println!();
            false
        }
    }
}

pub fn start_sync(config: Config) {
    let launcher = launcher();
    if launcher.syncing.swap(true, Ordering::SeqCst) {
        warn!("the match server files are already being downloaded");
        return;
    }
    std::thread::spawn(move || {
        if let Err(error) = synchronise(&config) {
            warn!("downloading the match server files failed: {error:#}");
        }
        launcher.syncing.store(false, Ordering::SeqCst);
    });
}

fn host_credentials(state: &AppState) -> anyhow::Result<HostCredentials> {
    let path = data_directory(&state.config).join("match_server_host.json");
    let saved: Option<HostCredentials> = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str(&text).ok());
    let mut store = state.accounts();
    if let Some(saved) = saved {
        if store.by_name(&saved.login).is_some() {
            return Ok(saved);
        }
    }
    let credentials = HostCredentials { login: HOST_LOGIN.into(), password: random_hex(16) };
    if store.by_name(&credentials.login).is_some() {
        store.set_password(&credentials.login, &credentials.password)?;
    } else {
        store.create(&credentials.login, &credentials.password, AccountType::ServerHost)?;
    }
    std::fs::create_dir_all(data_directory(&state.config))?;
    std::fs::write(&path, serde_json::to_string_pretty(&credentials)?)?;
    Ok(credentials)
}

fn manager_arguments(config: &Config, credentials: &HostCredentials) -> Vec<String> {
    let instances = u32::from(config.match_server_instances.max(1));
    let processors = std::thread::available_parallelism().map(usize::from).unwrap_or(1);
    let settings = [
        ("man_masterLogin", format!("{}:", credentials.login)),
        ("man_masterPassword", credentials.password.clone()),
        ("man_numSlaveAccounts", instances.to_string()),
        ("man_startServerPort", BASE_GAME_PORT.to_string()),
        ("man_endServerPort", (BASE_GAME_PORT + instances - 1).to_string()),
        ("man_voiceProxyStartPort", BASE_VOICE_PORT.to_string()),
        ("man_voiceProxyEndPort", (BASE_VOICE_PORT + instances - 1).to_string()),
        ("man_maxServers", processors.to_string()),
        ("man_idleTarget", instances.min(1).to_string()),
        ("man_enableProxy", "false".into()),
        ("man_broadcastSlaves", "true".into()),
        ("man_autoServersPerCPU", "1".into()),
        ("man_allowCPUs", (0..processors).map(|cpu| cpu.to_string()).collect::<Vec<_>>().join(",")),
        ("man_reauthFrequency", "30000".into()),
        ("man_uploadToS3OnDemand", "1".into()),
        ("man_uploadToCDNOnDemand", "0".into()),
        ("svr_name", format!("{} 0 0", config.match_server_name)),
        ("svr_location", config.match_server_location.to_uppercase()),
        ("svr_ip", "127.0.0.1".into()),
        ("host_affinity", "-1".into()),
        ("upd_checkForUpdates", "false".into()),
        ("svr_port", PING_PORT.to_string()),
    ];
    let execute = settings.iter().map(|(key, value)| format!("Set {key} {value}")).collect::<Vec<_>>().join(";");
    vec![
        "-manager".into(),
        "-noconfig".into(),
        "-execute".into(),
        format!("\"{execute}\""),
        "-masterserver".into(),
        format!("127.0.0.1:{}", config.http_port),
        "-mod".into(),
        "base;game;server".into(),
    ]
}

#[cfg(windows)]
fn kill_strays(config: &Config) {
    let folder = directory(config).to_string_lossy().to_lowercase();
    let script = format!(
        "Get-Process hon_x64 -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -and $_.Path.ToLower().StartsWith('{}') }} | Stop-Process -Force",
        folder.replace('\'', "''")
    );
    let _ = Command::new("powershell").args(["-NoProfile", "-Command", &script]).status();
}

#[cfg(not(windows))]
fn kill_strays(_config: &Config) {}

fn spawn_manager(state: &AppState) -> anyhow::Result<Child> {
    let config = &state.config;
    let executable = executable(config);
    if !executable.exists() {
        bail!("{} is missing: run msync first", executable.display());
    }
    if cfg!(windows) && !executable.to_string_lossy().chars().any(char::is_whitespace) {
        bail!("the match server folder must contain a space (for example C:\\HoN Match Server), or the servers start as game clients");
    }
    let credentials = host_credentials(state)?;
    kill_strays(config);
    let mut command = Command::new(&executable);
    command.current_dir(directory(config));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.raw_arg(manager_arguments(config, &credentials).join(" "));
    }
    #[cfg(not(windows))]
    command.args(manager_arguments(config, &credentials));
    let child = command.spawn().with_context(|| format!("starting {}", executable.display()))?;
    info!("match server manager started (pid {}) from {}", child.id(), directory(config).display());
    Ok(child)
}

pub fn start(state: Arc<AppState>) {
    let launcher = launcher();
    if launcher.wanted.swap(true, Ordering::SeqCst) {
        warn!("the match server manager is already running");
        return;
    }
    launcher.windows_shown.store(state.config.match_server_show_windows, Ordering::SeqCst);
    std::thread::spawn(move || {
        while launcher.wanted.load(Ordering::SeqCst) {
            match spawn_manager(&state) {
                Ok(child) => {
                    *launcher.child.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(child);
                    loop {
                        std::thread::sleep(Duration::from_millis(500));
                        let mut slot = launcher.child.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        let Some(child) = slot.as_mut() else { break };
                        if let Ok(Some(status)) = child.try_wait() {
                            *slot = None;
                            if launcher.wanted.load(Ordering::SeqCst) {
                                warn!("match server manager exited ({status}); restarting in {} s", RESTART_DELAY.as_secs());
                            }
                            break;
                        }
                        let root = child.id();
                        drop(slot);
                        if !launcher.windows_shown.load(Ordering::SeqCst) {
                            let mut hidden = launcher.hidden_windows.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                            desktop::hide_tree(root, &mut hidden);
                        }
                    }
                }
                Err(error) => {
                    warn!("could not start the match server manager: {error:#}");
                    launcher.wanted.store(false, Ordering::SeqCst);
                    break;
                }
            }
            if launcher.wanted.load(Ordering::SeqCst) {
                std::thread::sleep(RESTART_DELAY);
            }
        }
    });
}

pub fn stop(config: &Config) {
    let launcher = launcher();
    launcher.wanted.store(false, Ordering::SeqCst);
    if let Some(mut child) = launcher.child.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    kill_strays(config);
    info!("match server manager stopped");
}

pub fn kill_children_on_exit() -> bool {
    desktop::kill_children_on_exit()
}

pub fn set_windows_shown(shown: bool) {
    let launcher = launcher();
    launcher.windows_shown.store(shown, Ordering::SeqCst);
    let root = launcher.child.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().map(Child::id);
    let mut hidden = launcher.hidden_windows.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match root {
        Some(root) if shown => desktop::show_tree(root, &mut hidden),
        Some(root) => desktop::hide_tree(root, &mut hidden),
        None => hidden.clear(),
    }
    info!("match server windows {}", if shown { "shown" } else { "hidden" });
}

pub fn status(config: &Config) -> String {
    let launcher = launcher();
    let running = launcher
        .child
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|child| format!("running (pid {})", child.id()))
        .unwrap_or_else(|| "stopped".into());
    let installed = if executable(config).exists() { "installed" } else { "not downloaded (run msync)" };
    let syncing = if launcher.syncing.load(Ordering::SeqCst) { ", downloading files" } else { "" };
    format!("match server: {running}, files {installed}{syncing}, folder {}", directory(config).display())
}

pub fn autostart(state: &Arc<AppState>) {
    if state.config.match_server_autostart && executable(&state.config).exists() {
        start(state.clone());
    }
}
