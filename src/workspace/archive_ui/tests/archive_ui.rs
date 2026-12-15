/// The weekend is the coming Saturday and next week its Monday, from any day.
#[test]
fn deferring_offers_the_coming_weekend_and_monday() {
    let base = crate::local_time::at(1_795_000_000, 0, 12);
    for ahead in 0..7 {
        let now = base + ahead * 86_400;
        let weekday = crate::local_time::weekday(now) as i32;
        let days = super::defer_days(now);
        let of = |name: &str| days.iter().find(|(n, _)| n.ends_with(name)).and_then(|(_, d)| *d).unwrap();
        let saturday = of("weekend");
        assert!((1..=7).contains(&saturday) && (weekday + saturday) % 7 == 6, "weekday {weekday}: {saturday}");
        let monday = of("Next week");
        assert!((1..=7).contains(&monday) && (weekday + monday) % 7 == 1, "weekday {weekday}: {monday}");
        assert_eq!(days.iter().any(|(n, _)| *n == "Next weekend"), weekday == 6 || weekday == 0);
    }
}

use super::Choice;
use crate::state::{ProjectState, State};
use crate::workspace::Workspace;
use gpui_kit::{AppContext as _, Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size};
use std::{os::unix::fs::PermissionsExt as _, path::Path, time::Duration};

/// A task whose agent (a stand-in for Claude Code that keeps a
/// transcript where Claude Code would) left a commit on no remote and a
/// new file: an archive that cannot be written leaves it as it was;
/// then it is archived (worktree and local branch gone, the file
/// there), and restored from origin with the commit and the file back,
/// the transcript under the new worktree's folder, the agent resuming
/// that same session and told what happened first.
///
/// `cargo test -- --ignored an_archived_task` after changing archive or restore.
#[gpui_kit::test]
#[ignore]
fn an_archived_task_comes_back_with_its_conversation(cx: &mut TestAppContext) {
    use crate::agent::HookEvent;
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-archived-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["bin", "out", "claude"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let sh = crate::testing::sh;
    sh(&dir, "git init -q --bare -b main remote.git; git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t
            echo one > f.txt; git add f.txt; git commit -qm base; git remote add origin ../remote.git; git push -q origin main; git fetch -q origin");
    let repo = dir.join("repo").canonicalize().unwrap();
    // Claude Code's stand-in: how it was started, a transcript under
    // its session's id where Claude Code keeps it, then what it is told.
    let claude = dir.join("bin/claude");
    std::fs::write(
        &claude,
        r#"#!/bin/sh
name=$(basename "$PWD")
echo "$@" >> "$OUT/$name.args"
id=""; prev=""
for a in "$@"; do case "$prev" in --session-id|--resume) id="$a";; esac; prev="$a"; done
d="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | sed 's/[^A-Za-z0-9]/-/g')"
mkdir -p "$d"
[ -f "$d/$id.jsonl" ] || printf '{"type":"assistant","message":{"content":[{"type":"text","text":"Made the form."}]}}\n' > "$d/$id.jsonl"
exec cat > "$OUT/$name.told"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();

    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let mut settings = crate::state::Settings { notifications: false, pr_status: false, fetch_minutes: 0, ..Default::default() };
    let env = [("CLAUDE_CONFIG_DIR", dir.join("claude")), ("OUT", dir.join("out"))].map(|(k, v)| (k.to_string(), v.display().to_string()));
    settings.agents = vec![crate::agents::Profile { command: claude.display().to_string(), env: env.into(), ..crate::agents::Profile::claude_code() }];
    crate::state::set_settings(settings);
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), None, None, window, cx)))
    });
    let step = |cx: &mut TestAppContext, act: &mut dyn FnMut(&mut Workspace, &mut gpui_kit::Window, &mut gpui_kit::Context<Workspace>)| {
        cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| act(w, window, cx))).unwrap();
        cx.run_until_parked();
    };
    let wait = |cx: &mut TestAppContext, what: &str, done: &mut dyn FnMut(&mut TestAppContext) -> bool| {
        for _ in 0..1500 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
            cx.executor().advance_clock(Duration::from_millis(10));
        }
        panic!("waited in vain for {what}");
    };
    let out = |path: &Path, what: &str| std::fs::read_to_string(dir.join("out").join(format!("{}.{what}", path.file_name().unwrap().to_string_lossy()))).unwrap_or_default();
    let task = |cx: &mut TestAppContext| workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| !t.main).map(|t| (t.path.clone(), t.branch.clone(), t.live.busy.is_some(), t.live.view.is_some())));

    step(cx, &mut |w, window, cx| w.create_task(0, "Fix login".into(), "Make the form.".into(), vec![String::new()], vec!["claude".into()], window, cx));
    let mut made = None;
    wait(cx, "the task", &mut |cx| {
        made = task(cx).filter(|t| !t.2 && t.3);
        made.is_some()
    });
    let (path, branch, ..) = made.unwrap();
    wait(cx, "its agent", &mut |_| !out(&path, "args").is_empty());
    let id = workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| !t.main).unwrap().sessions[0].id.clone().unwrap());
    sh(&path, "echo two >> f.txt; git commit -qam 'not pushed'; echo kept > new.txt");
    step(cx, &mut |w, _, cx| w.set_task_memo(&path, "Acme, jane@acme.example".into(), cx));

    // Nowhere to write it: nothing goes.
    std::fs::write(dir.join("a-file"), "").unwrap();
    step(cx, &mut |w, window, cx| {
        w.archive_dir = dir.join("a-file/archive");
        w.archive_task(&path, window, cx);
    });
    wait(cx, "the archive to fail", &mut |cx| task(cx).is_some_and(|t| !t.2));
    assert!(path.join("new.txt").is_file() && crate::git::branch_exists(&repo, &branch), "the worktree and its branch untouched");

    let archives = dir.join("archive");
    step(cx, &mut |w, window, cx| {
        w.archive_dir = archives.clone();
        w.archive_task(&path, window, cx);
    });
    wait(cx, "the task to be archived", &mut |cx| task(cx).is_none());
    assert!(!path.exists() && !crate::git::branch_exists(&repo, &branch), "its worktree and local branch gone");
    let listed = crate::archive::list(&archives);
    assert_eq!(listed.len(), 1);
    let meta = listed[0].meta.clone();
    assert_eq!((meta.title.as_str(), meta.prompt.as_str(), meta.said.as_deref()), ("Fix login", "Make the form.", Some("Made the form.")));
    assert_eq!((meta.unpushed.len(), meta.uncommitted.clone()), (1, vec!["new.txt".to_string()]));
    // Its note archived with it, one written on the archive over it.
    assert_eq!(meta.memo, "Acme, jane@acme.example");
    crate::archive::set_memo(&archives, &listed[0].file, Some("Acme: waits for logs")).unwrap();
    let listed = crate::archive::list(&archives);

    let item = listed[0].clone();
    step(cx, &mut |w, window, cx| w.restore_archived(item.clone(), Choice { pr: Some(None), on_branch: false, commits: true, changes: true, summary: false, branch: String::new() }, false, window, cx));
    let mut back = None;
    wait(cx, "the restored task", &mut |cx| {
        back = task(cx).filter(|t| !t.2 && t.3);
        back.is_some()
    });
    let (again, ..) = back.unwrap();
    assert_eq!(workspace.update(cx, |w, _| w.entry(&again).map(|e| e.memo.clone())), Some("Acme: waits for logs".to_string()), "the note it has now comes back");
    // On the branch it had, made again: the old worktree and branch went with the archive.
    let on = std::process::Command::new("git").args(["branch", "--show-current"]).current_dir(&again).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&on.stdout).trim(), branch, "the branch it had");
    // Asked again: the task that is here, not a second one writing the same archive.
    let mut asked = true;
    step(cx, &mut |w, window, cx| {
        w.restore_dialog(item.clone(), window, cx);
        asked = gpui_kit::component::WindowExt::has_active_dialog(window, cx);
    });
    assert!(!asked, "no Restore dialog for an archive whose task is here");
    let subject = std::process::Command::new("git").args(["log", "-1", "--format=%s"]).current_dir(&again).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&subject.stdout).trim(), "not pushed");
    assert_eq!(std::fs::read_to_string(again.join("new.txt")).unwrap(), "kept\n");
    let transcript = dir.join("claude/projects").join(crate::agents::claude::project_dir(&again)).join(format!("{id}.jsonl"));
    assert!(std::fs::read_to_string(&transcript).unwrap().contains("Made the form."), "the conversation under the new folder, by its id");
    // Its folder may be the one it had: what the agent wrote then is there too.
    wait(cx, "the agent to resume", &mut |_| out(&again, "args").contains(&format!("--resume {id}")));

    // It is up: the note goes in first.
    let up = HookEvent { task: again.clone(), agent: None, event: "SessionStart".into(), message: None, kind: None, file: None, said: None, replayed: None, session: Some(id.clone()), guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
    step(cx, &mut |w, window, cx| w.on_hook(up.clone(), window, cx));
    wait(cx, "the note to reach the agent", &mut |_| out(&again, "told").contains("comes in my next message"));
    let told = out(&again, "told");
    assert!(told.contains("archived on") && told.contains("no pull request") && told.contains("not pushed") && told.contains("applied again"), "{told}");

    // Deferred with its day come: it goes as Archive does and stays from the clean-up.
    let since = crate::state::now();
    step(cx, &mut |w, window, cx| w.archive_now(&again, Some(crate::archive::Deferred { since, until: Some(since) }), window, cx));
    wait(cx, "the task to be deferred", &mut |cx| task(cx).is_none());
    let listed = crate::archive::list(&archives);
    assert_eq!(listed.len(), 1, "in the place of the archive it came from");
    assert!(listed[0].deferred.is_some_and(|d| d.due(since)));
    assert_eq!(crate::archive::clean_up(&archives, 1, since + 86_400), 0, "a deferred task is not cleaned up");
    // Its day: back, paused, nothing started till it is opened.
    step(cx, &mut |w, window, cx| w.wake_deferred(window, cx));
    let mut woke = None;
    wait(cx, "the deferred task to come back", &mut |cx| {
        woke = task(cx).filter(|t| !t.2);
        woke.is_some()
    });
    let (woke, ..) = woke.unwrap();
    assert!(task(cx).is_some_and(|t| !t.3), "paused: no agent, no terminals");
    assert!(workspace.update(cx, |w, _| w.projects[0].tasks.iter().any(|t| t.woke.is_some())));
    assert!(crate::archive::list(&archives)[0].deferred.is_none(), "it does not come back twice");
    step(cx, &mut |w, window, cx| w.wake_deferred(window, cx));
    assert_eq!(workspace.update(cx, |w, _| w.projects[0].tasks.iter().filter(|t| !t.main).count()), 1);
    assert_eq!(std::fs::read_to_string(woke.join("new.txt")).unwrap(), "kept\n");
    // Opened: its agent resumes the conversation and is told what happened.
    step(cx, &mut |w, window, cx| w.switch(&woke, window, cx));
    wait(cx, "the agent to start", &mut |_| !out(&woke, "args").is_empty());
    assert!(out(&woke, "args").contains(&format!("--resume {id}")), "{}", out(&woke, "args"));
    let up = HookEvent { task: woke.clone(), agent: None, ..up.clone() };
    step(cx, &mut |w, window, cx| w.on_hook(up.clone(), window, cx));
    wait(cx, "the note to reach the agent", &mut |_| out(&woke, "told").contains("comes in my next message"));
    assert!(workspace.update(cx, |w, _| w.projects[0].tasks.iter().all(|t| t.woke.is_none())), "told once");

    step(cx, &mut |w, _, cx| {
        for view in w.views() {
            view.update(cx, |t, cx| t.shut_down_at_quit(cx));
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}
