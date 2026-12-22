//! Starting programs and ending what the app started when it quits. Closing
//! a terminal ends its session on a background thread, which a quitting app
//! does not wait for.

#[cfg(unix)]
use std::process::Command;
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::{Duration, Instant};

pub use ideae_core::procs::{command, spawn_tied, which};

/// What ideae-core asks of the app: the job its children go in on Windows.
pub fn tie_children() {
    #[cfg(windows)]
    let _ = ideae_core::procs::TIE.set(win::tie);
}

/// Runs `job` on a thread of its own and gives what it returns. For what
/// waits long on something else (a language server, the network, a test
/// run): the background pool has a thread per core, and a few of those
/// waiting would hold up every save, search and refresh behind them.
pub fn on_thread<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> impl std::future::Future<Output = T> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(job());
    });
    async move { rx.recv().await.expect("the job's thread ended without a result") }
}


/// glibc's malloc gives each thread that allocates an arena of its own, up
/// to eight per core: 32 pool threads hold over a hundred MB of freed
/// memory that is never given back. Two arenas are plenty for a UI. Call
/// first in `main`, before any thread starts. MALLOC_ARENA_MAX set by the
/// user wins: glibc read it already.
pub fn tune_malloc() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
        // SAFETY: mallopt only sets a parameter of the allocator.
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, 2);
        }
    }
}

/// When a key was last pressed, in milliseconds since the process began.
static LAST_INPUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static BEGAN: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);

pub fn input_now() {
    LAST_INPUT.store(BEGAN.elapsed().as_millis() as u64, std::sync::atomic::Ordering::Relaxed);
}

/// No key pressed for `long`.
pub fn quiet_for(long: std::time::Duration) -> bool {
    BEGAN.elapsed().as_millis() as u64 >= LAST_INPUT.load(std::sync::atomic::Ordering::Relaxed) + long.as_millis() as u64
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static TRIM_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Something large went (a task paused, a tab closed, servers asleep): the
/// memory malloc keeps of it is given back the next time the window is
/// left or two minutes pass ([`trim_memory`]). Not now: a trim holds the arena the UI thread
/// allocates from while it walks it, which would hold up a frame.
pub fn trim_memory_later() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    TRIM_WANTED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// The window was left, or minutes passed: what malloc holds free goes back to the system,
/// otherwise kept for the next allocation however long that waits. On a
/// thread of its own, when something large went since the last time.
pub fn trim_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        use std::sync::atomic::Ordering;
        if !TRIM_WANTED.swap(false, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(|| {
            // What was let go of is dropped at the end of the frame, or later on its own thread.
            std::thread::sleep(std::time::Duration::from_secs(2));
            // SAFETY: malloc_trim only releases free pages of the heap.
            unsafe {
                libc::malloc_trim(0);
            }
        });
    }
}

/// Started from the Dock or a launcher, the app has the session's bare
/// environment: none of what the user's shell profile sets (PATH with go,
/// cargo and node in it, JAVA_HOME, ANDROID_HOME), so language servers and
/// the builds they run are not found or fail. This takes those variables
/// from a login shell. Variables the app already has stay; PATH gets the
/// shell's directories first. Call before any thread starts.
#[cfg(unix)]
pub fn adopt_shell_env() {
    // Started from a terminal: the environment is the shell's already.
    if std::env::var_os("TERM").is_some() || std::env::var_os("IDEAE_NO_SHELL_ENV").is_some() {
        return;
    }
    let Some(shell) = std::env::var_os("SHELL").filter(|s| !s.is_empty()) else { return };
    let kept = crate::state::state_dir().join("shell-env");
    let key = shell_files_key(&shell);
    // What the shell said the last time, while none of its profiles changed:
    // taken at once rather than waited for, the shell asked again behind it
    // for the next start (a profile that reads the time or the network).
    let cached = std::fs::read(&kept).ok().and_then(|sealed| crate::secrets::open_bytes(SHELL_SEALED, &sealed)).and_then(|bytes| {
        let at = bytes.iter().position(|b| *b == b'\n')?;
        (bytes[..at] == *key.as_bytes()).then(|| bytes[at + 1..].to_vec())
    });
    let out = match cached {
        Some(out) => {
            apply_shell_env(&out);
            let shell = shell.clone();
            std::thread::spawn(move || {
                if let Some(out) = ask_shell(&shell, Duration::from_secs(30)) {
                    keep_shell_env(&kept, &key, &out);
                }
            });
            return;
        }
        // A profile that waits for input or the network must not hold the window.
        None => ask_shell(&shell, Duration::from_secs(5)),
    };
    let Some(out) = out else { return };
    apply_shell_env(&out);
    keep_shell_env(&kept, &key, &out);
}

#[cfg(unix)]
const SHELL_MARK: &str = "__ideae_env__";
#[cfg(unix)]
const SHELL_SEALED: &str = "shell-env v1";

/// What a login shell's environment is, its `env -0` between two marks.
#[cfg(unix)]
fn ask_shell(shell: &std::ffi::OsStr, wait: Duration) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", &format!("printf {SHELL_MARK}; env -0; printf {SHELL_MARK}")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        let _ = tx.send(out);
    });
    let out = rx.recv_timeout(wait);
    let _ = child.kill();
    let _ = child.wait();
    out.ok().filter(|out| String::from_utf8_lossy(out).matches(SHELL_MARK).count() >= 2)
}

#[cfg(unix)]
fn apply_shell_env(out: &[u8]) {
    for (name, value) in shell_env_changes(&String::from_utf8_lossy(out), SHELL_MARK, |name| std::env::var(name).ok()) {
        // SAFETY: main calls this before it starts any thread; the reader has ended.
        unsafe { std::env::set_var(name, value) };
    }
}

/// Kept for the user alone and sealed for this machine, as agents' keys are
/// ([`crate::secrets`]): a profile may export tokens.
#[cfg(unix)]
fn keep_shell_env(path: &Path, key: &str, out: &[u8]) {
    let Some(sealed) = crate::secrets::seal_bytes(SHELL_SEALED, &[key.as_bytes(), b"\n", out].concat()) else { return };
    let _ = ideae_core::fsx::write_atomic_as(path, &sealed, ideae_core::fsx::Mode::Private);
}

/// The shell and the times of the files a login shell reads: when one
/// changes, what was kept of it is not taken.
#[cfg(unix)]
fn shell_files_key(shell: &std::ffi::OsStr) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let zdot = std::env::var_os("ZDOTDIR").map(PathBuf::from).unwrap_or_else(|| home.clone());
    let mut files: Vec<PathBuf> = [".profile", ".bash_profile", ".bash_login", ".bashrc", ".config/fish/config.fish", ".config/fish/conf.d"].iter().map(|f| home.join(f)).collect();
    files.extend([".zshenv", ".zprofile", ".zshrc", ".zlogin"].iter().map(|f| zdot.join(f)));
    files.extend(["/etc/profile", "/etc/profile.d", "/etc/environment", "/etc/bash.bashrc", "/etc/zsh/zshenv", "/etc/zsh/zprofile", "/etc/zsh/zshrc", "/etc/zshenv", "/etc/zprofile", "/etc/zshrc"].iter().map(PathBuf::from));
    // A profile can start an ssh-agent and name its socket: it lasts until the machine stops.
    #[cfg(target_os = "linux")]
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
    #[cfg(not(target_os = "linux"))]
    let boot = Command::new("sysctl").args(["-n", "kern.boottime"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut key = format!("1 {} {}", boot.trim(), shell.to_string_lossy());
    for file in files {
        if let Ok(meta) = std::fs::metadata(&file) {
            let at = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            key.push_str(&format!(" {}:{at}:{}", file.display(), meta.len()));
        }
    }
    key.replace('\n', " ")
}

#[cfg(not(unix))]
pub fn adopt_shell_env() {}

/// The variables to set from `env -0` output between two marks: those
/// missing here, and PATH with the shell's directories ahead of ours.
#[cfg(unix)]
fn shell_env_changes(out: &str, mark: &str, current: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let mut parts = out.split(mark);
    let (Some(_), Some(env), Some(_)) = (parts.next(), parts.next(), parts.next()) else { return vec![] };
    env.split('\0')
        .filter_map(|entry| entry.split_once('='))
        .filter(|(name, _)| !matches!(*name, "_" | "PWD" | "OLDPWD" | "SHLVL" | "TERM"))
        .filter_map(|(name, value)| match current(name) {
            None => Some((name.to_string(), value.to_string())),
            Some(ours) if name == "PATH" => {
                let mut dirs: Vec<&str> = value.split(':').filter(|d| !d.is_empty()).collect();
                for dir in ours.split(':').filter(|d| !d.is_empty()) {
                    if !dirs.contains(&dir) {
                        dirs.push(dir);
                    }
                }
                let path = dirs.join(":");
                (path != ours).then(|| (name.to_string(), path))
            }
            Some(_) => None,
        })
        .collect()
}

#[cfg(all(test, unix))]
#[path = "procs/tests/shell_env.rs"]
mod shell_env_tests;

/// Whether a process with this id runs.
pub fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    return running(pid as i32);
    #[cfg(windows)]
    return win::alive(pid);
}

#[cfg(windows)]
mod win {
    use std::sync::OnceLock;

    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, STILL_ACTIVE},
        System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
            },
            Diagnostics::Debug::ReadProcessMemory,
            Threading::{
                GetExitCodeProcess, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
            },
        },
    };

    struct Job(HANDLE);
    // SAFETY: a job handle may be used from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    /// One job for the app's whole life; its handle closes only when the
    /// process ends, and then everything in it is killed.
    fn job() -> Option<&'static Job> {
        static JOB: OnceLock<Option<Job>> = OnceLock::new();
        JOB.get_or_init(|| {
            // SAFETY: null attributes and name create an anonymous job; the
            // limits are plain data of the size given.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    std::ptr::from_ref(&limits).cast(),
                    std::mem::size_of_val(&limits) as u32,
                );
                Some(Job(handle))
            }
        })
        .as_ref()
    }

    pub fn tie(child: &std::process::Child) {
        use std::os::windows::io::AsRawHandle as _;
        if let Some(job) = job() {
            // SAFETY: both handles are open.
            unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) };
        }
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(process: HANDLE, class: u32, info: *mut core::ffi::c_void, size: u32, written: *mut u32) -> i32;
    }

    /// The environment as the process was started with it, as UTF-8 with
    /// NULs between the variables. Windows keeps it in the process's own
    /// memory: the PEB points at the process parameters, and those at the
    /// block and its size (the offsets are those of 64-bit Windows).
    #[cfg(target_pointer_width = "64")]
    pub fn environ(pid: u32) -> Option<Vec<u8>> {
        const PARAMETERS_IN_PEB: usize = 0x20;
        const ENVIRONMENT_IN_PARAMETERS: usize = 0x80;
        const ENVIRONMENT_SIZE_IN_PARAMETERS: usize = 0x3f0;
        const MOST: usize = 1 << 20;
        // SAFETY: the handle is checked and closed here; every read is into
        // a buffer of the size asked for, and checked.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
            if handle.is_null() {
                return None;
            }
            let read = |address: usize, into: *mut core::ffi::c_void, size: usize| {
                let mut got = 0usize;
                ReadProcessMemory(handle, address as *const _, into, size, &mut got) != 0 && got == size
            };
            let pointer = |address: usize| {
                let mut value = 0usize;
                read(address, (&raw mut value).cast(), std::mem::size_of::<usize>()).then_some(value)
            };
            let block = (|| {
                // PROCESS_BASIC_INFORMATION: the PEB's address is its second field.
                let mut basic = [0usize; 6];
                if NtQueryInformationProcess(handle, 0, basic.as_mut_ptr().cast(), std::mem::size_of_val(&basic) as u32, std::ptr::null_mut()) != 0 {
                    return None;
                }
                let parameters = pointer(basic[1] + PARAMETERS_IN_PEB)?;
                let environment = pointer(parameters + ENVIRONMENT_IN_PARAMETERS)?;
                let size = pointer(parameters + ENVIRONMENT_SIZE_IN_PARAMETERS)?.min(MOST) & !1;
                let mut wide = vec![0u16; size / 2];
                read(environment, wide.as_mut_ptr().cast(), size).then_some(wide)
            })();
            CloseHandle(handle);
            Some(String::from_utf16_lossy(&block?).into_bytes())
        }
    }

    #[cfg(not(target_pointer_width = "64"))]
    pub fn environ(_: u32) -> Option<Vec<u8>> {
        None
    }

    pub fn alive(pid: u32) -> bool {
        // SAFETY: the handle is checked and closed here.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code) != 0;
            CloseHandle(handle);
            ok && code == STILL_ACTIVE as u32
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
use ideae_core::procs::{all_pids as pids, running};

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn ppid(pid: i32) -> Option<i32> {
    ideae_core::procs::stat(pid).map(|s| s.ppid)
}

/// Every process that runs (no zombies), with its parent and name.
#[cfg(target_os = "macos")]
pub fn running_with_parents() -> Vec<(i32, i32, String)> {
    pids()
        .into_iter()
        .filter_map(|pid| {
            let stat = ideae_core::procs::stat(pid).filter(|s| !s.zombie())?;
            Some((pid, stat.ppid, name(pid as u32).unwrap_or(stat.name)))
        })
        .collect()
}

/// Whether a process has a shell of its own that runs: an agent's command
/// in the background (Claude Code runs each in a shell it starts), which
/// would end with it. Its servers (MCP) are no shells. Not known: yes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn runs_a_shell(pid: u32) -> bool {
    const SHELLS: &[&str] = &["sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "nu"];
    let pid = pid as i32;
    pids().into_iter().filter(|&p| ppid(p) == Some(pid) && running(p)).any(|p| name(p as u32).is_some_and(|n| SHELLS.contains(&n.as_str())))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn runs_a_shell(_: u32) -> bool {
    true
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use ideae_core::procs::name;
pub use ideae_core::procs::table::clock;
#[cfg(unix)]
use ideae_core::procs::table::started;

#[cfg(unix)]
pub fn sid(pid: i32) -> i32 {
    // SAFETY: getsid only reads the process table.
    unsafe { libc::getsid(pid) }
}

/// Every session led by a child of this process (the terminals' shells):
/// the shell, the agent, and whatever they started, nohup included. On
/// Windows each terminal's tree is in a job that dies with the app.
#[cfg(not(unix))]
pub fn end_child_sessions() {}

/// A process running `ideae --daemon`.
#[cfg(target_os = "linux")]
fn is_daemon(pid: i32) -> bool {
    std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.split(|&b| b == 0).any(|arg| arg == b"--daemon"))
}

/// The window knows its daemon's pid from the socket.
#[cfg(target_os = "macos")]
fn is_daemon(pid: i32) -> bool {
    crate::daemon::client::get().and_then(|d| d.pid()) == Some(pid)
}

#[cfg(unix)]
pub fn end_child_sessions() {
    // A test's quit is not the app's: the sessions under the test binary are other tests' (sysmon's shell).
    if cfg!(test) {
        return;
    }
    let me = std::process::id() as i32;
    // The daemon leads a session too, and its terminals outlive the window
    // by design; it ends them itself when told to.
    let daemon = |p: i32| {
        is_daemon(p)
    };
    let leaders: Vec<i32> =
        pids().into_iter().filter(|&p| ppid(p) == Some(me) && sid(p) == p && !daemon(p)).collect();
    if leaders.is_empty() {
        return;
    }
    let members = || -> Vec<i32> {
        pids().into_iter().filter(|&p| leaders.contains(&sid(p)) && running(p)).collect()
    };
    for (signal, grace) in [(libc::SIGHUP, 300), (libc::SIGTERM, 300), (libc::SIGKILL, 0)] {
        let alive = members();
        if alive.is_empty() {
            return;
        }
        for pid in alive {
            // SAFETY: kill only sends a signal.
            unsafe { libc::kill(pid, signal) };
        }
        let deadline = Instant::now() + Duration::from_millis(grace);
        while Instant::now() < deadline && !members().is_empty() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// A process's environment, NUL-separated.
#[cfg(windows)]
pub fn environ(pid: i32) -> Option<Vec<u8>> {
    win::environ(pid as u32)
}

/// A process's environment, NUL-separated.
#[cfg(target_os = "linux")]
pub fn environ(pid: i32) -> Option<Vec<u8>> {
    std::fs::read(format!("/proc/{pid}/environ")).ok()
}

/// From KERN_PROCARGS2: argc, the executable's path, NUL padding, the
/// arguments, then the environment. For the system's own programs
/// (/bin/zsh, /bin/sleep) macOS leaves the environment out: empty then.
#[cfg(target_os = "macos")]
pub fn environ(pid: i32) -> Option<Vec<u8>> {
    let mut size: libc::size_t = 0;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: a null buffer asks for the size; the second call fills one of it.
    unsafe {
        if libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
    }
    let mut buf = vec![0u8; size];
    // SAFETY: as above, with the buffer `size` long.
    unsafe {
        if libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
    }
    buf.truncate(size);
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?) as usize;
    let mut at = 4 + buf[4..].iter().position(|&b| b == 0)?;
    while buf.get(at) == Some(&0) {
        at += 1;
    }
    for _ in 0..argc {
        at += buf.get(at..)?.iter().position(|&b| b == 0)? + 1;
    }
    let env = &buf[at.min(buf.len())..];
    let end = env.windows(2).position(|w| w == [0, 0]).map_or(env.len(), |i| i + 1);
    Some(env[..end].to_vec())
}

/// Every process started for a task: with this app's `socket` and, if
/// given, the task's root in its environment, wherever it went (a session
/// of its own included). Another ideae started from a task's terminal
/// inherits the same, so the trees of ideae processes are left out.
///
/// Not every process shows its environment: macOS keeps back that of its
/// own programs (zsh, sleep), and root's (a terminal's `login`) cannot be
/// read. Such a process goes by its family: what it started, else what
/// started it, nearest first.
#[cfg(unix)]
pub fn task_processes(task: Option<&str>, socket: &str) -> Vec<i32> {
    use std::collections::HashMap;
    let me = std::process::id() as i32;
    let daemon = crate::daemon::client::get().and_then(|d| d.pid()).map(|p| p as i32);
    let sock = format!("{}={socket}", crate::agent::SOCK_ENV);
    let task = task.map(|t| format!("{}={t}", crate::agent::TASK_ENV));

    let running: Vec<i32> = pids().into_iter().filter(|&p| running(p)).collect();
    let parents: HashMap<i32, i32> = running.iter().filter_map(|&p| Some((p, ppid(p)?))).collect();
    // Whether its environment names the task; None when it shows none.
    let mut shown: HashMap<i32, Option<bool>> = HashMap::new();
    let mut own = |pid: i32| {
        *shown.entry(pid).or_insert_with(|| {
            let env = environ(pid).filter(|env| !env.is_empty())?;
            let vars: Vec<&[u8]> = env.split(|&b| b == 0).collect();
            Some(vars.contains(&sock.as_bytes()) && task.as_ref().is_none_or(|t| vars.contains(&t.as_bytes())))
        })
    };
    // Hidden, a process is the task's when its nearest ancestor that shows
    // its environment is: never by what it started, nor by its siblings. The
    // user's systemd hides its environment, and every orphan of the session
    // is its child: judged by them, it was taken for the task's and ended,
    // and the whole session with it.
    let mut tagged = |pid: i32| {
        let mut at = pid;
        for _ in 0..64 {
            match own(at) {
                Some(tagged) => return tagged,
                None => match parents.get(&at) {
                    Some(&parent) if parent > 1 && parent != me && Some(parent) != daemon => at = parent,
                    _ => return false,
                },
            }
        }
        false
    };
    let ideae = |pid: i32| name(pid as u32).is_some_and(|n| n.starts_with("ideae"));
    let in_other_app = |pid: i32| {
        let mut at = Some(pid);
        for _ in 0..64 {
            match at {
                Some(p) if p == me || Some(p) == daemon || p <= 1 => return false,
                Some(p) if ideae(p) => return true,
                Some(p) => at = parents.get(&p).copied(),
                None => return false,
            }
        }
        false
    };
    running.iter().copied().filter(|&p| p != me && Some(p) != daemon && !protected(p) && tagged(p) && !in_other_app(p)).collect()
}

/// What no task's ending may signal, whatever is found: init, the user's
/// service manager and session, and this process with its ancestors.
#[cfg(unix)]
fn protected(pid: i32) -> bool {
    if pid <= 1 {
        return true;
    }
    let mut at = Some(std::process::id() as i32);
    for _ in 0..64 {
        match at {
            Some(p) if p == pid => return true,
            Some(p) if p > 1 => at = ppid(p),
            _ => break,
        }
    }
    name(pid as u32).is_some_and(|n| matches!(n.as_str(), "systemd" | "init" | "gnome-session-binary" | "gnome-shell" | "dbus-daemon" | "dbus-broker" | "Xwayland" | "launchd" | "loginwindow"))
}

#[cfg(not(unix))]
pub fn task_processes(_: Option<&str>, _: &str) -> Vec<i32> {
    Vec::new()
}

/// Of `all`, what ran at `since` and what that started: into `strays` too.
#[cfg(unix)]
fn old_or_theirs(all: &mut Vec<i32>, strays: &mut std::collections::HashSet<i32>, since: u64) {
    // By turns: a child may come before its parent.
    loop {
        let found: Vec<i32> = all.iter().copied().filter(|p| !strays.contains(p) && (started(*p).is_none_or(|at| at <= since) || ppid(*p).is_some_and(|parent| strays.contains(&parent)))).collect();
        if found.is_empty() {
            break;
        }
        strays.extend(found);
    }
    all.retain(|p| strays.contains(p));
}

/// [`task_processes`] of the agents that ran at `since`: looked for while
/// they still do, so what they start meanwhile is known as theirs.
pub fn task_processes_since(task: Option<&str>, socket: &str, since: u64) -> Vec<i32> {
    #[allow(unused_mut)]
    let mut all = task_processes(task, socket);
    #[cfg(unix)]
    old_or_theirs(&mut all, &mut Default::default(), since);
    #[cfg(not(unix))]
    let _ = since;
    all
}

/// Ends what a task started that left its terminals' sessions, such as a
/// shell an agent runs in the background with a session of its own.
/// `seen` is what [`task_processes`] found before the task's terminals
/// were ended: once its parent is gone, a process that shows no
/// environment is nobody's any more, so it holds strays alone
/// ([`old_or_theirs`]). What started after `since` ([`clock`]) is no
/// stray, unless one of them started it: a task paused may have a new
/// agent while this still looks.
#[cfg(unix)]
pub fn end_task_strays(task: Option<&str>, socket: &str, seen: Vec<i32>, since: u64) {
    let mut strays: std::collections::HashSet<i32> = seen.iter().copied().collect();
    // Not root's `login`, which ends with its terminal.
    let ours = |pid: &i32| !protected(*pid) && running(*pid) && unsafe { libc::kill(*pid, 0) } == 0;
    let mut alive = || {
        let mut all = task_processes(task, socket);
        all.extend(&seen);
        all.sort();
        all.dedup();
        all.retain(ours);
        old_or_theirs(&mut all, &mut strays, since);
        all
    };
    for (signal, grace) in [(libc::SIGTERM, 500), (libc::SIGKILL, 0)] {
        let alive_now = alive();
        if alive_now.is_empty() {
            return;
        }
        for pid in alive_now {
            // SAFETY: kill only sends a signal.
            unsafe { libc::kill(pid, signal) };
        }
        let deadline = Instant::now() + Duration::from_millis(grace);
        while Instant::now() < deadline && !alive().is_empty() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// On Windows a terminal's tree is in a job that dies with it.
#[cfg(not(unix))]
pub fn end_task_strays(_: Option<&str>, _: &str, _: Vec<i32>, _: u64) {}

/// Once everything is saved and ended at quit: what is left of the process
/// (the window's teardown, a driver's at exit) has a few seconds, then the
/// process ends anyway. A process that waited for good there kept its link
/// to the agents' daemon and their output, with no window.
pub fn end_if_stuck() {
    const GRACE: std::time::Duration = std::time::Duration::from_secs(5);
    if cfg!(test) {
        return;
    }
    let _ = std::thread::Builder::new().name("end-if-stuck".into()).spawn(|| {
        std::thread::sleep(GRACE);
        eprintln!("ideae: still not ended {}s after quitting, ending it", GRACE.as_secs());
        // No exit handlers: one of them may be what waits.
        #[cfg(unix)]
        // SAFETY: _exit ends the process at once; nothing of it runs after.
        unsafe {
            libc::_exit(0)
        };
        #[cfg(not(unix))]
        std::process::exit(0);
    });
}

#[cfg_attr(not(unix), allow(dead_code))]
static QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The end of a pipe the handler writes to, for [`quit_signalled`] to wake on.
#[cfg(unix)]
static QUIT_PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

#[cfg(unix)]
extern "C" fn on_quit_signal(_: libc::c_int) {
    QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
    let fd = QUIT_PIPE.load(std::sync::atomic::Ordering::Relaxed);
    if fd >= 0 {
        // SAFETY: write is async-signal-safe; a full pipe has the news already.
        unsafe { libc::write(fd, [1u8].as_ptr().cast(), 1) };
    }
}

/// SIGTERM, SIGHUP and SIGINT ask the app to quit instead of killing it,
/// so it saves and ends its terminals' sessions first.
pub fn catch_quit_signals() {
    #[cfg(unix)]
    {
        let mut fds = [-1; 2];
        // SAFETY: pipe fills the two descriptors it is given.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } == 0 {
            for fd in fds {
                // SAFETY: fcntl on a descriptor just made.
                unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
            }
            // A handler never waits: signals that come after the reader stopped find the pipe full.
            // SAFETY: as above.
            unsafe { libc::fcntl(fds[1], libc::F_SETFL, libc::fcntl(fds[1], libc::F_GETFL) | libc::O_NONBLOCK) };
            QUIT_PIPE.store(fds[1], std::sync::atomic::Ordering::Relaxed);
            QUIT_READ.store(fds[0], std::sync::atomic::Ordering::Relaxed);
        }
        for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            // SAFETY: the handler only stores to an atomic and writes to a pipe.
            unsafe { libc::signal(signal, on_quit_signal as *const () as libc::sighandler_t) };
        }
    }
}

#[cfg(unix)]
static QUIT_READ: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

pub fn quit_requested() -> bool {
    QUIT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Done when a quit signal comes, waited for on a thread of its own rather
/// than asked every 200 ms for as long as the app runs. Never, where there
/// are no signals.
pub fn quit_signalled() -> impl std::future::Future<Output = ()> {
    let (tx, rx) = async_channel::bounded::<()>(1);
    // Never closed, whatever becomes of the thread: a closed channel would read as a quit.
    std::mem::forget(tx.clone());
    #[cfg(unix)]
    let fd = QUIT_READ.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(unix))]
    let fd = -1;
    if fd >= 0 {
        #[cfg(unix)]
        let _ = std::thread::Builder::new().name("quit-signal".into()).spawn(move || {
            let mut byte = 0u8;
            loop {
                if quit_requested() {
                    let _ = tx.send_blocking(());
                    return;
                }
                // SAFETY: reads one byte into a local.
                let n = unsafe { libc::read(fd, (&raw mut byte).cast(), 1) };
                if n == 0 || (n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted) {
                    return;
                }
            }
        });
    }
    #[cfg(not(unix))]
    drop(tx);
    async move {
        let _ = rx.recv().await;
    }
}

#[cfg(all(test, unix))]
#[path = "procs/tests/stray.rs"]
mod stray_tests;
