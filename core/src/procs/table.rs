//! The machine's process table, read the one way on each system: what
//! runs, each process's parent, session and state, who listens on a port,
//! a process ended with all it started.

/// What the table tells of a process. Where the system does not tell a
/// field (macOS: times, size), it is 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub name: String,
    /// `R`, `S`, `Z` (a zombie)…, as Linux writes it; macOS: `Z` or `R`.
    pub state: char,
    pub ppid: i32,
    pub pgrp: i32,
    pub session: i32,
    /// CPU time so far, user and system, in clock ticks.
    pub ticks: u64,
    /// When it started, in clock ticks since boot.
    pub start: u64,
    /// Resident size, in pages.
    pub rss_pages: u64,
}

impl Stat {
    pub fn zombie(&self) -> bool {
        self.state == 'Z'
    }
}

/// `/proc/<pid>/stat`'s text read: the name in parentheses may hold
/// spaces and parentheses itself, so the fields are counted after the last `)`.
pub fn parse_stat(text: &str) -> Option<Stat> {
    let (open, close) = (text.find('(')?, text.rfind(')')?);
    let name = text.get(open + 1..close)?.to_string();
    let f: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
    let num = |i: usize| f.get(i).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    Some(Stat {
        name,
        state: f.first()?.chars().next()?,
        ppid: num(1) as i32,
        pgrp: num(2) as i32,
        session: num(3) as i32,
        ticks: (num(11) + num(12)).max(0) as u64,
        start: num(19).max(0) as u64,
        rss_pages: num(21).max(0) as u64,
    })
}

#[cfg(target_os = "linux")]
pub fn stat(pid: i32) -> Option<Stat> {
    parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The short form, which macOS gives for other users' processes too: a
/// terminal there is started through root's `login`.
#[cfg(target_os = "macos")]
pub fn stat(pid: i32) -> Option<Stat> {
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
    // SAFETY: proc_pidinfo writes at most `size` bytes into `info`.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, (&raw mut info).cast(), size) };
    if got != size {
        return None;
    }
    let name = info.pbsi_comm.iter().take_while(|&&c| c != 0).map(|&c| c as u8 as char).collect();
    Some(Stat {
        name,
        // SZOMB is 5 in the BSD process states.
        state: if info.pbsi_status == 5 { 'Z' } else { 'R' },
        ppid: info.pbsi_ppid as i32,
        pgrp: info.pbsi_pgid as i32,
        // SAFETY: getsid only reads the process table.
        session: unsafe { libc::getsid(pid) },
        ..Stat::default()
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn stat(_pid: i32) -> Option<Stat> {
    None
}

/// The time now, as [`started`] tells it.
#[cfg(target_os = "linux")]
pub fn clock() -> u64 {
    let mut now: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: clock_gettime writes the time into `now`; sysconf only reads.
    let hz = unsafe {
        libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now);
        libc::sysconf(libc::_SC_CLK_TCK)
    };
    let hz = hz.max(1) as u64;
    now.tv_sec as u64 * hz + now.tv_nsec as u64 * hz / 1_000_000_000
}

/// When a process started, by a clock of the system's own ([`clock`]).
#[cfg(target_os = "linux")]
pub fn started(pid: i32) -> Option<u64> {
    stat(pid).map(|s| s.start)
}

#[cfg(target_os = "macos")]
pub fn clock() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64)
}

/// Told of the user's own processes only.
#[cfg(target_os = "macos")]
pub fn started(pid: i32) -> Option<u64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: proc_pidinfo writes at most `size` bytes into `info`.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (got == size).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn clock() -> u64 {
    0
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn started(_pid: i32) -> Option<u64> {
    None
}

/// Every process there is.
#[cfg(target_os = "linux")]
pub fn all_pids() -> Vec<i32> {
    std::fs::read_dir("/proc").map(|dir| dir.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect()).unwrap_or_default()
}

#[cfg(target_os = "macos")]
pub fn all_pids() -> Vec<i32> {
    // SAFETY: a null buffer asks for the count; the second call fills one
    // of the size given.
    unsafe {
        let n = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize;
        // Room for processes started since the count.
        let mut pids = vec![0i32; n + 64];
        let size = (pids.len() * std::mem::size_of::<i32>()) as libc::c_int;
        let got = libc::proc_listallpids(pids.as_mut_ptr().cast(), size).max(0) as usize;
        pids.truncate(got);
        pids.retain(|&pid| pid > 0);
        pids
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn all_pids() -> Vec<i32> {
    Vec::new()
}

/// It runs, and is no zombie.
pub fn running(pid: i32) -> bool {
    stat(pid).is_some_and(|s| !s.zombie())
}

/// The processes `pid` started, and theirs, all the way down: read once,
/// children before their own.
pub fn descendants(pid: i32) -> Vec<i32> {
    let parents: Vec<(i32, i32)> = all_pids().into_iter().filter_map(|p| Some((p, stat(p)?.ppid))).collect();
    let mut found = vec![pid];
    let mut at = 0;
    while at < found.len() {
        let of = found[at];
        let children: Vec<i32> = parents.iter().filter(|&&(p, ppid)| ppid == of && p != of && !found.contains(&p)).map(|&(p, _)| p).collect();
        found.extend(children);
        at += 1;
    }
    found.remove(0);
    found
}

/// Ends `pid` and every process it started (SIGKILL), the tree read before
/// the first is ended: a child left an orphan is not found by its parent
/// any more. On Windows, `taskkill /T`.
pub fn end_tree(pid: u32) {
    #[cfg(unix)]
    {
        let tree = descendants(pid as i32);
        for p in std::iter::once(pid as i32).chain(tree) {
            // SAFETY: a signal to a pid read from the table just now.
            unsafe { libc::kill(p, libc::SIGKILL) };
        }
    }
    #[cfg(windows)]
    {
        let _ = super::command("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).stdin(std::process::Stdio::null()).output();
    }
}

/// A row of the kernel's TCP table (`/proc/net/tcp`, `tcp6`), its columns as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Socket {
    /// `0100007F:1F90`: address and port in hex.
    pub local: String,
    pub remote: String,
    /// `0A` is LISTEN.
    pub state: String,
    pub uid: String,
    pub inode: String,
}

impl Socket {
    pub fn port(&self) -> Option<u16> {
        u16::from_str_radix(self.local.rsplit(':').next()?, 16).ok()
    }

    pub fn listens(&self) -> bool {
        self.state == "0A"
    }
}

/// The TCP table's rows of `text`, its header left out.
pub fn parse_sockets(text: &str) -> Vec<Socket> {
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            (f.len() > 9).then(|| Socket { local: f[1].into(), remote: f[2].into(), state: f[3].into(), uid: f[7].into(), inode: f[9].into() })
        })
        .collect()
}

/// Every TCP socket of the machine, IPv4 and IPv6.
#[cfg(target_os = "linux")]
pub fn tcp_sockets() -> Vec<Socket> {
    ["/proc/net/tcp", "/proc/net/tcp6"].iter().flat_map(|table| parse_sockets(&std::fs::read_to_string(table).unwrap_or_default())).collect()
}

/// The sockets `pid` holds open, as `/proc/<pid>/fd` names them: `socket:[inode]`'s inode.
#[cfg(target_os = "linux")]
pub fn socket_inodes(pid: i32) -> Vec<String> {
    let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { return Vec::new() };
    fds.flatten()
        .filter_map(|fd| {
            let link = std::fs::read_link(fd.path()).ok()?;
            Some(link.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?.to_string())
        })
        .collect()
}

/// Who listens on `port`: its pid and name.
#[cfg(target_os = "linux")]
pub fn port_owner(port: u16) -> Option<(i32, String)> {
    let inodes: Vec<String> = tcp_sockets().into_iter().filter(|s| s.listens() && s.port() == Some(port)).map(|s| s.inode).collect();
    if inodes.is_empty() {
        return None;
    }
    let pid = all_pids().into_iter().find(|&pid| socket_inodes(pid).iter().any(|i| inodes.contains(i)))?;
    Some((pid, super::name(pid as u32).unwrap_or_default()))
}

#[cfg(not(target_os = "linux"))]
pub fn port_owner(_port: u16) -> Option<(i32, String)> {
    None
}

#[cfg(test)]
mod tests;
