use super::Workspace;
use crate::state::{ProjectState, State};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, ClipboardItem, Image, ImageFormat, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

/// An image pasted into New task is not text in its title: it goes with
/// the task, into its worktree's `.ideae/in/`, out of git. Text pasted is
/// still the input's.
#[gpui_kit::test]
fn an_image_pasted_into_new_task_goes_into_its_worktree(cx: &mut TestAppContext) {
    let _one = super::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("attached");
    crate::testing::new_repo(&dir, "echo one > f.txt; git add f.txt; git commit -qm base");
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, tickets: false, ..Default::default() });
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.new_task_dialog(0, window, cx))).unwrap();
    cx.run_until_parked();
    let png = Image { format: ImageFormat::Png, bytes: b"\x89PNG\r\n\x1a\nshot".to_vec(), id: 7 };
    std::fs::write(dir.join("error.log"), "boom").unwrap();
    let copied = format!("copy\nfile://{}", dir.join("error.log").display());
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        cx.write_to_clipboard(ClipboardItem::new_string("fix".into()));
        window.press(&crate::keys::key("ctrl-v"), cx);
        cx.write_to_clipboard(ClipboardItem::new_image(&png));
        window.press(&crate::keys::key("ctrl-v"), cx);
        // A file a file manager copied: attached too, not its link in the title.
        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
        window.press(&crate::keys::key("ctrl-v"), cx);
        window.press(&crate::keys::key("ctrl-enter"), cx);
    })
    .unwrap();
    let mut made = None;
    for _ in 0..500 {
        cx.run_until_parked();
        made = workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| !t.main && t.live.busy.is_none() && t.live.view.is_some()).map(|t| (t.title.clone(), t.path.clone())));
        if made.as_ref().is_some_and(|(_, path)| path.join(".ideae/in/image.png").is_file() && path.join(".ideae/in/error.log").is_file()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (title, path) = made.expect("the task made");
    assert_eq!(title, "fix", "text pasted is the title's, the image and the file are not");
    assert_eq!(std::fs::read(path.join(".ideae/in/image.png")).unwrap(), png.bytes, "the image in its worktree");
    assert_eq!(std::fs::read_to_string(path.join(".ideae/in/error.log")).unwrap(), "boom", "the file beside it");
    let status = std::process::Command::new("git").arg("-C").arg(&path).args(["status", "--porcelain"]).output().unwrap();
    assert!(String::from_utf8_lossy(&status.stdout).trim().is_empty(), "and out of git");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A ticket's key in New task's title: the ticket read with your token
/// gives the prompt its words and the task its pictures, a bug's screenshot
/// in its worktree's `.ideae/in/`; the prompt names it.
#[gpui_kit::test]
fn a_ticket_s_screenshot_goes_with_its_task(cx: &mut TestAppContext) {
    let _one = super::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("ticket-pictures");
    crate::testing::new_repo(&dir, "echo one > f.txt; git add f.txt; git commit -qm base");
    let repo = dir.join("repo").canonicalize().unwrap();
    let issue = r#"{"key":"DEV-5","fields":{"summary":"Login fails","status":{"name":"Open","statusCategory":{"key":"new"}},"description":"See the screenshot.","attachment":[{"filename":"shot.gif","mimeType":"image/gif","size":6,"content":"{base}/secure/attachment/1/shot.gif"}]}}"#;
    let jira = crate::integrations::http::fake::start(vec![("/rest/api/2/issue/DEV-5", 200, issue.into()), ("/secure/attachment/1/", 200, "GIF89a".into())]);
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
        std::env::set_var("IDEAE_TOKEN", "pat");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let entry = crate::layers::Entry {
        id: "acme".into(),
        kind: Some("jira".into()),
        url: Some(jira.base.clone()),
        keys: Some(vec!["DEV".into()]),
        auth: Some("token".into()),
        bound: Some(jira.base.clone()),
        ..Default::default()
    };
    crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, integrations: vec![entry], ..Default::default() });
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.new_task_dialog(0, window, cx))).unwrap();
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        cx.write_to_clipboard(ClipboardItem::new_string("DEV-5".into()));
        window.press(&crate::keys::key("ctrl-v"), cx);
    })
    .unwrap();
    // Read once typing pauses, its picture fetched after.
    let fetched = || jira.seen.lock().unwrap().iter().any(|(path, auth, _)| path.starts_with("/secure/attachment/1/") && auth == "Bearer pat");
    for _ in 0..500 {
        cx.executor().advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
        if fetched() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(fetched(), "its picture fetched with the token");
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press(&crate::keys::key("ctrl-enter"), cx);
    })
    .unwrap();
    let mut made = None;
    for _ in 0..500 {
        cx.run_until_parked();
        made = workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| !t.main && t.live.busy.is_none() && t.live.view.is_some()).map(|t| (t.title.clone(), t.prompt.clone(), t.path.clone())));
        if made.as_ref().is_some_and(|(_, _, path)| path.join(".ideae/in/shot.gif").is_file()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // SAFETY: one window at a time; no other test reads it.
    unsafe { std::env::remove_var("IDEAE_TOKEN") };
    let (title, prompt, path) = made.expect("the task made");
    assert_eq!(title, "DEV-5 Login fails");
    assert!(prompt.contains("See the screenshot."), "{prompt}");
    assert_eq!(std::fs::read(path.join(".ideae/in/shot.gif")).unwrap(), b"GIF89a", "its screenshot in its worktree");
    let _ = std::fs::remove_dir_all(&dir);
}
