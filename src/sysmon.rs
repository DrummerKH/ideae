//! System load and what the app and everything it started cost: a small
//! readout in the title bar, the process tree in its tooltip.
//!
//! CPU is a share of the whole machine (all cores = 100%), for processes as
//! for the system, so the numbers add up. Memory is what a process holds in
//! RAM: on Linux PSS where readable (shared pages are split between the
//! processes that map them), on macOS the resident size, on Windows the
//! working set.
//!
//! Sampled only while the readout is shown in a window in use. On Linux PSS
//! is read at most every 30 s, or each sample while the tooltip is open:
//! smaps_rollup walks a process's page tables under its mmap lock, which a
//! language server or Chrome of gigabytes feels. In between, a process's
//! PSS follows its resident size, which comes with the process list, by the
//! share of it PSS was.

use std::{collections::HashMap, rc::Rc, time::{Duration, Instant}};

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Editor,
    Daemon,
    Agent,
    /// What an agent started that analyzes code: Claude Code's LSP plugins.
    AgentLanguageServer,
    Terminal,
    LanguageServer,
    Browser,
    Other,
}

/// A Chrome, by its program's name as each system has it: `chromium`,
/// `chrome.exe`, `Google Chrome`, `Microsoft Edge`, `msedge`, `Brave Browser`.
fn is_browser(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("chrom") || name.contains("edge") || name.contains("brave")
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Editor => "editor",
            Kind::Daemon => "daemon",
            Kind::Agent => "agents",
            Kind::AgentLanguageServer => "agents' language servers",
            Kind::Terminal => "terminals",
            Kind::LanguageServer => "language servers",
            Kind::Browser => "browser",
            Kind::Other => "other",
        }
    }
}

#[derive(Clone)]
pub struct Proc {
    pub pid: i32,
    pub depth: usize,
    pub name: String,
    /// The task a terminal session belongs to (its worktree's path), on the
    /// session's first row.
    pub task: Option<String>,
    /// The task it runs for, on every row of the session.
    pub owner: Option<String>,
    pub kind: Kind,
    /// The app's child this process descends from (itself for those).
    top: i32,
    pub cpu: f32,
    pub mem: u64,
}

impl Kind {
    /// Its name in a list, agents with how many tasks run them.
    pub fn counted(self, n: usize) -> String {
        if self == Kind::Agent { format!("{} ({n})", self.label()) } else { self.label().to_string() }
    }
}

impl Snapshot {
    /// The machine's load and the app's, a line each.
    pub fn summary(&self) -> [String; 4] {
        let mem_pct = if self.mem_total > 0 { 100. * self.mem_used as f32 / self.mem_total as f32 } else { 0. };
        [
            format!("CPU {:.0}% of {} cores", self.cpu, self.cores),
            format!("RAM {} of {} ({mem_pct:.0}%)", bytes(self.mem_used), bytes(self.mem_total)),
            format!("ideae with everything it started: {} · {:.1}% CPU", bytes(self.app_mem), self.app_cpu),
            format!("ideae itself (window, daemon, its language servers, browser): {}", bytes(self.own_mem)),
        ]
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub cpu: f32,
    /// What the process may use, read once (cgroup files on Linux).
    pub cores: usize,
    pub mem_used: u64,
    pub mem_total: u64,
    /// The app's tree, parents before children.
    pub procs: Vec<Proc>,
    pub by_kind: Vec<(Kind, usize, f32, u64)>,
    /// Per task: its terminals, agent and what they started.
    pub by_task: Vec<(String, f32, u64)>,
    pub app_cpu: f32,
    pub app_mem: u64,
    /// The app itself: the window, its daemon, its language servers, Chrome.
    pub own_mem: u64,
}

struct Raw {
    ppid: i32,
    /// The session it is in; its own pid for a terminal's shell. Windows
    /// has no sessions: there a terminal's shell gets its own pid here.
    sid: i32,
    name: String,
    /// CPU time so far, which Linux has with the process list; elsewhere
    /// `os::usage` asks for it.
    #[cfg(target_os = "linux")]
    ticks: u64,
    /// When it started, in ticks since boot: with the pid, which process
    /// this is.
    #[cfg(target_os = "linux")]
    start: u64,
    /// Resident size, in bytes.
    #[cfg(target_os = "linux")]
    rss: u64,
}

impl Raw {
    #[cfg(target_os = "linux")]
    fn start(&self) -> u64 {
        self.start
    }

    #[cfg(not(target_os = "linux"))]
    fn start(&self) -> u64 {
        0
    }
}

/// What a process's environment told: its task, whether it is in the
/// agent's tab, the app's socket.
type Env = (Option<String>, bool, Option<String>);

/// A process: its pid, start and name. The name changes at exec, which
/// can change the environment; the start does not.
type Key = (i32, u64, String);

fn key(pid: i32, raw: &Raw) -> Key {
    (pid, raw.start(), raw.name.clone())
}

#[cfg(target_os = "linux")]
const PSS_EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Sampler {
    cpu: Option<(u64, u64)>,
    ticks: HashMap<i32, u64>,
    at: Option<Instant>,
    /// Environments read: a process is asked once.
    envs: HashMap<Key, Option<Env>>,
    /// PSS as last read, the resident size then, and when.
    #[cfg(target_os = "linux")]
    pss: HashMap<(i32, u64), (u64, u64, Instant)>,
    /// The processes of the last sample.
    #[cfg(target_os = "linux")]
    known: HashMap<i32, Raw>,
}

#[cfg(target_os = "linux")]
mod os {
    use std::collections::HashMap;

    use super::Raw;

    fn sysconf(name: libc::c_int) -> u64 {
        // SAFETY: sysconf only reads a constant.
        (unsafe { libc::sysconf(name) }).max(1) as u64
    }

    pub fn ticks_per_sec() -> f32 {
        sysconf(libc::_SC_CLK_TCK) as f32
    }

    /// Cores, and CPU ticks so far: all of them and the idle ones.
    pub fn cpu() -> (f32, Option<(u64, u64)>) {
        let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
        let cores = stat.lines().filter(|l| l.starts_with("cpu") && !l.starts_with("cpu ")).count().max(1) as f32;
        let ticks = stat.lines().next().map(|line| {
            let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
            (v.iter().take(8).sum::<u64>(), v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0))
        });
        (cores, ticks)
    }

    /// RAM in all and in use.
    pub fn memory() -> (u64, u64) {
        let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let field = |name: &str| {
            meminfo
                .lines()
                .find(|l| l.starts_with(name))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
                .unwrap_or(0)
                * 1024
        };
        let total = field("MemTotal:");
        (total, total.saturating_sub(field("MemAvailable:")))
    }

    /// Every process. What `known` has of the last sample is kept, not read
    /// again, unless it is `ours` (whose time and memory are wanted), young
    /// (it may still setsid or exec), or its parent is gone (it has a new one).
    pub fn processes(mut known: HashMap<i32, Raw>, ours: &HashMap<i32, u64>) -> HashMap<i32, Raw> {
        const YOUNG_SECS: u64 = 10;
        let tck = sysconf(libc::_SC_CLK_TCK);
        let now = std::fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
            .map_or(u64::MAX, |secs| (secs * tck as f64) as u64);
        let pids: Vec<i32> = std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()))
            .collect();
        let alive: std::collections::HashSet<i32> = pids.iter().copied().collect();
        let page = sysconf(libc::_SC_PAGESIZE);
        let mut text = String::new();
        let mut all = HashMap::with_capacity(pids.len());
        for pid in pids {
            if let Some(raw) = known.remove(&pid) {
                let settled = now.saturating_sub(raw.start) >= YOUNG_SECS * tck;
                if !ours.contains_key(&pid) && settled && (raw.ppid == 0 || alive.contains(&raw.ppid)) {
                    all.insert(pid, raw);
                    continue;
                }
            }
            text.clear();
            let Ok(_) = std::fs::File::open(format!("/proc/{pid}/stat")).and_then(|mut f| std::io::Read::read_to_string(&mut f, &mut text)) else { continue };
            let Some(stat) = ideae_core::procs::table::parse_stat(&text).filter(|s| !s.zombie()) else { continue };
            all.insert(
                pid,
                Raw { ppid: stat.ppid, sid: stat.session, name: stat.name, ticks: stat.ticks, start: stat.start, rss: stat.rss_pages * page },
            );
        }
        all
    }

    /// CPU time so far and the resident size: what the process list has.
    pub fn usage(_: i32, raw: &Raw) -> (u64, u64) {
        (raw.ticks, raw.rss)
    }

    pub fn pss(pid: i32) -> Option<u64> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
        Some(text.lines().find(|l| l.starts_with("Pss:"))?.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::collections::HashMap;

    use super::Raw;

    /// Nanoseconds.
    pub fn ticks_per_sec() -> f32 {
        1e9
    }

    #[allow(deprecated)]
    fn host() -> libc::mach_port_t {
        // SAFETY: returns the port every process has.
        unsafe { libc::mach_host_self() }
    }

    pub fn cpu() -> (f32, Option<(u64, u64)>) {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
        let mut info: libc::host_cpu_load_info = unsafe { std::mem::zeroed() };
        let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
        // SAFETY: host_statistics writes at most `count` integers into `info`.
        let ok = unsafe { libc::host_statistics(host(), libc::HOST_CPU_LOAD_INFO, (&raw mut info).cast(), &mut count) } == 0;
        let ticks = ok.then(|| {
            let total = info.cpu_ticks.iter().map(|&t| u64::from(t)).sum();
            (total, u64::from(info.cpu_ticks[libc::CPU_STATE_IDLE as usize]))
        });
        (cores, ticks)
    }

    /// In use as Activity Monitor has it: app memory, wired and compressed.
    pub fn memory() -> (u64, u64) {
        let mut total = 0u64;
        let mut size = std::mem::size_of::<u64>();
        // SAFETY: sysctlbyname writes `size` bytes into `total`; the name ends in NUL.
        unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&raw mut total).cast(), &mut size, std::ptr::null_mut(), 0) };
        let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
        let mut count = libc::HOST_VM_INFO64_COUNT;
        // SAFETY: host_statistics64 writes at most `count` integers into `vm`.
        if unsafe { libc::host_statistics64(host(), libc::HOST_VM_INFO64, (&raw mut vm).cast(), &mut count) } != 0 {
            return (total, 0);
        }
        // SAFETY: sysconf only reads a constant.
        let page = (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).max(1) as u64;
        let pages = u64::from(vm.internal_page_count).saturating_sub(u64::from(vm.purgeable_count))
            + u64::from(vm.wire_count)
            + u64::from(vm.compressor_page_count);
        (total, pages * page)
    }

    pub fn processes(_me: i32) -> HashMap<i32, Raw> {
        let mut all = HashMap::new();
        for (pid, ppid, name) in crate::procs::running_with_parents() {
            all.insert(pid, Raw { ppid, sid: crate::procs::sid(pid), name });
        }
        all
    }

    /// CPU time so far and the resident size.
    #[allow(deprecated)]
    pub fn usage(pid: i32, _: &Raw) -> (u64, u64) {
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        // SAFETY: proc_pid_rusage fills the struct of the flavor asked for.
        if unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut info).cast()) } != 0 {
            return (0, 0);
        }
        // The times are in Mach ticks, which are not nanoseconds on Apple silicon.
        static TIMEBASE: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
        let (numer, denom) = *TIMEBASE.get_or_init(|| {
            let mut base = libc::mach_timebase_info { numer: 1, denom: 1 };
            // SAFETY: writes the two numbers.
            unsafe { libc::mach_timebase_info(&mut base) };
            (u64::from(base.numer.max(1)), u64::from(base.denom.max(1)))
        });
        let ticks = (info.ri_user_time + info.ri_system_time) as u128 * numer as u128 / denom as u128;
        (ticks as u64, info.ri_resident_size)
    }
}

#[cfg(windows)]
mod os {
    use std::collections::HashMap;

    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{GetProcessTimes, GetSystemTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };

    use super::Raw;

    /// File time: 100 nanoseconds.
    pub fn ticks_per_sec() -> f32 {
        1e7
    }

    fn ticks(time: &FILETIME) -> u64 {
        u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
    }

    pub fn cpu() -> (f32, Option<(u64, u64)>) {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        // SAFETY: the three times are written to.
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0;
        // The kernel's time has the idle time in it.
        (cores, ok.then(|| (ticks(&kernel) + ticks(&user), ticks(&idle))))
    }

    pub fn memory() -> (u64, u64) {
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: the struct says how long it is.
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
            return (0, 0);
        }
        (status.ullTotalPhys, status.ullTotalPhys.saturating_sub(status.ullAvailPhys))
    }

    pub fn processes(me: i32) -> HashMap<i32, Raw> {
        let mut all = HashMap::new();
        // SAFETY: the snapshot handle is checked and closed here; each entry
        // says how long it is.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return all;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            while more {
                let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                let name = name.strip_suffix(".exe").or_else(|| name.strip_suffix(".EXE")).unwrap_or(&name).to_string();
                let (pid, ppid) = (entry.th32ProcessID as i32, entry.th32ParentProcessID as i32);
                // What the app started with a task in its environment is a terminal's shell.
                let shell = ppid == me && super::own_env(pid).is_some_and(|env| env.0.is_some());
                all.insert(pid, Raw { ppid, sid: if shell { pid } else { 0 }, name });
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        all
    }

    /// CPU time so far and the working set.
    pub fn usage(pid: i32, _: &Raw) -> (u64, u64) {
        // SAFETY: the handle is checked and closed here; the structs are
        // written to at their own size.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
            if handle.is_null() {
                return (0, 0);
            }
            let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
            let time = if GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0 {
                ticks(&kernel) + ticks(&user)
            } else {
                0
            };
            let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let memory = if K32GetProcessMemoryInfo(handle, &mut counters, size) != 0 { counters.WorkingSetSize as u64 } else { 0 };
            CloseHandle(handle);
            (time, memory)
        }
    }
}

impl Sampler {
    /// `fresh`: PSS read now, for the tooltip.
    fn sample(&mut self, fresh: bool) -> Snapshot {
        let now = Instant::now();
        let elapsed = self.at.map_or(0., |at| now.duration_since(at).as_secs_f32());
        self.at = Some(now);
        // After a pause a process's time is not compared with what a pid had
        // before it: that may be another process now.
        if elapsed > 10. {
            self.ticks.clear();
        }
        // Without a start time a pid could have been taken again while paused.
        #[cfg(not(target_os = "linux"))]
        if elapsed > 10. {
            self.envs.clear();
        }
        #[cfg(not(target_os = "linux"))]
        let _ = fresh;

        static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let mut snap = Snapshot { cores: *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get())), ..Default::default() };
        let (cores, cpu) = os::cpu();
        if let Some((total, idle)) = cpu {
            if let Some((pt, pi)) = self.cpu {
                let (dt, di) = (total.saturating_sub(pt), idle.saturating_sub(pi));
                if dt > 0 {
                    snap.cpu = 100. * (1. - di as f32 / dt as f32);
                }
            }
            self.cpu = Some((total, idle));
        }
        (snap.mem_total, snap.mem_used) = os::memory();

        let me = std::process::id() as i32;
        // Every process, to find the app's descendants.
        #[cfg(target_os = "linux")]
        let all = {
            let mut known = std::mem::take(&mut self.known);
            // A pid may have been taken again while paused.
            if elapsed > 10. {
                known.clear();
            }
            os::processes(known, &self.ticks)
        };
        #[cfg(not(target_os = "linux"))]
        let all = os::processes(me);
        let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
        for (&pid, raw) in &all {
            children.entry(raw.ppid).or_default().push(pid);
        }
        for list in children.values_mut() {
            list.sort();
        }

        let tck = os::ticks_per_sec();
        let mut ticks = HashMap::new();
        // The app, its daemon, and the daemon's terminal sessions: found by
        // the socket in their environment, since a session handed to a newer
        // daemon is nobody's child any more.
        let (daemon, socket) = daemon_of_app();
        let mut roots: Vec<(i32, usize)> = vec![(me, 0)];
        if let Some(d) = daemon.filter(|d| all.contains_key(d)) {
            roots.push((d, 0));
        }
        if let Some(socket) = &socket {
            let candidates: std::collections::HashSet<i32> = all
                .iter()
                .filter(|(pid, raw)| raw.sid == **pid && raw.ppid != me && Some(**pid) != daemon)
                .filter(|(pid, _)| session_env(**pid, &all, &children, &mut self.envs).2.as_deref() == Some(socket.as_str()))
                .map(|(pid, _)| *pid)
                .collect();
            // A session of its own only when nothing of ours is above it: an
            // agent's background shell (setsid) inherits the socket too, and
            // the daemon's sessions show under the daemon.
            let ours_above = |pid: i32| {
                let mut at = all.get(&pid).map(|r| r.ppid);
                for _ in 0..64 {
                    match at {
                        Some(p) if p == me || Some(p) == daemon || candidates.contains(&p) => return true,
                        Some(p) if p > 1 => at = all.get(&p).map(|r| r.ppid),
                        _ => return false,
                    }
                }
                false
            };
            let mut sessions: Vec<i32> = candidates.iter().copied().filter(|&pid| !ours_above(pid)).collect();
            sessions.sort();
            roots.extend(sessions.into_iter().map(|pid| (pid, 1)));
        }
        let root_pids: std::collections::HashSet<i32> = roots.iter().map(|r| r.0).collect();
        #[cfg(target_os = "linux")]
        let mut pss_seen = HashMap::new();
        let mut stack: Vec<(i32, usize, Kind, Option<String>, i32)> =
            roots.iter().rev().map(|&(pid, depth)| (pid, depth, Kind::Terminal, None, pid)).collect();
        while let Some((pid, depth, inherited, task, top)) = stack.pop() {
            let top = if depth == 1 { pid } else { top };
            let Some(raw) = all.get(&pid) else { continue };
            // A terminal session: one we found on its own, or a session the
            // app or its daemon started.
            let session_root = (root_pids.contains(&pid) && pid != me && Some(pid) != daemon)
                || (raw.sid == pid && daemon.is_some_and(|d| raw.ppid == d));
            let kind = if pid == me {
                Kind::Editor
            } else if Some(pid) == daemon {
                Kind::Daemon
            } else if session_root {
                Kind::Terminal
            } else if raw.name == "claude" {
                Kind::Agent
            } else if matches!(inherited, Kind::Agent | Kind::AgentLanguageServer) && is_language_server(&raw.name) {
                Kind::AgentLanguageServer
            } else if raw.ppid == me {
                // The app's own children: terminal shells lead a session,
                // language servers and Chrome do not.
                if raw.sid == pid {
                    Kind::Terminal
                } else if matches!(raw.name.as_str(), "conhost" | "OpenConsole") {
                    // Windows: what a terminal draws through.
                    Kind::Terminal
                } else if is_browser(&raw.name) {
                    Kind::Browser
                } else if raw.name == "git" || raw.name == "notify-send" {
                    Kind::Other
                } else {
                    Kind::LanguageServer
                }
            } else {
                inherited
            };
            let leader = Some(pid) != daemon && (session_root || (raw.ppid == me && raw.sid == pid));
            let (task, agent_tab) = if leader {
                let (task, agent, _) = session_env(pid, &all, &children, &mut self.envs);
                (task, agent)
            } else {
                (task, false)
            };
            let kind = if agent_tab { Kind::Agent } else { kind };
            let (spent, mem) = os::usage(pid, raw);
            #[cfg(target_os = "linux")]
            let mem = {
                let at = (pid, raw.start);
                let (pss, rss, read) = match self.pss.get(&at) {
                    Some(&(pss, rss, read)) if !fresh && now.duration_since(read) < PSS_EVERY => (pss, rss, read),
                    // Not readable: the resident size, asked again in 30 s.
                    _ => (os::pss(pid).unwrap_or(mem), mem, now),
                };
                pss_seen.insert(at, (pss, rss, read));
                pss_now(pss, rss, mem)
            };
            let prev = self.ticks.get(&pid).copied();
            ticks.insert(pid, spent);
            let cpu = match prev {
                Some(prev) if elapsed > 0. => 100. * spent.saturating_sub(prev) as f32 / (elapsed * tck * cores),
                _ => 0.,
            };
            snap.procs.push(Proc {
                pid,
                depth,
                name: raw.name.clone(),
                task: if leader { task.clone() } else { None },
                owner: task.clone(),
                kind,
                top,
                cpu,
                mem,
            });
            if let Some(kids) = children.get(&pid) {
                // Reversed, so the stack pops them in pid order. Sessions
                // found on their own are roots, under the daemon's row.
                for &kid in kids.iter().rev().filter(|k| !root_pids.contains(k)) {
                    stack.push((kid, depth + 1, kind, task.clone(), top));
                }
            }
        }
        self.ticks = ticks;
        #[cfg(target_os = "linux")]
        {
            self.pss = pss_seen;
        }
        self.envs.retain(|k, _| all.get(&k.0).is_some_and(|raw| raw.start() == k.1 && raw.name == k.2));
        #[cfg(target_os = "linux")]
        {
            self.known = all;
        }

        let mut tasks: HashMap<String, (f32, u64)> = HashMap::new();
        for p in &snap.procs {
            if let Some(task) = &p.owner {
                let e = tasks.entry(task.clone()).or_default();
                e.0 += p.cpu;
                e.1 += p.mem;
            }
            if matches!(p.kind, Kind::Editor | Kind::Daemon | Kind::LanguageServer | Kind::Browser) && p.owner.is_none() {
                snap.own_mem += p.mem;
            }
        }
        let mut by_task: Vec<_> = tasks.into_iter().map(|(t, (c, m))| (t, c, m)).collect();
        by_task.sort_by(|a, b| b.2.cmp(&a.2));
        snap.by_task = by_task;

        let mut kinds: HashMap<Kind, (usize, f32, u64)> = HashMap::new();
        // Agents count once per task, not per process or session they run.
        let mut agent_tasks = std::collections::HashSet::new();
        for p in &snap.procs {
            let e = kinds.entry(p.kind).or_default();
            if p.kind != Kind::Agent || agent_tasks.insert(p.owner.clone().unwrap_or_else(|| p.top.to_string())) {
                e.0 += 1;
            }
            e.1 += p.cpu;
            e.2 += p.mem;
            snap.app_cpu += p.cpu;
            snap.app_mem += p.mem;
        }
        let mut by_kind: Vec<_> = kinds.into_iter().map(|(k, (n, c, m))| (k, n, c, m)).collect();
        by_kind.sort_by_key(|e| e.0);
        snap.by_kind = by_kind;
        snap
    }
}

/// Language servers by their process names, as Claude Code's LSP plugins
/// start them.
fn is_language_server(name: &str) -> bool {
    const NAMES: [&str; 12] = [
        "rust-analyzer", "gopls", "clangd", "pyright", "jdtls", "intellij-server",
        "kotlin-lsp", "typescript-lan", "tsserver", "vtsls", "lua-language-se", "solargraph",
    ];
    NAMES.iter().any(|n| name.starts_with(n)) || name.contains("language-server") || name.ends_with("-lsp")
}

/// The task in a process's environment, whether it is in the agent's tab,
/// and the app's socket. None when the environment cannot be read, or is
/// kept back as macOS does for the system's own programs.
fn own_env(pid: i32) -> Option<Env> {
    let env = crate::procs::environ(pid).filter(|env| !env.is_empty())?;
    let task_key = format!("{}=", crate::agent::TASK_ENV);
    let sock_key = format!("{}=", crate::agent::SOCK_ENV);
    let role = format!("{}=agent", crate::agent::ROLE_ENV);
    let (mut task, mut agent, mut sock) = (None, false, None);
    for var in env.split(|&b| b == 0).filter_map(|v| std::str::from_utf8(v).ok()) {
        if let Some(path) = var.strip_prefix(&task_key) {
            task = Some(path.to_string());
        } else if let Some(s) = var.strip_prefix(&sock_key) {
            sock = Some(s.to_string());
        } else if var == role {
            agent = true;
        }
    }
    Some((task, agent, sock))
}

/// The same for a terminal's session. Its leader's own environment may be
/// out of reach (on macOS that is root's `login`, then a system shell);
/// what it started has inherited it: the nearest one that shows its
/// environment answers.
fn session_env(pid: i32, all: &HashMap<i32, Raw>, children: &HashMap<i32, Vec<i32>>, envs: &mut HashMap<Key, Option<Env>>) -> Env {
    const MOST: usize = 16;
    let mut queue = std::collections::VecDeque::from([pid]);
    let mut asked = 0;
    while let Some(at) = queue.pop_front() {
        let Some(raw) = all.get(&at) else { continue };
        match envs.entry(key(at, raw)).or_insert_with(|| own_env(at)) {
            Some(env) => return env.clone(),
            None => queue.extend(children.get(&at).into_iter().flatten()),
        }
        asked += 1;
        if asked == MOST {
            break;
        }
    }
    (None, false, None)
}

/// The daemon's pid and socket, when terminals run there.
#[cfg(unix)]
fn daemon_of_app() -> (Option<i32>, Option<String>) {
    match crate::daemon::client::get() {
        Some(d) => (d.pid(), Some(crate::daemon::proto::socket_path().display().to_string())),
        None => (None, None),
    }
}

/// Windows has no daemon: terminals live in the window.
#[cfg(not(unix))]
fn daemon_of_app() -> (Option<i32>, Option<String>) {
    (None, None)
}

pub fn bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1024. * 1024. * 1024. {
        format!("{:.1}G", n / (1024. * 1024. * 1024.))
    } else if n >= 1024. * 1024. {
        format!("{:.0}M", n / (1024. * 1024.))
    } else {
        format!("{:.0}K", n / 1024.)
    }
}

/// What the title bar shows: the window is told only when it changes.
#[derive(Default, PartialEq)]
struct Readout {
    cpu: (String, u8),
    ram: (String, u8),
    app: String,
}

impl Readout {
    fn of(s: &Snapshot) -> Self {
        // Amber, then red, as the load gets high.
        let figure = |pct: f32| (format!("{:.0}%", pct.clamp(0., 100.)), if pct >= 85. { 2 } else if pct >= 60. { 1 } else { 0 });
        let mem_pct = if s.mem_total > 0 { 100. * s.mem_used as f32 / s.mem_total as f32 } else { 0. };
        Self {
            cpu: figure(s.cpu),
            ram: figure(mem_pct),
            app: format!("ideae {} · tasks {}", bytes(s.own_mem), bytes(s.app_mem.saturating_sub(s.own_mem))),
        }
    }
}

const TICK: Duration = Duration::from_secs(2);

pub struct SysMon {
    pub snap: Rc<Snapshot>,
    readout: Readout,
    /// In the title bar, and the window in use.
    seen: bool,
    active: bool,
    /// Samples taken: two at the start, so a window opened behind others shows
    /// figures, CPU too (a share between two samples).
    sampled: u8,
    /// Tooltips open.
    detail: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    wake: async_channel::Sender<()>,
    _poll: Task<()>,
}

impl SysMon {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (wake, woken) = async_channel::bounded::<()>(1);
        let tick = wake.clone();
        let poll = cx.spawn(async move |this, cx| {
            let sampler = std::sync::Arc::new(std::sync::Mutex::new(Sampler::default()));
            loop {
                let Ok((wanted, fresh)) = this.read_with(cx, |m, _| {
                    let detail = m.detail.load(std::sync::atomic::Ordering::Relaxed) > 0;
                    // A tab of the processes follows them even with the readout hidden.
                    (detail || m.seen && (m.active || m.sampled < 2), detail)
                }) else {
                    break;
                };
                if !wanted {
                    let _ = woken.recv().await;
                    continue;
                }
                let s = sampler.clone();
                let snap = cx.background_spawn(async move { s.lock().unwrap().sample(fresh) }).await;
                if this.update(cx, |this, cx| this.take(snap, cx)).is_err() {
                    break;
                }
                // The next tick, or sooner when woken: a tooltip opened, the window back.
                let (timer, tick) = (cx.background_executor().timer(TICK), tick.clone());
                cx.background_spawn(async move {
                    timer.await;
                    let _ = tick.try_send(());
                })
                .detach();
                let _ = woken.recv().await;
            }
        });
        Self {
            snap: Rc::default(),
            readout: Readout::of(&Snapshot::default()),
            seen: false,
            active: false,
            sampled: 0,
            detail: Default::default(),
            wake,
            _poll: poll,
        }
    }

    /// Whether the readout is in the title bar (not while saving power or
    /// presenting) and the window in use: samples are taken only then.
    pub fn show(&mut self, seen: bool, active: bool) {
        let was = self.seen && self.active;
        (self.seen, self.active) = (seen, active);
        if seen && (active && !was || self.sampled < 2) {
            let _ = self.wake.try_send(());
        }
    }

    /// Samples taken every tick while it is held, the first now.
    pub fn hold(&self) -> Detail {
        self.detail.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let _ = self.wake.try_send(());
        Detail(self.detail.clone())
    }

    fn take(&mut self, snap: Snapshot, cx: &mut Context<Self>) {
        self.sampled = self.sampled.saturating_add(1);
        let readout = Readout::of(&snap);
        self.snap = Rc::new(snap);
        let detail = self.detail.load(std::sync::atomic::Ordering::Relaxed) > 0;
        if detail || readout != self.readout {
            self.readout = readout;
            cx.notify();
        }
    }
}

/// The title bar readout; the tooltip has the rest. A view of its own: a
/// sample draws these few numbers again, not the window, and only when
/// they changed.
impl Render for SysMon {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let r = &self.readout;
        let muted = cx.theme().muted_foreground;
        // The percentages as figures: a ring read as something still loading.
        let figure = |(text, level): &(String, u8)| {
            use crate::sidebar::{DIAL_AMBER, DIAL_RED};
            let color = match level {
                2 => Some(DIAL_RED),
                1 => Some(DIAL_AMBER),
                _ => None,
            };
            div().min_w(px(26.)).when_some(color, |d, c| d.text_color(c)).child(text.clone())
        };
        let tip = cx.entity();
        h_flex()
            .id("sysmon")
            .gap_1()
            .text_xs()
            .text_color(muted)
            .child("CPU")
            .child(figure(&r.cpu))
            .child(div().pl_1().child("RAM"))
            .child(figure(&r.ram))
            .child(div().pl_1().child(r.app.clone()))
            .tooltip(move |_, cx| {
                let mon = tip.clone();
                cx.new(|cx| SysTooltip::new(mon, cx)).into()
            })
    }
}

/// Counts a tooltip or a tab of the processes open while it lives:
/// samples are taken then, PSS read at each.
pub struct Detail(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Drop for Detail {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Follows the samples while it is shown, PSS read at each.
struct SysTooltip {
    mon: Entity<SysMon>,
    _observe: Subscription,
    _detail: Detail,
}

impl SysTooltip {
    fn new(mon: Entity<SysMon>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&mon, |_, _, cx| cx.notify());
        let detail = mon.read(cx).hold();
        Self { mon, _observe: observe, _detail: detail }
    }
}

/// The heaviest tasks the tooltip names; the tab has them all.
const TOP_TASKS: usize = 5;

/// The tasks not in the window, by their path, as the workspace last
/// said: they are not listed by name here either.
pub static OUT_OF_WINDOW: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// The window's tasks by their path: `project · task`, as the workspace last said.
pub static TASK_NAMES: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);

/// A task as the readout names it: its project's and its own name, else its folder's.
pub fn task_name(path: &str) -> String {
    let named = TASK_NAMES.lock().unwrap().as_ref().and_then(|names| names.get(path).cloned());
    named.unwrap_or_else(|| std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned()))
}

impl Render for SysTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.mon.read(cx).snap.clone();
        let muted = cx.theme().muted_foreground;
        let row = |left: AnyElement, mem: u64, cpu: f32| {
            h_flex()
                .gap_3()
                .child(div().flex_1().min_w_0().truncate().child(left))
                .child(div().w(px(56.)).text_right().child(bytes(mem)))
                .child(div().w(px(44.)).text_right().child(format!("{cpu:.1}%")))
        };
        v_flex()
            .w(px(460.))
            .p_3()
            .gap_2()
            .text_xs()
            .bg(cx.theme().popover)
            // Drawn outside the window's root, so nothing above sets the text color.
            .text_color(cx.theme().popover_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .rounded_md()
            .shadow_lg()
            .child(v_flex().children(s.summary()))
            .child(div().text_color(muted).child("BY TYPE"))
            .child(v_flex().children(s.by_kind.iter().map(|&(kind, n, cpu, mem)| {
                row(div().child(kind.counted(n)).into_any_element(), mem, cpu)
            })))
            .when(!s.by_task.is_empty(), |el| {
                // Not the tasks out of the window: another space's, or left out of a presentation.
                let out = OUT_OF_WINDOW.lock().unwrap();
                let shown: Vec<_> = s.by_task.iter().filter(|(task, ..)| !out.contains(task)).collect();
                el.child(div().text_color(muted).child("BY TASK")).child(
                    v_flex()
                        .children(shown.iter().take(TOP_TASKS).map(|(task, cpu, mem)| row(div().child(task_name(task)).into_any_element(), *mem, *cpu)))
                        .when(shown.len() > TOP_TASKS, |el| el.child(div().text_color(muted).child(format!("… {} more", shown.len() - TOP_TASKS)))),
                )
            })
            .child(div().text_color(muted).child(format!("Click for every process ({})", s.procs.len())))
    }
}

/// A process's PSS between its reads: the share of its resident size it was
/// at the last read (`pss` of `rss`), of its resident size now. Not that
/// PSS less what it gave back: a process that freed more than it shares
/// would be at nothing.
#[cfg(any(target_os = "linux", test))]
fn pss_now(pss: u64, rss: u64, now: u64) -> u64 {
    match rss {
        0 => now,
        rss => (pss as u128 * now as u128 / rss as u128) as u64,
    }
}

#[cfg(test)]
mod tests {
    /// PSS between its reads follows the resident size by its share: a
    /// process that gave back most of its memory still has some.
    #[test]
    fn pss_follows_the_resident_size_by_its_share() {
        let mb = 1024 * 1024;
        assert_eq!(super::pss_now(300 * mb, 400 * mb, 100 * mb), 75 * mb, "a quarter of it shared, then most of it freed");
        assert_eq!(super::pss_now(300 * mb, 400 * mb, 800 * mb), 600 * mb, "grown");
        assert_eq!(super::pss_now(300 * mb, 400 * mb, 400 * mb), 300 * mb, "as it was");
        assert_eq!(super::pss_now(0, 0, 5 * mb), 5 * mb, "nothing known: its resident size");
    }

    #[test]
    fn a_chrome_is_a_browser_by_whatever_name_the_system_gives_it() {
        for name in ["chromium", "chrome.exe", "Google Chrome", "Google Chrome Helper (Renderer)", "Microsoft Edge", "msedge.exe", "Brave Browser Helper (GPU)"] {
            assert!(super::is_browser(name), "{name}");
        }
        assert!(!super::is_browser("rust-analyzer") && !super::is_browser("gopls"));
    }

    use super::{Kind, Sampler, task_name};

    /// Stands in for what runs in a terminal: started again by the test below.
    #[test]
    #[ignore]
    fn sleeper() {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }

    #[test]
    fn sees_the_system_this_process_and_a_task_it_started() {
        let me = std::process::id() as i32;
        let exe = std::env::current_exe().unwrap();
        let sleeper = ["--exact", "sysmon::tests::sleeper", "--ignored"];
        // On Unix under a shell, whose own environment macOS keeps back.
        #[cfg(unix)]
        let mut command = {
            let mut command = std::process::Command::new("sh");
            command.arg("-c").arg(format!("'{}' {}; true", exe.display(), sleeper.join(" ")));
            command
        };
        #[cfg(not(unix))]
        let mut command = {
            let mut command = crate::procs::command(&exe);
            command.args(sleeper);
            command
        };
        command.env(crate::agent::TASK_ENV, "/somewhere/a-task").env(crate::agent::ROLE_ENV, "agent");
        #[cfg(unix)]
        // SAFETY: setsid in the child before exec, as a terminal's shell has it.
        unsafe {
            use std::os::unix::process::CommandExt as _;
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut shell = command.spawn().unwrap();
        let mut sampler = Sampler::default();
        sampler.sample(false);
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_millis(300) {
            std::hint::black_box((0..10_000u64).sum::<u64>());
        }
        let mut snap = sampler.sample(false);
        // The shell takes a moment to start what runs under it, whose
        // environment tells the task where the shell's own is kept back.
        let told = |snap: &super::Snapshot| snap.procs.iter().any(|p| p.pid == shell.id() as i32 && p.task.is_some());
        // A ceiling, not a wait: under a parallel test run the start can be slow.
        while !told(&snap) && started.elapsed() < std::time::Duration::from_secs(20) {
            std::hint::black_box((0..1_000_000u64).sum::<u64>());
            snap = sampler.sample(false);
        }
        for p in snap.procs.iter().filter(|p| p.top == shell.id() as i32) {
            assert!(crate::procs::alive(p.pid as u32));
            #[cfg(unix)]
            // SAFETY: kill only sends a signal, to what this test started.
            unsafe {
                libc::kill(p.pid, libc::SIGKILL)
            };
        }
        let _ = shell.kill();
        let _ = shell.wait();

        assert!(snap.mem_total > 0 && snap.mem_used > 0 && snap.mem_used <= snap.mem_total, "RAM {} of {}", snap.mem_used, snap.mem_total);
        assert!((0. ..=100.).contains(&snap.cpu), "CPU {}", snap.cpu);
        let own = snap.procs.iter().find(|p| p.pid == me).expect("this process");
        assert!(own.kind == Kind::Editor && own.mem > 1024 * 1024, "{} bytes", own.mem);
        assert!(own.cpu > 0., "a busy process uses CPU");
        let agent = snap.procs.iter().find(|p| p.pid == shell.id() as i32).expect("the shell it started");
        assert_eq!((agent.task.as_deref(), agent.kind == Kind::Agent), (Some("/somewhere/a-task"), true));
        assert_eq!(task_name("/somewhere/a-task"), "a-task", "a task the window does not name: its folder");
        // Among the others: tests running alongside start tasks' processes of their own.
        assert!(snap.by_task.iter().any(|t| t.0 == "/somewhere/a-task"), "{:?}", snap.by_task.iter().map(|t| &t.0).collect::<Vec<_>>());
    }
}
