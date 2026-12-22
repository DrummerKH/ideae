use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command};

/// Stands in for an agent: started again by the test below with a task
/// in its environment, it starts a system program in a session of its
/// own, whose environment macOS keeps back.
#[test]
#[ignore]
fn agent_with_a_background_sleep() {
    let mut command = Command::new("sleep");
    command.arg("30");
    // SAFETY: setsid in the child before exec, as a background shell does.
    unsafe { command.pre_exec(|| { libc::setsid(); Ok(()) }) };
    let _sleep = command.spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(30));
}

/// Under another name than this program's: what an ideae started is
/// another app's, and left alone.
fn agent(task: &str, socket: &str) -> Child {
    let stand_in = std::env::temp_dir().join(format!("stray-agent-{}", std::process::id()));
    // A copy (a clone on APFS: no time, no room), not a link: a symlink
    // keeps the program's name, and a hard link is the build's own file,
    // whose start waits on whatever watches the build's folder (seen at
    // half a minute on a Mac, with every process the tests started after it).
    let this = std::env::current_exe().unwrap();
    if !stand_in.exists() {
        std::fs::copy(&this, &stand_in).unwrap();
    }
    // The copy just written is still open for writing in a child another
    // test forked meanwhile, until that child execs: "Text file busy".
    let started = std::time::Instant::now();
    loop {
        let spawned = Command::new(&stand_in)
            .args(["--exact", "procs::stray_tests::agent_with_a_background_sleep", "--ignored"])
            .env(crate::agent::TASK_ENV, task)
            .env(crate::agent::SOCK_ENV, socket)
            .stdout(std::process::Stdio::null())
            .spawn();
        match spawned {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && started.elapsed() < std::time::Duration::from_secs(5) => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            spawned => return spawned.unwrap(),
        }
    }
}

/// An agent of `task` and its sleep, once it has started it. One that
/// ends before (macOS may stop a binary just built, run under a new
/// name, while it looks it over) is said and started again.
fn agent_and_sleep(task: &str, socket: &str) -> (Child, i32) {
    for _ in 0..3 {
        let mut agent = agent(task, socket);
        let started = std::time::Instant::now();
        loop {
            if let Some(pid) = super::pids().into_iter().find(|&p| super::ppid(p) == Some(agent.id() as i32) && super::running(p)) {
                return (agent, pid);
            }
            if let Ok(Some(status)) = agent.try_wait() {
                eprintln!("the stand-in agent ended before its sleep ({status}): started again");
                break;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(30), "the agent starts its sleep");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    panic!("the stand-in agent never started its sleep");
}

#[test]
fn the_session_is_never_a_tasks() {
    assert!(super::protected(1) && super::protected(0) && super::protected(-1));
    assert!(super::protected(std::process::id() as i32), "this process");
    let parent = super::ppid(std::process::id() as i32).unwrap();
    assert!(super::protected(parent), "and what started it");
}

fn gone(pid: i32) -> bool {
    let started = std::time::Instant::now();
    while super::running(pid) && started.elapsed() < std::time::Duration::from_secs(2) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    !super::running(pid)
}

#[test]
fn ends_the_tasks_strays_and_only_them() {
    let socket = format!("/tmp/ideae-test-{}.sock", std::process::id());
    /// Whatever the test finds, nothing it started stays.
    struct Started(Vec<i32>);
    impl Drop for Started {
        fn drop(&mut self) {
            for &pid in &self.0 {
                // SAFETY: kill only sends a signal, to what this test started.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
            let _ = std::fs::remove_file(std::env::temp_dir().join(format!("stray-agent-{}", std::process::id())));
        }
    }
    let mut started = Started(Vec::new());
    let mut take = |task: &str, socket: &str| {
        let (agent, sleep) = agent_and_sleep(task, socket);
        started.0.extend([agent.id() as i32, sleep]);
        (agent, sleep)
    };
    let ((mut ours, a), (mut left, b), (mut other_task, c), (mut other_app, d)) = (take("/t/a", &socket), take("/t/a", &socket), take("/t/b", &socket), take("/t/a", "elsewhere"));
    let sleeps = [a, b, c, d];

    // One agent is gone before its sleep is looked for again, as when a
    // task's terminals are ended first.
    let seen = super::task_processes(Some("/t/a"), &socket);
    assert!(seen.contains(&sleeps[0]) && seen.contains(&sleeps[1]), "a sleep goes by the agent that started it");
    let _ = left.kill();
    let _ = left.wait();
    // Its sleep is an orphan now, a child of whatever adopts orphans
    // (the user's systemd): that one is not the task's for it.
    let found = super::task_processes(Some("/t/a"), &socket);
    assert!(found.iter().all(|&p| !super::protected(p)), "nothing of the session in {found:?}");
    assert!(found.iter().all(|&p| super::ppid(p) != Some(1) || p == sleeps[1]), "only the orphan itself");
    let since = super::clock();
    // Started since, as a task's agent anew after a pause: not a stray.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let (mut anew, its_sleep) = take("/t/a", &socket);
    super::end_task_strays(Some("/t/a"), &socket, seen, since);

    assert!(ours.try_wait().unwrap().is_some() || gone(ours.id() as i32), "the task's agent is ended");
    assert!(gone(sleeps[0]), "and the sleep it started");
    assert!(gone(sleeps[1]), "and the sleep whose agent was gone already");
    assert!(anew.try_wait().unwrap().is_none() && super::running(its_sleep), "the agent started since lives on");
    assert!(other_task.try_wait().unwrap().is_none() && super::running(sleeps[2]), "another task's processes live on");
    assert!(other_app.try_wait().unwrap().is_none() && super::running(sleeps[3]), "another app's processes live on");
    drop(started);
    for child in [&mut ours, &mut anew, &mut other_task, &mut other_app] {
        let _ = child.wait();
    }
}
