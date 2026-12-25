use super::*;
use crate::daemon::client::PipeEvent;
use crate::daemon::proto::Spec;

/// The bridge, as ssh runs it on the other machine: the test binary run
/// again by the stand-in ssh of the test below.
#[test]
#[ignore]
fn bridge_process() {
    if std::env::var_os("IDEAE_TEST_BRIDGE").is_some() {
        super::super::bridge::run();
    }
}

/// Text a pipe session printed, until `want` shows (with no `want`,
/// until it is attached again) or time is up.
/// Once what was written to the daemon on `stream` is taken: a Ping after it answered.
fn settle(stream: &mut std::os::unix::net::UnixStream) {
    proto::write_msg(stream, &Msg::Ping).unwrap();
    while !matches!(proto::read_frame(stream), Ok(Frame::Msg(Msg::Pong)) | Err(_)) {}
}

/// Waits until every thread of `pid` is stopped: SIGSTOP is taken by
/// each when it is next scheduled.
fn stopped(#[cfg_attr(not(target_os = "linux"), allow(unused_variables))] pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    #[cfg(target_os = "linux")]
    while Instant::now() < deadline {
        let threads: Vec<String> = std::fs::read_dir(format!("/proc/{pid}/task"))
            .map(|dir| dir.flatten().filter_map(|t| std::fs::read_to_string(t.path().join("stat")).ok()).collect())
            .unwrap_or_default();
        // The state follows the name, which is in parentheses and may hold any.
        let all = !threads.is_empty() && threads.iter().all(|stat| stat.rsplit_once(')').is_some_and(|(_, rest)| rest.trim_start().starts_with('T')));
        if all {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    #[cfg(not(target_os = "linux"))]
    std::thread::sleep(Duration::from_millis(200).min(deadline - Instant::now()));
}

fn until(events: &async_channel::Receiver<PipeEvent>, want: &str, reattached: &mut bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut got = String::new();
    while Instant::now() < deadline && !(if want.is_empty() { *reattached } else { got.contains(want) }) {
        match events.try_recv() {
            Ok(PipeEvent::Bytes(bytes)) => got.push_str(&String::from_utf8_lossy(&bytes)),
            Ok(PipeEvent::Reattached) => *reattached = true,
            Ok(PipeEvent::Exited) => panic!("the session ended: {got}"),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    got
}

/// A daemon on "another machine" (a stand-in ssh running the bridge):
/// a session runs there; the link is cut, then hangs without a word;
/// each time the window dials again and finds the session running. A
/// window that lets go leaves it running.
///
/// `cargo test -- --ignored a_remote_daemon` after changing the bridge or the remote link.
#[test]
#[ignore]
fn a_remote_daemon_outlives_a_dropped_link() {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = crate::testing::fresh("remote-test");
    // SAFETY: set before anything of the daemon reads it.
    unsafe { std::env::set_var("IDEAE_STATE", dir.join("state.json")) };
    let _daemon = crate::daemon::tests::start();

    // ssh to "box": a greeting, as a login shell may print, then the bridge.
    let ssh = dir.join("ssh");
    let exe = std::env::current_exe().unwrap();
    crate::testing::script(
        &ssh,
        format!(
            "#!/bin/sh\ncase \" $* \" in *\" -O \"*) exit 0;; esac\necho \"$*\" >> '{args}'\necho 'Welcome to box'\nexec env IDEAE_TEST_BRIDGE=1 '{exe}' --exact daemon::remote::tests::bridge_process --ignored --nocapture --test-threads=1\n",
            args = dir.join("args").display(),
            exe = exe.display()
        ),
    );
    let remote = Remote { ssh: vec![ssh.display().to_string(), "box".into()], ideae: "ideae".into(), ping: Duration::from_millis(300), exe: None, home: None, hop: None };
    let (daemon, _) = connect(remote, |_| {}).expect("connected");
    let args = std::fs::read_to_string(dir.join("args")).unwrap();
    assert!(args.contains("BatchMode=yes") && args.ends_with("box -- ideae --daemon --stdio\n"), "{args}");

    let id = "task#echo".to_string();
    let spec = Spec { cwd: dir.clone(), env: Vec::new(), input: None, program: vec!["sh".into(), "-c".into(), "while read l; do echo got:$l; done".into()] };
    let events = daemon.pipe(id.clone(), spec);
    let mut reattached = false;
    daemon.write(&id, b"one\n");
    assert!(until(&events, "got:one", &mut reattached).contains("got:one"));

    // Cut: ssh dies.
    let wire = daemon.wire().unwrap();
    let first = wire.pid().unwrap();
    unsafe { libc::kill(first, libc::SIGKILL) };
    let _ = until(&events, "", &mut reattached);
    assert!(reattached, "attached again after the link was cut");
    assert_ne!(wire.pid(), Some(first));
    daemon.write(&id, b"two\n");
    assert!(until(&events, "got:two", &mut reattached).contains("got:two"), "the session ran on");

    // Hangs: the bridge stops, the link stays open and says nothing.
    // Meanwhile a session ends there: told so once the link is back, not run again.
    let once = Spec { cwd: dir.clone(), env: Vec::new(), input: None, program: vec!["sh".into(), "-c".into(), "if [ -f once.log ]; then exec sleep 60; fi; echo up; while [ ! -f gate ]; do sleep 0.02; done; echo ran >> once.log".into()] };
    let once_events = daemon.pipe("task#once".into(), once);
    let mut once_back = false;
    assert!(until(&once_events, "up", &mut once_back).contains("up"));
    // One that finds what it was doing on its own (a chat's host) is started again instead.
    let again = Spec { cwd: dir.clone(), env: Vec::new(), input: None, program: vec!["sh".into(), "-c".into(), "echo up; while [ ! -f gate ]; do sleep 0.02; done; echo ran >> again.log".into()] };
    let again_events = daemon.pipe_again("task#again".into(), again);
    assert!(until(&again_events, "up", &mut once_back).contains("up"));
    let doomed = Spec { cwd: dir.clone(), env: Vec::new(), input: None, program: vec!["sh".into(), "-c".into(), "echo up; exec sleep 60".into()] };
    let doomed_events = daemon.pipe("task#doomed".into(), doomed);
    assert!(until(&doomed_events, "up", &mut once_back).contains("up"));
    reattached = false;
    let second = wire.pid().unwrap();
    unsafe { libc::kill(second, libc::SIGSTOP) };
    // Stopped by now, every thread of it, not only told to: on a busy machine the one
    // that hands the window's frames on (a splice) may pass on what comes next first.
    stopped(second);
    // Those two end now, while the link is dead and before it is found to be.
    std::fs::write(dir.join("gate"), "").unwrap();
    // The link is dead and not yet known to be: what is opened and ended now is lost on the way.
    let late = Spec { cwd: dir.clone(), env: Vec::new(), input: None, program: vec!["sh".into(), "-c".into(), "echo late-up; exec sleep 60".into()] };
    let late_events = daemon.pipe("task#late".into(), late);
    daemon.kill("task#doomed");
    let _ = until(&events, "", &mut reattached);
    assert!(reattached, "a link that went quiet was dropped and dialled again");
    let deadline = Instant::now() + Duration::from_secs(10);
    let ended = loop {
        match once_events.try_recv() {
            Ok(PipeEvent::Exited) => break true,
            Ok(PipeEvent::Reattached) => break false,
            _ if Instant::now() > deadline => break false,
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    assert!(ended, "a session that ended while the link was down is told as ended");
    // Opened on the dead link: opened on the new one, not taken as ended.
    let mut late_back = false;
    assert!(until(&late_events, "late-up", &mut late_back).contains("late-up"), "a session opened as the link died runs");
    daemon.kill("task#late");

    // Ended here with the link up: its Kill is taken (a Pong says so), and not sent
    // again later, when another machine's window may run a session of that name.
    let shared = Spec { cwd: dir.clone(), env: Vec::new(), input: None, program: vec!["sh".into(), "-c".into(), "echo up; exec sleep 60".into()] };
    let shared_events = daemon.pipe("task#shared".into(), shared.clone());
    assert!(until(&shared_events, "up", &mut once_back).contains("up"));
    daemon.kill("task#shared");
    let deadline = Instant::now() + Duration::from_secs(10);
    while daemon.kills_unconfirmed() > 0 {
        assert!(Instant::now() < deadline, "the Kill taken, as a Pong says");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut other = std::os::unix::net::UnixStream::connect(proto::socket_path()).unwrap();
    proto::write_msg(&mut other, &Msg::Hello { protocol: proto::PROTOCOL, version: crate::build_watch::build_id() }).unwrap();
    assert!(matches!(proto::read_frame(&mut other), Ok(Frame::Msg(Msg::Welcome { .. }))));
    let size = proto::Size { cols: 80, rows: 24, cell_w: 8, cell_h: 16 };
    proto::write_msg(&mut other, &Msg::Open { id: "task#shared".into(), spec: shared, size }).unwrap();
    while !matches!(proto::read_frame(&mut other), Ok(Frame::Msg(Msg::Opened { .. }))) {}
    reattached = false;
    let third = wire.pid().unwrap();
    unsafe { libc::kill(third, libc::SIGKILL) };
    let _ = until(&events, "", &mut reattached);
    assert!(reattached);
    // What the window sent as the link came back (an Open, a Kill) is taken once a call
    // after it is answered: the daemon takes a window's messages in order.
    daemon.call(&proto::Call::Listening { task: "none".into() }, b"").unwrap();
    let mut look = std::os::unix::net::UnixStream::connect(proto::socket_path()).unwrap();
    proto::write_msg(&mut look, &Msg::Hello { protocol: proto::PROTOCOL, version: crate::build_watch::build_id() }).unwrap();
    let Ok(Frame::Msg(Msg::Welcome { sessions: now, .. })) = proto::read_frame(&mut look) else { panic!("no welcome") };
    assert!(now.iter().any(|s| s == "task#shared"), "another window's session of that name runs on: {now:?}");
    // Started again, it would run on (its log there): not among them.
    assert!(!now.iter().any(|s| s == "task#once"), "an ended session is not started again: {now:?}");
    assert_eq!(std::fs::read_to_string(dir.join("once.log")).unwrap(), "ran\n");
    proto::write_msg(&mut other, &Msg::Kill { id: "task#shared".into() }).unwrap();
    settle(&mut other);
    let mut again_back = false;
    let _ = until(&again_events, "", &mut again_back);
    assert!(again_back, "one to start again is told it is attached again");
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read_to_string(dir.join("again.log")).unwrap_or_default() != "ran\nran\n" {
        assert!(Instant::now() < deadline, "and runs again");
        std::thread::sleep(Duration::from_millis(50));
    }
    daemon.kill("task#again");
    daemon.write(&id, b"three\n");
    assert!(until(&events, "got:three", &mut reattached).contains("got:three"));

    // The window lets go; the session stays for the next one.
    daemon.disconnect();
    let mut stream = std::os::unix::net::UnixStream::connect(proto::socket_path()).unwrap();
    proto::write_msg(&mut stream, &Msg::Hello { protocol: proto::PROTOCOL, version: crate::build_watch::build_id() }).unwrap();
    let Ok(Frame::Msg(Msg::Welcome { sessions, ping, .. })) = proto::read_frame(&mut stream) else { panic!("no welcome") };
    assert!(ping);
    assert_eq!(sessions, [id.clone()], "the one ended as the link died ended there too");
    proto::write_msg(&mut stream, &Msg::Kill { id }).unwrap();
    settle(&mut stream);
    // Shut down while its socket is there to be asked on.
    drop(_daemon);
    let _ = std::fs::remove_file(proto::socket_path());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The first host's own ssh failing to reach the next is told apart
/// from the command failing there: run here, against no such machine.
#[test]
fn a_failure_beyond_the_first_host_is_marked() {
    let line = hop_line(&["-o".into(), "ConnectTimeout=2".into(), "no-such-machine.invalid".into()], &[], Some("true"));
    let out = std::process::Command::new("sh").arg("-c").arg(&line).output().unwrap();
    assert_eq!(out.status.code(), Some(255));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains(crate::hosts::BEYOND_FAILED), "{said}");
    // A resolver that answers every name (a proxy's made-up addresses, 198.18.0.0/15) has ssh reach somewhere: the
    // failure is then no unknown name, and only that it was beyond the first host is told.
    if std::net::ToSocketAddrs::to_socket_addrs(&("no-such-machine.invalid", 22)).is_ok_and(|mut found| found.next().is_some()) {
        eprintln!("no-such-machine.invalid has an address here: the resolver answers every name");
        return;
    }
    assert!(crate::hosts::explain_ssh("hub>no-such-machine.invalid", &said).starts_with("no machine named no-such-machine.invalid is known"), "{}", crate::hosts::explain_ssh("hub>no-such-machine.invalid", &said));
}

#[test]
fn a_greeting_before_the_mark_is_skipped() {
    let mut wire = b"Welcome to box!\nLast login: today\n".to_vec();
    wire.extend_from_slice(super::super::bridge::MARK);
    wire.extend(proto::encode_msg(&Msg::Ping));
    let mut reader = BufReader::new(std::io::Cursor::new(wire));
    assert!(skip_to_mark(&mut reader));
    assert!(matches!(proto::read_frame(&mut reader), Ok(Frame::Msg(Msg::Ping))));
    assert!(!skip_to_mark(&mut BufReader::new(std::io::Cursor::new(b"no mark here".to_vec()))));
}

#[test]
fn a_message_of_a_newer_side_is_left_alone() {
    let body = br#"{"t":"SomethingNew","x":1}"#;
    let mut wire = ((body.len() + 1) as u32).to_be_bytes().to_vec();
    wire.push(proto::KIND_MSG);
    wire.extend_from_slice(body);
    assert!(matches!(proto::read_frame(&mut std::io::Cursor::new(wire)), Ok(Frame::Msg(Msg::Unknown))));
}
