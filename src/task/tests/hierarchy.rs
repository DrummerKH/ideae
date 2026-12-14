//! A declaration's marks of its kin in the window: found, drawn by their lines, followed through an edit, clicked.

use super::TaskView;
use crate::state::{ProjectState, State};
use crate::workspace::Workspace;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

/// A PHP class opened with no language server: its kin found by a
/// search, marked on the gutter; a method's mark with one place goes
/// there, the class's with three lists them.
#[gpui_kit::test]
fn a_class_s_marks_lead_to_its_kin(cx: &mut TestAppContext) {
    use gpui_kit::base::input::GutterEvent;
    use gpui_kit::component::WindowExt as _;
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    crate::grammars::register();
    let dir = std::env::temp_dir().join(format!("ideae-kin-marks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sh = |script: &str| assert!(std::process::Command::new("bash").arg("-ec").arg(script).current_dir(&dir).status().unwrap().success(), "{script}");
    sh(r#"git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t
        printf '<?php\nabstract class Base\n{\n    public function run(): void {}\n}\n' > Base.php
        printf '<?php\ninterface Named\n{\n    public function name(): string;\n}\n' > Named.php
        printf '<?php\nclass Middle extends Base implements Named\n{\n    public function run(): void {}\n    public function name(): string { return ""; }\n}\n' > Middle.php
        printf '<?php\nfinal class Leaf extends Middle\n{\n}\n' > Leaf.php
        git add .; git commit -qm base"#);
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, ..Default::default() });
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    let wait = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&mut TestAppContext) -> bool| {
        for _ in 0..1000 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain for {what}");
    };
    let files = |cx: &mut TestAppContext| task.read_with(cx, |t, _| t.files_tree.shared_files.read().unwrap().len());
    wait(cx, "the task's files", &|cx| files(cx) == 4);
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| {
            t.lsp_off = true;
            t.open_file_at(repo.join("Middle.php"), 0, 0, window, cx);
        })
    })
    .unwrap();
    let file_of = |cx: &mut TestAppContext, name: &str| {
        let path = repo.join(name);
        task.read_with(cx, |t, cx| t.tabs.iter().find_map(|tab| match &tab.kind {
            super::TabKind::File(f) if f.read(cx).path == path => Some(f.clone()),
            _ => None,
        }))
    };
    // A file is opened off the UI thread: its tab comes once it is read.
    wait(cx, "Middle.php open", &|cx| file_of(cx, "Middle.php").is_some());
    let middle = file_of(cx, "Middle.php").expect("Middle.php open");
    wait(cx, "the class's kin", &|cx| middle.read_with(cx, |f, _| f.kin.len() == 3));
    let kin = middle.read_with(cx, |f, _| f.kin.iter().map(|(line, k)| (*line, k.up.len(), k.down.len())).collect::<std::collections::BTreeSet<_>>());
    assert_eq!(kin, [(1, 2, 1), (3, 1, 0), (4, 1, 0)].into(), "the class: Base, Named, Leaf; run() Base's; name() Named's");
    // Their icons: the class extends a class and is extended; run() overrides a method; name() implements an interface's.
    let icon = |cx: &mut TestAppContext, line: u32| middle.read_with(cx, |f, _| super::hierarchy::icons(&f.kin[&line]).0);
    assert_eq!((icon(cx, 1), icon(cx, 3), icon(cx, 4)), ("side-icons/hierarchy-o-both.svg".into(), "side-icons/hierarchy-o-up.svg".into(), "side-icons/hierarchy-i-up.svg".into()));
    // run(): one place, opened.
    cx.update_window(handle.into(), |_, window, cx| middle.update(cx, |f, cx| f.on_gutter(&GutterEvent::Hierarchy(3), window, cx))).unwrap();
    wait(cx, "Base.php", &|cx| file_of(cx, "Base.php").is_some());
    let base = file_of(cx, "Base.php").unwrap();
    assert_eq!(base.read_with(cx, |f, cx| f.editor.read(cx).cursor_position().line), 3, "at its run()");
    assert!(!cx.update_window(handle.into(), |_, window, cx| window.has_active_dialog(cx)).unwrap(), "no list for one place");
    // The class's mark, drawn by its line, follows a line typed above it; clicked there: three places, listed.
    // Base.php took the preview's place: Middle.php opens anew, and reads its kin again.
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.open_file_at(repo.join("Middle.php"), 0, 0, window, cx))).unwrap();
    wait(cx, "Middle.php's kin again", &|cx| file_of(cx, "Middle.php").is_some_and(|f| f.read_with(cx, |f, _| f.kin.len() == 3)));
    let middle = file_of(cx, "Middle.php").expect("Middle.php open");
    let mark_on = |cx: &mut TestAppContext, row: usize| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find(("hierarchy-mark", row)).is_some()
        })
        .unwrap()
    };
    assert!(mark_on(cx, 1), "the class's mark on its line");
    cx.update_window(handle.into(), |_, window, cx| {
        middle.update(cx, |f, cx| {
            f.editor.update(cx, |e, cx| {
                e.set_cursor_position(gpui_kit::component::input::Position::new(0, 0), window, cx);
                e.insert("\n", window, cx);
            })
        })
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!mark_on(cx, 1) && mark_on(cx, 2), "moved down with its line");
    cx.update_window(handle.into(), |_, window, cx| window.click(("hierarchy-mark", 2usize), cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.update_window(handle.into(), |_, window, cx| window.has_active_dialog(cx)).unwrap(), "a list of the class's kin");
    // A declaration's line start retyped keeps its mark; its line deleted whole takes it away.
    let marks = |cx: &mut TestAppContext| middle.read_with(cx, |f, cx| f.editor.read(cx).hierarchy_marks());
    let replace = |cx: &mut TestAppContext, from: (u32, u32), to: (u32, u32), with: &'static str| {
        cx.update_window(handle.into(), |_, window, cx| {
            middle.update(cx, |f, cx| {
                f.editor.update(cx, |e, cx| {
                    use gpui_kit::component::input::{Position, RopeExt as _};
                    let range = e.text().position_to_offset(&Position::new(from.0, from.1))..e.text().position_to_offset(&Position::new(to.0, to.1));
                    e.set_selected_range(range, cx);
                    e.replace(with, window, cx);
                })
            })
        })
        .unwrap();
        cx.run_until_parked();
    };
    assert_eq!(marks(cx), 3);
    replace(cx, (2, 0), (2, 5), "class");
    assert_eq!(marks(cx), 3, "`class` retyped at the line's start");
    replace(cx, (4, 0), (5, 0), "");
    assert_eq!(marks(cx), 2, "run()'s line deleted");
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}
