//! Terminals that outlive the window: a daemon process runs them, windows
//! attach, from this machine or over ssh (the bridge).

pub mod bridge;
pub mod calls;
pub mod pipe;
pub mod proto;
pub mod relay;
pub mod server;

/// `ideae --hook` in a terminal of the daemon: reports there.
pub fn send_hook(socket: &str, hook: proto::Hook) {
    if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket) {
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(1)));
        let _ = proto::write_msg(&mut stream, &proto::Msg::Hook(hook));
    }
}

/// The login at the screen this process started in: macOS's audit session, one for each login, which a process
/// keeps from whoever started it, when it has the screen and was not made for a connection from elsewhere (ssh). A
/// user has one such login live at a time: a daemon of another was left from a login that ended, with no name
/// service, no network, and `login` failing in its new terminals. Read once, as a daemon starts; one that takes over
/// from a daemon already left behind reads it after the logout, and may tell none, as a daemon of before did. None
/// elsewhere, over ssh, and in a session of no login.
pub fn desktop_login() -> Option<i32> {
    static LOGIN: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();
    *LOGIN.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            // bsm/audit.h: auditinfo_addr_t.
            #[repr(C)]
            struct AuditInfo {
                auid: u32,
                mask: [u32; 2],
                port: i32,
                kind: u32,
                addr: [u32; 4],
                asid: i32,
                flags: u64,
            }
            unsafe extern "C" {
                fn getaudit_addr(info: *mut AuditInfo, length: libc::c_int) -> libc::c_int;
            }
            let mut info = std::mem::MaybeUninit::<AuditInfo>::zeroed();
            // SAFETY: getaudit_addr fills at most `length` bytes of the struct it is given.
            let ok = unsafe { getaudit_addr(info.as_mut_ptr(), std::mem::size_of::<AuditInfo>() as libc::c_int) } == 0;
            // SAFETY: zeroed, then filled by the call on success.
            ok.then(|| unsafe { info.assume_init() }).and_then(|info| at_the_screen(info.asid, info.flags))
        }
        #[cfg(not(target_os = "macos"))]
        None
    })
}

/// An audit session's id when it is a login at the screen: graphics there (bsm/audit.h
/// AU_SESSION_FLAG_HAS_GRAPHIC_ACCESS), not made for a connection from elsewhere (AU_SESSION_FLAG_IS_REMOTE).
#[cfg(target_os = "macos")]
fn at_the_screen(asid: i32, flags: u64) -> Option<i32> {
    const HAS_GRAPHIC_ACCESS: u64 = 0x0010;
    const IS_REMOTE: u64 = 0x1000;
    (asid > 0 && flags & HAS_GRAPHIC_ACCESS != 0 && flags & IS_REMOTE == 0).then_some(asid)
}

/// A daemon to replace at a window's start: the app's (not ideae-server's), of another login at the screen than the
/// window's, one that ended.
pub fn of_another_login(app: bool, theirs: Option<i32>, ours: Option<i32>) -> bool {
    matches!((theirs, ours), (Some(theirs), Some(ours)) if app && theirs != ours)
}

/// Starts `<this binary> --daemon` in a session of its own, so it stays
/// when whoever started it goes.
pub fn start() -> std::io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    let exe = crate::paths::exe()?;
    let mut command = std::process::Command::new(exe);
    command.arg("--daemon").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // SAFETY: setsid only changes the child's session.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    /// A login at the screen is told by its session's flags: not one over ssh, not one with no screen (launchd's
    /// background), not where there is no session.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_login_is_one_at_the_screen() {
        use super::at_the_screen;
        // Graphics, the console, a tty: a login at the screen, its terminals too.
        assert_eq!(at_the_screen(100129, 0x2030), Some(100129));
        // ssh's: made for a connection from elsewhere.
        assert_eq!(at_the_screen(100200, 0x1020), None);
        assert_eq!(at_the_screen(100200, 0x1030), None);
        assert_eq!(at_the_screen(100030, 0), None);
        assert_eq!(at_the_screen(0, 0x2030), None);
    }

    /// Only the app's daemon of another login is replaced: not ideae-server's (another machine's window over ssh),
    /// not one that does not say, not where the login is not known.
    #[test]
    fn a_daemon_of_another_login_is_the_app_s_alone() {
        use super::of_another_login;
        assert!(of_another_login(true, Some(100), Some(200)));
        assert!(!of_another_login(true, Some(200), Some(200)));
        assert!(!of_another_login(false, Some(100), Some(200)));
        assert!(!of_another_login(true, None, Some(200)));
        assert!(!of_another_login(true, Some(100), None));
    }
}
