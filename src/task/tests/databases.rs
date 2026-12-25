use super::{FileView, RightPane, TabKind, TaskView};
use crate::db::{config, fake, guard};
use crate::state::{ProjectState, State};
use crate::workspace::Workspace;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Bounds, Entity, Point, TestAppContext, Window, WindowBounds, WindowOptions, px, size};
use std::path::PathBuf;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

const APP: &str = "db-d-live-app";
const PEOPLE: &str = "db-t-live-app-people";

struct Run<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
}

impl Run<'_> {
    fn frame<R>(&mut self, then: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let given = self
            .cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                then(window, cx)
            })
            .unwrap();
        self.cx.run_until_parked();
        given
    }

    /// The server and the disk answer when they do: looked at until it is so.
    fn until(&mut self, what: &str, so: impl Fn(&mut Window, &mut App) -> bool) {
        let began = Instant::now();
        while !self.frame(&so) {
            assert!(began.elapsed() < Duration::from_secs(8), "never came: {what}");
            std::thread::sleep(Duration::from_millis(5));
            self.cx.executor().advance_clock(Duration::from_millis(50));
        }
    }

    fn there(&mut self, id: &'static str) {
        self.until(id, |window, _| window.try_find(id).is_some_and(|e| e.visible()));
    }

    fn click(&mut self, id: &'static str) {
        self.there(id);
        self.frame(|window, cx| window.click(id, cx));
    }
}

fn connection(id: &str, name: &str, port: u16, production: bool) -> config::Connection {
    serde_json::from_value(serde_json::json!({ "id": id, "name": name, "host": "127.0.0.1", "port": port, "user": "me", "production": production })).unwrap()
}

/// The app's own window on a throwaway repository with its Database panel open, two connections (`live` is
/// production, `dev` is not) to one stand-in server, and `q.sql` on `dev`.
struct Scene<'a> {
    run: Run<'a>,
    workspace: Entity<Workspace>,
    task: Entity<TaskView>,
    repo: PathBuf,
    port: u16,
    heard: fake::Heard,
    _one: [MutexGuard<'static, ()>; 2],
}

fn begin<'a>(cx: &'a mut TestAppContext, name: &str) -> Scene<'a> {
    let one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let lock = guard::TESTS.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    guard::lock_all();
    let dir = crate::testing::fresh(name);
    crate::testing::new_repo(&dir, "echo one > f.txt; echo 'SELECT rows 3' > q.sql; git add .; git commit -qm base");
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
        std::env::set_var("IDEAE_DB_PASSWORD", "secret");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, ..Default::default() });
    let (port, heard) = fake::serve_hearing();
    // Those of the tests before, in one process with this one.
    for c in config::list() {
        config::remove(&c.id);
    }
    config::put(connection("live", "Live", port, true));
    config::put(connection("dev", "Dev", port, false));
    config::remember(&repo.join("q.sql"), "dev", Some("app"));
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (window, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1500.), px(900.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    let mut run = Run { cx, window };
    let main = workspace.clone();
    run.frame(|window, cx| main.update(cx, |w, cx| w.open_main(0, window, cx)));
    let task: Entity<TaskView> = workspace.update(run.cx, |w, _| w.active_view().expect("the main checkout in view"));
    let panel = task.clone();
    run.frame(|_, cx| panel.update(cx, |t, cx| t.open_panel(RightPane::Database, cx)));
    Scene { run, workspace, task, repo, port, heard, _one: [one, lock] }
}

impl Scene<'_> {
    /// What the server was sent that `of` picks, in order.
    fn sent(&self, of: impl Fn(&str) -> bool) -> Vec<String> {
        self.heard.lock().unwrap().iter().filter(|s| of(s)).cloned().collect()
    }

    fn file(&mut self, of: impl Fn(&FileView) -> bool + Clone + 'static) -> Entity<FileView> {
        let task = self.task.clone();
        let find = move |cx: &App| task.read(cx).tabs.iter().find_map(|tab| match &tab.kind {
            TabKind::File(f) if of(f.read(cx)) => Some(f.clone()),
            _ => None,
        });
        let there = find.clone();
        self.run.until("the file's tab", move |_, cx| there(cx).is_some());
        self.run.frame(move |_, cx| find(cx).unwrap())
    }

    fn sql_file(&mut self) -> Entity<FileView> {
        let (task, path) = (self.task.clone(), self.repo.join("q.sql"));
        self.run.frame(|window, cx| task.update(cx, |t, cx| t.open_file(path, 1, window, cx)));
        let file = self.file(|f| f.path.ends_with("q.sql"));
        self.run.there("sql-run");
        file
    }

    /// `people` of `dev`, its rows read and its schema known.
    fn table(&mut self) -> Entity<FileView> {
        self.run.click("db-c-dev-arrow");
        self.run.click("db-d-dev-app-arrow");
        self.run.there("db-t-dev-app-people");
        self.run.frame(|window, cx| window.double_click("db-t-dev-app-people", cx));
        let file = self.file(FileView::is_table_tab);
        self.run.there("sql-add-row");
        file
    }

    /// `text` in the file, and the button `run` clicked.
    fn typed(&mut self, file: &Entity<FileView>, text: &str, run: &'static str) {
        self.idle(file);
        self.run.frame(|window, cx| file.update(cx, |f, cx| f.test_type(text, window, cx)));
        self.run.click(run);
    }

    /// Its Output has a line with `words`, and nothing runs.
    fn said(&mut self, file: &Entity<FileView>, words: &str) {
        let of = file.clone();
        self.run.until(words, |_, cx| {
            let (lines, ready) = of.read(cx).test_output();
            ready && lines.iter().any(|l| l.contains(words))
        });
    }

    /// Its buttons take a click: nothing runs.
    fn idle(&mut self, file: &Entity<FileView>) {
        let of = file.clone();
        self.run.until("nothing runs", |_, cx| !of.read(cx).sql_busy());
    }

    fn gone(&mut self, id: &'static str) {
        self.run.until(id, |window, _| window.try_find(id).is_none());
    }

    fn quiet(&mut self) {
        for _ in 0..10 {
            self.run.frame(|_, _| ());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// The Database panel and a table's tab in the app's own window, on a stand-in server: found, opened, paged, a
/// cell changed and taken back, saved to production after its question, and a connection's form.
#[gpui_kit::test]
#[ignore]
fn a_table_is_opened_read_and_changed(cx: &mut TestAppContext) {
    let Scene { mut run, workspace, task, port, heard, _one, .. } = begin(cx, "databases");

    // Production is listed under its own heading, and read without an unlock.
    run.there("db-group-production");
    run.click("db-c-live-arrow");
    run.click("db-d-live-app-arrow");
    run.there(PEOPLE);
    // The view's columns are one, and a click on a name only selects it.
    run.click(APP);
    run.there(PEOPLE);
    run.frame(|window, cx| {
        window.press("down", cx);
        window.press("right", cx);
    });
    run.there("db-t-live-app-recent");
    let selected = task.clone();
    run.frame(move |_, cx| assert_eq!(selected.read(cx).db_selected(), Some(PEOPLE), "the arrows go down the lines"));
    run.frame(|window, cx| window.double_click(PEOPLE, cx));
    run.there("sql-table");
    let of = task.clone();
    let file: Entity<FileView> = run.frame(|_, cx| {
        of.read(cx)
            .tabs
            .iter()
            .find_map(|tab| match &tab.kind {
                TabKind::File(f) if f.read(cx).is_table_tab() => Some(f.clone()),
                _ => None,
            })
            .expect("the table's tab")
    });
    let shown = file.clone();
    run.until("the first page", move |_, cx| shown.read(cx).test_result(cx).is_some_and(|r| r == (0, 500)));

    // The key is known, so cells can be changed.
    run.there("sql-add-row");
    // A cell changed and taken back by Escape: the table keeps nothing of it.
    let change = |run: &mut Run, text: &str, key: &str| {
        let f = file.clone();
        run.frame(|window, cx| f.update(cx, |f, cx| f.test_edit(0, 1, window, cx)));
        run.there("sql-cell-editor");
        run.frame(|window, cx| {
            window.input(text, cx);
            window.press(key, cx);
        });
        run.frame(|window, _| assert!(window.try_find("sql-cell-editor").is_none(), "{key} ends the edit"));
    };
    change(&mut run, "nobody", "escape");
    run.frame(|window, _| assert!(window.try_find("sql-edits-review").is_none(), "nothing to save"));
    change(&mut run, "Ann", "enter");

    // To production only after its question; Cancel sends nothing and keeps the change.
    let updates = || heard.lock().unwrap().iter().filter(|s| s.starts_with("UPDATE")).cloned().collect::<Vec<_>>();
    run.click("sql-edits-review");
    run.there("prod-statements");
    run.click("prod-unlock-cancel");
    run.until("the question gone", |window, _| window.try_find("prod-statements").is_none());
    assert_eq!(updates(), Vec::<String>::new());
    run.click("sql-edits-review");
    run.click("prod-unlock");
    run.until("the change written", |window, _| window.try_find("sql-edits-review").is_none());
    assert_eq!(updates(), ["UPDATE `people` SET `name` = 'Ann' WHERE `id` = 1"]);
    // One unlocked is locked by the click on its name; of two, the other stays as it is.
    guard::unlock("dev");
    guard::lock("live");
    assert_eq!(guard::unlocked().as_deref().map(|said| said.starts_with("Dev unlocked")), Some(true));
    guard::lock_all();

    // A condition over the rows: refused, the rows and what was typed stay; good, it is applied.
    let condition = |run: &mut Run, text: &str| {
        let f = file.clone();
        run.frame(|window, cx| f.update(cx, |f, cx| f.test_condition(text, window, cx)));
        run.frame(|window, cx| window.press("enter", cx));
    };
    condition(&mut run, "nosuch = 1");
    run.there("sql-where-said");
    let shown = file.clone();
    run.frame(move |_, cx| assert_eq!(shown.read(cx).test_result(cx), Some((0, 500)), "the rows of before"));
    condition(&mut run, "id > 0");
    run.there("sql-where-clear");
    assert!(heard.lock().unwrap().iter().any(|s| s == "SELECT * FROM `people` WHERE id > 0 ORDER BY 1 LIMIT 500 OFFSET 0"));
    run.click("sql-where-clear");
    run.until("the filter off", |window, _| window.try_find("sql-where-clear").is_none() && window.try_find("sql-count").is_some());

    // How many in all: when asked.
    run.click("sql-count");
    run.until("counted", |window, _| window.try_find("sql-count").is_none());
    assert!(heard.lock().unwrap().iter().any(|s| s == "SELECT COUNT(*) FROM `people`"));

    // The last page is not full, and still not all of the table.
    run.click("sql-page-next");
    let shown = file.clone();
    run.until("the second page", move |_, cx| shown.read(cx).test_result(cx).is_some_and(|r| r == (500, 200)));
    let shown = file.clone();
    run.frame(move |_, cx| assert!(shown.read(cx).test_partial(), "an export asks which rows"));

    // Search everywhere has the tables too, and opens them the same way.
    let main = workspace.clone();
    let everywhere = run.frame(|window, cx| main.update(cx, |w, cx| w.search_everywhere(window, cx)));
    let typed = everywhere.clone();
    run.until("the table among all else", move |_, cx| {
        typed.update(cx, |e, cx| e.query("peopl", cx));
        typed.read(cx).sections().iter().any(|(kind, names)| *kind == crate::everywhere::Tab::Tables && names == &["people"])
    });
    run.frame(|window, cx| window.close_dialog(cx));

    // A copy is a connection of its own, saved as it is.
    run.frame(|window, cx| super::sql_dialog::duplicate_dialog("dev", None, window, cx));
    run.click("sql-dialog-save");
    run.until("the form closed", |window, _| window.try_find("sql-dialog-save").is_none());
    let names: Vec<(String, bool)> = config::list().into_iter().map(|c| (c.name, c.production)).collect();
    assert_eq!(names, [("Dev".to_string(), false), ("Dev copy".to_string(), false), ("Live".to_string(), true)]);

    // The form: what Test says moves no button, and what was typed is not lost to an Escape.
    run.frame(|window, cx| super::sql_dialog::connection_dialog(None, None, window, cx));
    run.there("sql-test");
    let url = format!("mysql://me:secret@127.0.0.1:{port}/app");
    run.frame(|window, cx| window.input(&url, cx));
    // The form comes in with a slide: its place is where it ends.
    let mut place = run.frame(|window, _| window.find("sql-test").bounds());
    for _ in 0..40 {
        run.cx.executor().advance_clock(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(10));
        place = run.frame(|window, _| window.find("sql-test").bounds());
    }
    let asked = || heard.lock().unwrap().iter().filter(|s| *s == "SELECT VERSION()").count();
    let before = asked();
    run.click("sql-test");
    run.until("the server asked what it is", |_, _| asked() > before);
    run.frame(|_, _| ());
    assert_eq!(run.frame(|window, _| window.find("sql-test").bounds()), place);
    run.frame(|window, cx| window.press("escape", cx));
    run.there("sql-test");
}

/// A `.sql` file: what runs of it, what is asked first, what a failure leaves, and what is said of all of it.
#[gpui_kit::test]
#[ignore]
fn a_file_s_statements_run_in_its_window(cx: &mut TestAppContext) {
    let mut scene = begin(cx, "sql-file");
    let file = scene.sql_file();
    let results = |scene: &mut Scene, file: &Entity<FileView>| scene.run.frame(|_, cx| file.read(cx).test_results(cx));

    // The statement at the cursor alone; it connects by itself.
    scene.typed(&file, "SELECT rows 3;\nSELECT rows 4;", "sql-run");
    scene.said(&file, "3 rows");
    assert_eq!(scene.sent(|s| s.starts_with("SELECT rows")), ["SELECT rows 3"]);
    assert_eq!(results(&mut scene, &file).0.iter().map(|r| r.1).collect::<Vec<_>>(), [3]);

    // The whole file is asked about, and stops at the first that fails: shown in Output.
    scene.typed(&file, "SELECT rows 5;\nnonsense;\nSELECT rows 6;", "sql-run-file");
    scene.run.click("sql-file-cancel");
    scene.gone("sql-file-run");
    assert_eq!(scene.sent(|s| s == "SELECT rows 5").len(), 0);
    scene.run.click("sql-run-file");
    scene.run.click("sql-file-run");
    scene.said(&file, "error in your SQL syntax");
    assert_eq!(scene.sent(|s| s == "nonsense" || s.ends_with("rows 5") || s.ends_with("rows 6")), ["SELECT rows 5", "nonsense"]);
    assert!(!results(&mut scene, &file).1, "the failure is in view, not the rows before it");

    // A parameter's value is asked, and kept for the next time.
    scene.typed(&file, "SELECT rows :n", "sql-run");
    scene.run.there("sql-params-run");
    scene.run.frame(|window, cx| window.input("7", cx));
    scene.run.click("sql-params-run");
    scene.said(&file, "7 rows");
    scene.run.click("sql-run");
    scene.run.click("sql-params-run");
    let of = scene.heard.clone();
    scene.run.until("run again with the same value", |_, _| of.lock().unwrap().iter().filter(|s| *s == "SELECT rows 7").count() == 2);

    // With no WHERE it is asked first.
    scene.typed(&file, "UPDATE t SET a = 1", "sql-run");
    scene.run.click("sql-every-cancel");
    scene.gone("sql-every-run");
    scene.quiet();
    assert_eq!(scene.sent(|s| s.starts_with("UPDATE")).len(), 0);
    scene.run.click("sql-run");
    scene.run.click("sql-every-run");
    scene.said(&file, "3 rows affected");
    assert_eq!(scene.sent(|s| s.starts_with("UPDATE")), ["UPDATE t SET a = 1"]);

    scene.typed(&file, "SELECT rows 2", "sql-explain");
    scene.said(&file, "EXPLAIN SELECT rows 2");
    assert_eq!(scene.sent(|s| s.starts_with("EXPLAIN")), ["EXPLAIN SELECT rows 2"]);

    // Stopped, it says so, and the next one runs.
    scene.typed(&file, "SELECT sleep", "sql-run");
    let of = scene.heard.clone();
    scene.run.until("it runs", |_, _| of.lock().unwrap().iter().any(|s| s == "SELECT sleep"));
    scene.run.click("sql-stop");
    scene.said(&file, "Stopped");

    // A pinned result stays by the next one, and says where it is from once the file is elsewhere.
    scene.typed(&file, "SELECT rows 8", "sql-run");
    scene.said(&file, "8 rows");
    scene.run.frame(|_, cx| file.update(cx, |f, _| f.test_pin(0)));
    scene.typed(&file, "SELECT rows 9", "sql-run");
    scene.said(&file, "9 rows");
    assert_eq!(results(&mut scene, &file).0.iter().map(|r| r.1).collect::<Vec<_>>(), [8, 9]);

    // Dropped while nothing ran: made again, and said.
    scene.typed(&file, "SELECT last", "sql-run");
    scene.said(&file, "SELECT last");
    scene.typed(&file, "SELECT rows 11", "sql-run");
    scene.said(&file, "11 rows");
    scene.said(&file, "had dropped: connected again");

    scene.run.click("sql-history-tab");
    scene.run.there("sql-results");
}

/// Manual transactions: what waits for Commit is not lost by a click, and production asks for the Commit too.
#[gpui_kit::test]
#[ignore]
fn a_transaction_waits_for_its_commit(cx: &mut TestAppContext) {
    let mut scene = begin(cx, "sql-transaction");
    let file = scene.sql_file();
    let is = |scene: &mut Scene, wanted: (bool, bool)| {
        let of = file.clone();
        scene.run.until(&format!("{wanted:?}"), |_, cx| of.read(cx).test_transaction() == wanted && of.read(cx).test_output().1);
    };
    let ends = |s: &str| matches!(s, "COMMIT" | "ROLLBACK");
    scene.typed(&file, "SELECT rows 1", "sql-run");
    scene.said(&file, "1 row");
    scene.run.click("sql-tx-mode");
    is(&mut scene, (true, false));
    scene.typed(&file, "UPDATE t SET a = 1 WHERE b = 1", "sql-run");
    is(&mut scene, (true, true));
    // Neither auto-commit nor another connection takes it away.
    scene.run.click("sql-tx-mode");
    scene.said(&file, "Commit or roll back first");
    scene.run.frame(|window, cx| file.update(cx, |f, cx| f.choose_connection("live".into(), window, cx)));
    scene.said(&file, "another connection would lose them");
    is(&mut scene, (true, true));
    assert_eq!(scene.sent(ends), Vec::<String>::new());
    scene.run.click("sql-rollback");
    is(&mut scene, (true, false));
    scene.run.click("sql-run");
    is(&mut scene, (true, true));
    scene.run.click("sql-commit");
    is(&mut scene, (true, false));
    assert_eq!(scene.sent(ends), ["ROLLBACK", "COMMIT"]);

    // On production, locked again with a change open: the Commit asks, and Cancel leaves it open.
    scene.run.frame(|window, cx| file.update(cx, |f, cx| f.choose_connection("live".into(), window, cx)));
    scene.said(&file, "Connected");
    scene.run.click("sql-production");
    scene.run.click("prod-unlock");
    scene.gone("prod-unlock");
    assert!(guard::is_open("live"));
    let manual = scene.run.frame(|_, cx| file.read(cx).test_transaction().0);
    if !manual {
        scene.run.click("sql-tx-mode");
    }
    is(&mut scene, (true, false));
    scene.run.click("sql-run");
    is(&mut scene, (true, true));
    scene.run.click("sql-production");
    assert!(!guard::is_open("live"), "a click on the mark locks it");
    scene.run.click("sql-commit");
    scene.run.click("prod-unlock-cancel");
    scene.gone("prod-unlock");
    scene.quiet();
    is(&mut scene, (true, true));
    // A session turned read-only or back ends what is open with a ROLLBACK of its own: the Commits tell.
    let commits = |s: &str| s == "COMMIT";
    assert_eq!(scene.sent(commits).len(), 1);
    scene.run.click("sql-commit");
    scene.run.click("prod-unlock");
    is(&mut scene, (true, false));
    assert_eq!(scene.sent(commits).len(), 2);
    let all = scene.sent(|_| true);
    let last = |of: &str| all.iter().rposition(|s| s.starts_with(of)).unwrap();
    assert!(!all[last("UPDATE")..last("COMMIT")].iter().any(|s| s == "ROLLBACK"), "what waited is what was committed");
}

/// Cells, rows and files of a table that is not production.
#[gpui_kit::test]
#[ignore]
fn rows_are_added_deleted_imported_and_exported(cx: &mut TestAppContext) {
    use crate::db::export::Format;
    let mut scene = begin(cx, "sql-rows");
    let file = scene.table();
    let changes = |s: &str| ["START", "UPDATE", "INSERT", "DELETE", "COMMIT", "ROLLBACK"].iter().any(|w| s.starts_with(w));
    let edit = |scene: &mut Scene, row: usize, col: usize, text: &str| {
        scene.run.frame(|window, cx| file.update(cx, |f, cx| f.test_edit(row, col, window, cx)));
        scene.run.there("sql-cell-editor");
        scene.run.frame(|window, cx| {
            window.input(text, cx);
            window.press("enter", cx);
        });
    };

    // Discarded, nothing is left of it, a row to delete among it.
    edit(&mut scene, 0, 1, "nobody");
    scene.run.frame(|_, cx| file.update(cx, |f, cx| f.test_delete_row(1, cx)));
    scene.run.click("sql-edits-discard");
    scene.gone("sql-edits-review");

    // Shown before it is saved; Cancel sends nothing.
    edit(&mut scene, 0, 1, "Ann");
    scene.run.frame(|_, cx| file.update(cx, |f, cx| f.test_delete_row(1, cx)));
    scene.run.click("sql-edits-review");
    scene.run.click("sql-review-cancel");
    scene.gone("sql-review-apply");
    scene.quiet();
    assert_eq!(scene.sent(changes), Vec::<String>::new());
    scene.run.click("sql-edits-review");
    scene.run.click("sql-review-apply");
    scene.gone("sql-edits-review");
    assert_eq!(scene.sent(changes), ["START TRANSACTION", "DELETE FROM `people` WHERE `id` = 2", "UPDATE `people` SET `name` = 'Ann' WHERE `id` = 1", "COMMIT"]);

    // Refused by the server, the change still waits, to be put right.
    scene.heard.lock().unwrap().clear();
    edit(&mut scene, 2, 1, "boom");
    scene.run.click("sql-edits-review");
    scene.run.click("sql-review-apply");
    scene.said(&file, "Nothing was saved");
    assert_eq!(scene.sent(changes).last().map(String::as_str), Some("ROLLBACK"));
    assert!(scene.run.frame(|_, cx| file.read(cx).sql_holds(cx)));
    scene.run.click("sql-output");
    scene.run.frame(|window, cx| window.click(("sql-result", 0usize), cx));
    scene.run.click("sql-edits-discard");
    scene.gone("sql-edits-review");

    // An added row: what is typed goes in, and the page is read again for the key it got.
    scene.heard.lock().unwrap().clear();
    scene.run.click("sql-add-row");
    scene.run.there("sql-cell-editor");
    scene.run.frame(|window, cx| {
        window.input("900", cx);
        window.press("enter", cx);
    });
    scene.said(&file, "Connected");
    scene.run.click("sql-edits-review");
    scene.run.click("sql-review-apply");
    let of = scene.heard.clone();
    scene.run.until("the page read again", |_, _| of.lock().unwrap().iter().any(|s| s.starts_with("SELECT * FROM `people`")));
    assert_eq!(scene.sent(changes), ["START TRANSACTION", "INSERT INTO `people` (`id`) VALUES (900)", "COMMIT"]);
    scene.run.there("sql-page-next");

    // A file whose columns the table does not have is not begun; a good one goes in, and its rows are shown.
    let csv = scene.repo.join("in.csv");
    std::fs::write(&csv, "id,nosuch\n1,2\n").unwrap();
    let (f, path) = (file.clone(), csv.clone());
    scene.run.frame(|window, cx| f.update(cx, |f, cx| f.test_import("people", path, window, cx)));
    scene.said(&file, "people has no column nosuch");
    std::fs::write(&csv, "ID,Name\n901,Zoë\n902,\n").unwrap();
    scene.heard.lock().unwrap().clear();
    let f = file.clone();
    scene.run.frame(|window, cx| f.update(cx, |f, cx| f.test_import("people", csv, window, cx)));
    scene.run.click("sql-import-go");
    scene.said(&file, "Imported 2 rows into people");
    assert_eq!(scene.sent(changes), ["START TRANSACTION", "INSERT INTO `people` (`id`, `name`) VALUES ('901', 'Zoë'), ('902', NULL)", "COMMIT"]);
    let of = scene.heard.clone();
    scene.run.until("its rows read again", |_, _| of.lock().unwrap().iter().any(|s| s.starts_with("SELECT * FROM `people`")));
    scene.run.there("sql-page-next");

    // The page there, or the table whole: asked, as they differ.
    scene.run.frame(|_, cx| file.update(cx, |f, cx| f.test_copy(Format::Csv, cx)));
    scene.said(&file, "Copied as CSV");
    let copied = scene.run.cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert_eq!((copied.lines().next(), copied.lines().count()), (Some("id,name"), 501));
    for (button, lines, name) in [("sql-export-loaded", 501, "page.csv"), ("sql-export-all", 701, "all.csv")] {
        scene.run.frame(|window, cx| file.update(cx, |f, cx| f.test_save(Format::Csv, window, cx)));
        scene.run.click(button);
        let to = scene.repo.join(name);
        let chosen = to.clone();
        scene.run.cx.simulate_new_path_selection(move |_| Some(chosen));
        let written = to.clone();
        scene.run.until(name, move |_, _| written.exists());
        assert_eq!(std::fs::read_to_string(&to).unwrap().lines().count(), lines, "{name}");
        scene.said(&file, name);
    }
}

/// A CSV file into a table nobody opened yet: its tab reads it meanwhile, and the number of its rows is asked anew.
#[gpui_kit::test]
#[ignore]
fn a_file_is_imported_from_the_panel(cx: &mut TestAppContext) {
    let mut scene = begin(cx, "sql-import-panel");
    let csv = scene.repo.join("in.csv");
    std::fs::write(&csv, "id,name\n901,Zoë\n").unwrap();
    let task = scene.task.clone();
    scene.run.frame(|window, cx| task.update(cx, |t, cx| t.db_import(("dev".into(), "app".into(), "people".into()), window, cx)));
    let file = scene.file(FileView::is_table_tab);
    scene.run.there("sql-add-row");
    scene.run.click("sql-count");
    scene.gone("sql-count");
    scene.idle(&file);
    scene.run.cx.simulate_path_prompt_response(move |_| Some(vec![csv]));
    scene.run.click("sql-import-go");
    scene.said(&file, "Imported 1 rows into people");
    scene.run.there("sql-count");
}

/// A connection changed, made a development one, and removed: each asked where it matters.
#[gpui_kit::test]
#[ignore]
fn a_connection_is_changed_and_removed_on_a_word(cx: &mut TestAppContext) {
    let mut scene = begin(cx, "sql-connections");
    let names = || config::list().into_iter().map(|c| c.name).collect::<Vec<_>>();
    // The panel follows a new name; Cancel changes nothing.
    for (button, name) in [("sql-dialog-cancel", "Dev"), ("sql-dialog-save", "Devel")] {
        scene.run.frame(|window, cx| super::sql_dialog::connection_dialog(Some("dev".into()), None, window, cx));
        scene.run.there("sql-dialog-save");
        scene.run.frame(|window, cx| {
            window.press(crate::keys::label("ctrl-a").to_lowercase().replace('+', "-").as_str(), cx);
            window.input("Devel", cx);
        });
        scene.run.click(button);
        scene.gone("sql-dialog-save");
        assert_eq!(names(), [name, "Live"]);
    }
    // Unlocked and removed, it is locked again with it: nothing of its name stays open.
    guard::unlock("live");
    scene.run.frame(|window, cx| super::sql_dialog::remove_connection("live", window, cx));
    scene.quiet();
    assert_eq!(names(), ["Devel", "Live"], "asked first");
    scene.run.frame(|window, cx| window.press("escape", cx));
    scene.quiet();
    assert_eq!(names(), ["Devel", "Live"]);
    assert!(guard::is_open("live"));
    scene.run.there("db-c-live");
    scene.run.frame(|window, cx| super::sql_dialog::remove_connection("live", window, cx));
    scene.quiet();
    scene.run.frame(|window, cx| window.press("enter", cx));
    scene.gone("db-c-live");
    assert_eq!(names(), ["Devel"]);
    assert!(!guard::is_open("live"));
}

/// The title bar's word: a click on the only one locks it, of several each is locked by itself or all at once.
#[gpui_kit::test]
fn the_title_bar_locks_one_or_all(cx: &mut TestAppContext) {
    struct Bar;
    impl gpui_kit::Render for Bar {
        fn render(&mut self, window: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement as _, Styled as _};
            let _ = window;
            gpui_kit::div().size_full().children(super::sql_guard::unlocked_button(cx))
        }
    }
    let _lock = guard::TESTS.lock().unwrap_or_else(|e| e.into_inner());
    guard::lock_all();
    cx.update(gpui_kit::init);
    let (window, _) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(600.), px(400.)) };
        gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() }, cx, |_, cx| cx.new(|_| Bar))
    });
    let mut run = Run { cx, window };
    let open = || guard::opened().into_iter().map(|o| o.id).collect::<Vec<_>>();
    run.frame(|window, _| assert!(window.try_find("production-unlocked").is_none(), "nothing open, nothing said"));
    guard::unlock("one");
    run.click("production-unlocked");
    assert_eq!(open(), Vec::<String>::new());
    let choose = |run: &mut Run, downs: usize| {
        run.click("production-unlocked");
        run.frame(|window, cx| {
            for _ in 0..downs {
                window.press("down", cx);
            }
            window.press("enter", cx);
        });
    };
    guard::unlock("one");
    guard::unlock("two");
    guard::unlock("three");
    let first = open()[0].clone();
    choose(&mut run, 1);
    assert_eq!((open().len(), open().contains(&first)), (2, false), "that one alone");
    choose(&mut run, 3);
    assert_eq!(open(), Vec::<String>::new(), "Lock all");
}

/// A query its agent asks for: run, declined, one at a time, and production unlocked for that task alone.
#[gpui_kit::test]
#[ignore]
fn an_agent_s_query_waits_for_a_word(cx: &mut TestAppContext) {
    use crate::db::for_agents::Target;
    let mut scene = begin(cx, "sql-agents");
    for id in ["dev", "live"] {
        config::put(config::Connection { agents: true, ..config::find(id).unwrap() });
    }
    let ask = |scene: &mut Scene, ids: &[&str], sql: &str| {
        let targets = ids.iter().map(|id| Target { connection: config::find(id).unwrap(), database: None }).collect();
        let (answer, told) = async_channel::bounded(1);
        let (task, sql) = (scene.task.clone(), sql.to_string());
        let taken = scene.run.frame(|window, cx| task.update(cx, |t, cx| t.ask_db(super::DbAsk::new(targets, sql, answer, None), true, window, cx).is_ok()));
        (taken, told)
    };
    let answer = |scene: &mut Scene, run: bool, left_out: &[usize]| {
        let task = scene.task.clone();
        scene.run.frame(|_, cx| task.update(cx, |t, cx| t.test_answer_db(run, left_out, cx)));
    };
    let hear = |scene: &mut Scene, told: &async_channel::Receiver<crate::mcp::Answer>| {
        let given = std::cell::RefCell::new(None);
        scene.run.until("the agent told", |_, _| {
            *given.borrow_mut() = told.try_recv().ok();
            given.borrow().is_some()
        });
        given.into_inner().unwrap()
    };

    let (taken, told) = ask(&mut scene, &["dev"], "SELECT rows 2");
    assert!(taken && scene.sent(|s| s == "SELECT rows 2").is_empty(), "nothing before the word");
    let (another, _) = ask(&mut scene, &["dev"], "SELECT rows 3");
    assert!(!another, "one question at a time");
    answer(&mut scene, true, &[]);
    let said = hear(&mut scene, &told);
    assert!(!said.error && said.text.contains("9007199254740993"), "{}", said.text);

    let (_, told) = ask(&mut scene, &["dev"], "SELECT rows 4");
    answer(&mut scene, false, &[]);
    assert!(hear(&mut scene, &told).error);
    assert!(scene.sent(|s| s == "SELECT rows 4").is_empty());

    // Closed to agents while it waited: it does not run.
    let (_, told) = ask(&mut scene, &["dev"], "SELECT rows 5");
    config::put(config::Connection { agents: false, ..config::find("dev").unwrap() });
    answer(&mut scene, true, &[]);
    assert!(hear(&mut scene, &told).error);
    assert!(scene.sent(|s| s == "SELECT rows 5").is_empty());
    config::put(config::Connection { agents: true, ..config::find("dev").unwrap() });

    // One left out is told as such; production's lock stays for everything but this.
    let (_, told) = ask(&mut scene, &["dev", "live"], "SELECT rows 6");
    answer(&mut scene, true, &[0]);
    let said = hear(&mut scene, &told);
    assert!(!said.error && said.text.contains("left it out"), "{}", said.text);
    assert_eq!(scene.sent(|s| s == "SELECT rows 6").len(), 1);
    assert!(!guard::is_open("live"));
}

/// Redis in the panel: only databases with keys, the keys under their folders, read on, looked for on the server; a
/// key's own tab, changed with production's question before it, and gone.
#[gpui_kit::test]
#[ignore]
fn redis_keys_are_found_read_and_changed(cx: &mut TestAppContext) {
    use crate::db::fake_redis::{self, Held};
    use std::collections::BTreeMap;
    let mut scene = begin(cx, "redis-keys");
    let (port, data) = fake_redis::serve();
    {
        let mut data = data.lock().unwrap();
        (1..=1200).for_each(|n| data.put(1, format!("item:{n:04}"), fake_redis::text("x"), None));
        data.put(1, "user:1", fake_redis::text("Ann"), Some(7_500_000));
        data.put(1, "user:2", Held::Hash(BTreeMap::from([(b"name".to_vec(), b"Bob".to_vec())])), None);
    }
    let mut cache = connection("cache", "Cache", port, true);
    (cache.driver, cache.tls.mode, cache.user) = (config::Driver::Redis, config::TlsMode::Off, String::new());
    scene.run.frame(|_, _| config::put(cache));
    let heard = |of: &str| data.lock().unwrap().heard.iter().filter(|h| h.starts_with(of)).count();

    // One database of the four has keys; the others are one line.
    scene.run.click("db-c-cache-arrow");
    scene.run.there("db-d-cache-1");
    scene.run.there("db-s-cache");
    scene.gone("db-d-cache-0");
    scene.run.click("db-d-cache-1-arrow");
    scene.run.there("db-f-cache-1-item:");
    scene.gone("db-f-cache-1-user:");
    scene.run.click("db-m-cache-1");
    scene.run.there("db-f-cache-1-user:");
    scene.gone("db-m-cache-1");
    scene.run.click("db-f-cache-1-user:-arrow");
    scene.run.there("db-t-cache-1-user:2");

    // A pattern goes to the server, once typing pauses; closed folders do not hide what it finds.
    scene.run.click("db-f-cache-1-user:-arrow");
    scene.gone("db-t-cache-1-user:1");
    scene.run.click("db-search");
    scene.run.frame(|window, cx| window.input("user:*", cx));
    scene.run.there("db-t-cache-1-user:1");
    assert_eq!(heard("SCAN 0 MATCH user:*"), 1);
    scene.run.frame(|window, cx| window.double_click("db-t-cache-1-user:1", cx));

    // Its tab has its real name, its type and time to live, and no SQL.
    let file = scene.file(|f| f.key().is_some());
    let task = scene.task.clone();
    let titles = scene.run.frame(|_, cx| task.read(cx).tab_titles());
    assert!(titles.iter().any(|t| t == "user:1"), "{titles:?}");
    let key = scene.run.frame(|_, cx| file.read(cx).key().unwrap().clone());
    let told = |scene: &mut Scene, kind: &str, held: &[&str]| {
        let (key, wanted) = (key.clone(), (kind.to_string(), held.iter().map(|h| h.to_string()).collect::<Vec<_>>()));
        scene.run.until(&format!("{wanted:?}"), move |_, cx| key.read(cx).test_told().as_ref() == Some(&wanted));
    };
    told(&mut scene, "string", &["Ann"]);
    scene.run.there("key-text");
    scene.gone("sql-where");
    scene.gone("sql-bar");

    // To locked production only after its question.
    let typed = |scene: &mut Scene, text: &str| {
        scene.run.frame(|window, cx| key.update(cx, |k, cx| k.test_select(window, cx)));
        scene.run.frame(|window, cx| window.input(text, cx));
    };
    let now = || data.lock().unwrap().text(1, "user:1");
    typed(&mut scene, "Eve");
    scene.run.click("key-save");
    scene.run.there("prod-statements");
    scene.run.click("prod-unlock-cancel");
    scene.gone("prod-unlock");
    scene.quiet();
    assert_eq!((now().as_deref(), heard("SET")), (Some("Ann"), 0));
    assert!(scene.run.frame(|_, cx| file.read(cx).sql_holds(cx)), "what was typed is kept");
    scene.run.click("key-save");
    scene.run.click("prod-unlock");
    scene.gone("key-save");
    assert_eq!(now().as_deref(), Some("Eve"));
    told(&mut scene, "string", &["Eve"]);
    assert_eq!(scene.run.frame(|_, cx| key.read(cx).test_ttl()), Some(7_500_000), "it lives as long as it did");

    // Changed by another meanwhile: not written over, and said.
    data.lock().unwrap().put(1, "user:1", fake_redis::text("another's"), None);
    typed(&mut scene, "mine");
    scene.run.click("key-save");
    scene.run.there("key-said");
    assert!(scene.run.frame(|_, cx| key.read(cx).test_said()).unwrap().contains("changed on the server"));
    assert_eq!(now().as_deref(), Some("another's"));
    scene.run.click("key-revert");
    scene.run.click("key-refresh");
    told(&mut scene, "string", &["another's"]);

    // How long it lives.
    scene.run.click("key-ttl");
    scene.run.there("key-ttl-save");
    scene.run.frame(|window, cx| {
        window.input("2h", cx);
        window.press("enter", cx);
    });
    let ttl = key.clone();
    scene.run.until("two hours", move |_, cx| ttl.read(cx).test_ttl() == Some(7_200_000));

    // Deleted after a question, unlocked as it is; its line goes too.
    scene.run.click("key-delete");
    scene.run.frame(|_, _| ());
    assert!(now().is_some(), "asked first");
    scene.run.until("the question", |window, _| window.try_find("alert-dialog-ok").is_some() || window.try_find("ok").is_some());
    scene.run.frame(|window, cx| window.press("enter", cx));
    scene.run.there("key-gone");
    assert_eq!(now(), None);
    scene.run.click("db-search");
    scene.run.click("db-f-cache-1-user:-arrow");
    scene.run.there("db-t-cache-1-user:2");
    scene.gone("db-t-cache-1-user:1");
}

/// A connection chosen for some projects is out of the way in the others, and one line from it.
#[gpui_kit::test]
#[ignore]
fn a_connection_of_another_project_is_behind_a_line(cx: &mut TestAppContext) {
    use crate::db::seen::{Project, Seen};
    let mut scene = begin(cx, "seen");
    let (task, repo) = (scene.task.clone(), scene.repo.clone());
    // Another project, known to the app but not opened.
    let main = scene.workspace.clone();
    scene.run.frame(|_, cx| main.update(cx, |w, _| w.tell_what_is_hidden()));
    assert_eq!(crate::db::seen::projects().iter().map(|p: &Project| p.path.clone()).collect::<Vec<_>>(), [repo.clone()]);
    scene.run.there("db-c-live");
    scene.gone("db-others");

    // In the form: some projects, none marked is refused, then this one.
    scene.run.frame(|_, _| config::put(config::Connection { seen: Seen::Projects(vec!["/elsewhere".into()]), ..config::find("live").unwrap() }));
    scene.run.there("db-c-live");
    scene.run.frame(|window, cx| super::sql_dialog::connection_dialog(Some("live".into()), None, window, cx));
    scene.run.there("sql-seen-everywhere");
    scene.run.click("sql-seen-everywhere");
    scene.run.click("sql-dialog-save");
    scene.gone("sql-dialog-save");
    assert_eq!(config::find("live").unwrap().seen, Seen::Everywhere);

    // Of a project that is there and is not this one.
    let mut known = vec![Project { path: repo.clone(), name: "repo".into(), space: None }, Project { path: "/shop".into(), name: "shop".into(), space: None }];
    let tasks = std::collections::HashMap::from([(repo.clone(), crate::db::seen::Place { project: Some(repo), space: None })]);
    scene.run.frame(|_, _| {
        crate::db::seen::tell(crate::db::seen::Known { projects: std::mem::take(&mut known), tasks, ..Default::default() });
        config::put(config::Connection { seen: Seen::Projects(vec!["/shop".into()]), ..config::find("live").unwrap() });
    });
    scene.run.there("db-others");
    scene.gone("db-c-live");
    scene.run.there("db-c-dev");
    scene.run.click("db-others");
    scene.run.there("db-c-live");
    scene.run.click("db-others");
    scene.gone("db-c-live");

    // The choice of one for a file: the same line there.
    let (root, chosen) = (scene.repo.clone(), std::rc::Rc::new(std::cell::RefCell::new(None)));
    let then = chosen.clone();
    scene.run.frame(|window, cx| super::sql_dialog::choose_connection_dialog("Which?", root, false, std::rc::Rc::new(move |id, _, _| *then.borrow_mut() = Some(id)), window, cx));
    scene.run.there("sql-which-more");
    scene.run.frame(|window, _| assert!(window.try_find(("sql-which-row", 1usize)).is_none()));
    scene.run.click("sql-which-more");
    scene.gone("sql-which-more");
    scene.run.frame(|window, cx| window.click(("sql-which-row", 1usize), cx));
    assert_eq!(chosen.borrow().as_deref(), Some("live"));

    // Shown where it is asked for by name: its table opened to in the panel.
    scene.run.frame(|window, cx| task.update(cx, |t, cx| t.db_reveal(("live".into(), "app".into(), "people".into()), window, cx)));
    scene.run.there(PEOPLE);
}
