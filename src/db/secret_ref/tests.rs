use super::keepass::read_file as read_kdbx;
use super::onepassword::{read_with, split, template};
use super::*;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

/// A stand-in for 1Password's CLI: `inject` fills `{{ op://v/ITEM/f }}` in with `pw-ITEM`, `read` prints the same;
/// an item named `missing` is not there. Each call is a line of `calls`.
fn stand_in(dir: &Path) -> (OsString, PathBuf) {
    std::fs::create_dir_all(dir).unwrap();
    let calls = dir.join("calls");
    let _ = std::fs::remove_file(&calls);
    let _ = std::fs::remove_file(dir.join("calls.refs"));
    let op = dir.join("op");
    std::fs::write(
        &op,
        format!(
            r#"#!/bin/sh
echo "$1" >> "{calls}"
case "$1" in
inject)
  in=$(cat)
  printf '%s\n' "$in" | grep -o 'op://[^ ]*' | cut -d/ -f4 | tr '\n' ' ' >> "{calls}.refs"; echo >> "{calls}.refs"
  case "$in" in *"/slow/"*) sleep 0.5;; esac
  case "$in" in *"/missing/"*) echo "[ERROR] 2026/12/18 09:00:00 could not read secret 'op://Databases/missing/password': isn't an item" >&2; exit 1;; esac
  case "$in" in *"/deny/"*) echo "[ERROR] 2026/12/18 09:00:00 authorization prompt dismissed, please try again" >&2; exit 1;; esac
  printf '%s\n' "$in" | sed -E 's#\{{\{{ op://[^/]+/([^/]+)/[^ ]+ \}}\}}#pw-\1#'
  ;;
read)
  case "$3" in *"/missing/"*) echo "[ERROR] could not resolve item missing" >&2; exit 1;; esac
  printf 'pw-%s' "$(printf '%s' "$3" | cut -d/ -f4)"
  ;;
esac
"#,
            calls = calls.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&op, std::fs::Permissions::from_mode(0o755)).unwrap();
    (op.into_os_string(), calls)
}

fn calls(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path).unwrap_or_default().lines().map(str::to_string).collect()
}

fn strs(references: &[String]) -> Vec<&str> {
    references.iter().map(String::as_str).collect()
}

fn refs(items: &[&str]) -> Vec<String> {
    items.iter().map(|i| format!("op://Databases/{i}/password")).collect()
}

#[test]
fn a_reference_names_a_vault_an_item_and_a_field() {
    assert_eq!(check("op://Team/Stage DB/password"), Ok(Store::OnePassword));
    assert_eq!(check(" op://v/i/section/f "), Ok(Store::OnePassword));
    assert!(check("op://v/i").is_err(), "no field");
    assert!(check("p4ssw0rd").is_err(), "a password, not a reference");
    assert!(check("op://v/i/f }}{{ op://v/other/f").is_err(), "nothing put into the template");
}

#[test]
fn values_come_back_whole_and_in_order() {
    let references = refs(&["a", "b", "c"]);
    let them = strs(&references);
    let mark = "--m--";
    let filled = template(mark, &them).replace("{{ op://Databases/a/password }}", "пароль ✓").replace("{{ op://Databases/b/password }}", "two\nlines").replace("{{ op://Databases/c/password }}", "");
    assert_eq!(split(mark, &filled, 3), Some(vec!["пароль ✓".to_string(), "two\nlines".to_string(), String::new()]));
    assert_eq!(split(mark, "something else", 3), None);
}

#[test]
fn many_are_read_in_one_call() {
    let (op, log) = stand_in(&std::env::temp_dir().join(format!("ideae-op-many-{}", std::process::id())));
    let read = read_with(&op, &strs(&refs(&["a", "b", "c"])));
    assert_eq!(read, [Ok("pw-a".to_string()), Ok("pw-b".to_string()), Ok("pw-c".to_string())]);
    assert_eq!(calls(&log), ["inject"], "one call: one question of 1Password's");
}

#[test]
fn one_not_there_is_told_and_the_others_read() {
    let (op, log) = stand_in(&std::env::temp_dir().join(format!("ideae-op-missing-{}", std::process::id())));
    let read = read_with(&op, &strs(&refs(&["a", "missing", "c"])));
    assert_eq!(read[0], Ok("pw-a".to_string()));
    assert!(read[1].as_ref().is_err_and(|e| e.starts_with("1Password: ") && e.contains("missing")), "{:?}", read[1]);
    assert_eq!(read[2], Ok("pw-c".to_string()));
    assert_eq!(calls(&log), ["inject", "read", "read", "read"], "each read alone to tell which");
}

/// Its question answered Deny (or not answered): not asked again for each reference, all told why.
#[test]
fn a_refusal_is_not_asked_again_for_each() {
    let (op, log) = stand_in(&std::env::temp_dir().join(format!("ideae-op-deny-{}", std::process::id())));
    let read = read_with(&op, &strs(&refs(&["a", "deny", "c"])));
    assert!(read.iter().all(|r| r.as_ref().is_err_and(|e| e.contains("dismissed"))), "{read:?}");
    assert_eq!(calls(&log), ["inject"]);
}

#[test]
fn no_cli_is_told_how_to_get_it() {
    let read = read_with(&OsString::from("/nonexistent/op"), &strs(&refs(&["a"])));
    assert!(read[0].as_ref().is_err_and(|e| e.contains("not installed")));
}

/// What a read by reference gave, as the tests compare it.
type Got = std::rc::Rc<std::cell::RefCell<Vec<(String, String)>>>;

fn connection(id: &str, reference: String) -> crate::db::config::Connection {
    crate::db::config::Connection { id: id.into(), name: id.into(), driver: Default::default(), host: "db".into(), port: 3306, user: "u".into(), database: None, bastion: None, ssh: None, tls: Default::default(), color: None, production: false, agents: true, mask: None, masked_columns: None, password_ref: Some(reference), keyring_left: false }
}

/// Reads `connections`' passwords at one moment, as the user (or in the background, asking nobody); each one's
/// value, or why not, goes into `got` under its id.
fn read_now(cx: &mut gpui_kit::TestAppContext, got: &Got, connections: &[crate::db::config::Connection], asks: crate::db::password::Asks) {
    cx.update(|cx| {
        for connection in connections {
            let reading = match asks {
                crate::db::password::Asks::User => crate::db::password::read_for(connection, cx),
                crate::db::password::Asks::Nobody => crate::db::password::read_unasked_for(connection, cx),
            };
            let (got, id) = (got.clone(), connection.id.clone());
            cx.spawn(async move |_| {
                let value = reading.await.map_or_else(|e| e.to_string(), |v| v.unwrap_or_default());
                got.borrow_mut().push((id, value));
            })
            .detach();
        }
    });
}

/// Runs the app until `got` has `n` answers, or `until` holds.
fn run_until(cx: &mut gpui_kit::TestAppContext, until: impl Fn() -> bool) {
    for _ in 0..500 {
        cx.executor().advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        if until() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("waited in vain");
}

fn sorted(got: &Got) -> Vec<(String, String)> {
    let mut each = got.borrow().clone();
    each.sort();
    each
}

/// Reads asked at the same moment (an agent's query on many connections) go in one call; those asked while a call
/// goes, in the next, together; one of the call going joins it. Nothing is kept: a read later calls again. A read in
/// the background is not made: 1Password's app would ask.
#[gpui_kit::test]
fn reads_at_once_share_one_call(cx: &mut gpui_kit::TestAppContext) {
    use crate::db::password::Asks;
    cx.executor().allow_parking();
    let (op, log) = stand_in(&std::env::temp_dir().join(format!("ideae-op-batch-{}", std::process::id())));
    let injected = |log: &Path| calls(&log.with_extension("refs")).into_iter().map(|l| l.trim().to_string()).collect::<Vec<_>>();
    // SAFETY: only this test reads it.
    unsafe { std::env::set_var("IDEAE_OP", &op) };
    let of = |item: &str| connection(item, format!("op://Databases/{item}/password"));
    let got: Got = Default::default();
    read_now(cx, &got, &[of("t1"), of("t2"), of("t3")], Asks::User);
    run_until(cx, || got.borrow().len() == 3);
    assert_eq!(sorted(&got), [("t1".into(), "pw-t1".into()), ("t2".into(), "pw-t2".into()), ("t3".into(), "pw-t3".into())]);
    assert_eq!(calls(&log), ["inject"], "one call: one question of 1Password's");

    got.borrow_mut().clear();
    read_now(cx, &got, &[of("slow")], Asks::User);
    run_until(cx, || calls(&log).len() == 2);
    // While that call goes: one more of it joins it, two others wait for the next.
    read_now(cx, &got, &[of("slow"), of("t1"), of("t2")], Asks::User);
    run_until(cx, || got.borrow().len() == 4);
    assert_eq!(sorted(&got), [("slow".into(), "pw-slow".into()), ("slow".into(), "pw-slow".into()), ("t1".into(), "pw-t1".into()), ("t2".into(), "pw-t2".into())]);
    assert_eq!(injected(&log), ["t1 t2 t3", "slow", "t1 t2"], "read again, not kept; those asked meanwhile in one call");

    got.borrow_mut().clear();
    read_now(cx, &got, &[of("t1")], Asks::Nobody);
    run_until(cx, || got.borrow().len() == 1);
    assert!(got.borrow()[0].1.starts_with("1Password: not read"), "{:?}", got.borrow());
    assert_eq!(calls(&log).len(), 3, "nothing asked in the background");
    unsafe { std::env::remove_var("IDEAE_OP") };
}

/// Against the real 1Password of this machine, by hand: `IDEAE_LIVE_OP_REF=op://vault/item/field cargo test -- --ignored
/// a_real_1password_reference` (its app may ask once). Three reads of it in one call; only their lengths are printed.
#[test]
#[ignore]
fn a_real_1password_reference() {
    let Ok(reference) = std::env::var("IDEAE_LIVE_OP_REF") else { return eprintln!("IDEAE_LIVE_OP_REF not set: skipped") };
    let started = std::time::Instant::now();
    let read = read_onepassword(&[reference.clone(), reference.clone(), reference]);
    eprintln!("read in {:.1}s: {:?}", started.elapsed().as_secs_f32(), read.iter().map(|r| r.as_ref().map(String::len)).collect::<Vec<_>>());
    assert!(read.iter().all(|r| r.as_ref().is_ok_and(|v| !v.is_empty())), "{:?}", read.iter().map(|r| r.as_ref().err()).collect::<Vec<_>>());
}

#[test]
fn a_keepass_reference_is_a_file_and_an_entry() {
    let k = Kdbx { file: PathBuf::from("/keys/My #1.kdbx"), entry: "Team/Stage#2".into() };
    let reference = k.reference();
    assert_eq!(reference, "kdbx:///keys/My #1.kdbx#Team/Stage#2");
    assert_eq!(Kdbx::parse(&reference), Some(k), "a # in the file's name and in the entry's");
    assert_eq!(check(&reference), Ok(Store::KeePass));
    assert!(check("kdbx://keys/db.kdbx#Entry").is_err(), "a whole path");
    assert!(check("kdbx:///keys/db.txt#Entry").is_err(), "a .kdbx file");
    assert!(check("kdbx:///keys/db.kdbx#").is_err(), "an entry named");
}

/// A KeePass file of the tests: a root named Root, a group Team with two entries, an entry at the root; a quick
/// key derivation, so it opens at once.
fn kdbx_file(path: &Path, master: &str) {
    let mut db = ::keepass::Database::new();
    db.config.kdf_config = ::keepass::config::KdfConfig::Aes { rounds: 10 };
    db.root_mut().name = "Root".into();
    {
        let mut root = db.root_mut();
        let mut plain = root.add_entry();
        plain.set_unprotected("Title", "Plain");
        plain.set_protected("Password", "p");
    }
    {
        let mut root = db.root_mut();
        let mut group = root.add_group();
        group.name = "Team".into();
        for (title, password) in [("Stage", "s1"), ("Billing", "w1")] {
            let mut entry = group.add_entry();
            entry.set_unprotected("Title", title);
            entry.set_protected("Password", password);
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    db.save(&mut std::fs::File::create(path).unwrap(), ::keepass::DatabaseKey::new().with_password(master)).unwrap();
}

#[test]
fn a_keepass_file_is_opened_once_for_its_entries() {
    let dir = std::env::temp_dir().join(format!("ideae-kdbx-{}", std::process::id()));
    let file = dir.join("team.kdbx");
    kdbx_file(&file, "m");
    let read = read_kdbx(&file, "m", &["Team/Stage", " Team / Billing ", "Plain", "Root/Team/Stage", "Team/Nope"]).unwrap();
    assert_eq!(read[..4], [Ok("s1".to_string()), Ok("w1".to_string()), Ok("p".to_string()), Ok("s1".to_string())]);
    assert!(read[4].as_ref().is_err_and(|e| e.contains("no entry Team/Nope in team.kdbx")), "{:?}", read[4]);
    assert!(matches!(read_kdbx(&file, "not it", &["Plain"]), Err(NotOpened::WrongMaster(said)) if said.contains("master password of team.kdbx is not right")));
    assert!(matches!(read_kdbx(&dir.join("gone.kdbx"), "m", &["Plain"]), Err(NotOpened::Failed(said)) if said.contains("gone.kdbx could not be opened")));
    let _ = std::fs::remove_dir_all(dir);
}

thread_local! {
    /// The master password questions of a test: each file's, with how many connections wait, and its answer.
    static QUESTIONS: std::cell::RefCell<Vec<(PathBuf, std::rc::Rc<std::cell::Cell<usize>>, futures::channel::oneshot::Sender<Option<crate::db::password::Given>>)>> = Default::default();
}

/// The window's question, in the tests: kept for the test to answer.
fn asked_in_test(file: PathBuf, waiting: std::rc::Rc<std::cell::Cell<usize>>, _: &mut gpui_kit::App) -> futures::channel::oneshot::Receiver<Option<crate::db::password::Given>> {
    let (tx, rx) = futures::channel::oneshot::channel();
    QUESTIONS.with(|q| q.borrow_mut().push((file, waiting, tx)));
    rx
}

/// The questions of `file` open now, each with how many connections wait for it.
fn open_questions(file: &Path) -> Vec<usize> {
    QUESTIONS.with(|q| q.borrow().iter().filter(|(f, _, tx)| f == file && !tx.is_canceled()).map(|(_, n, _)| n.get()).collect())
}

/// Answers the question of `file`: its master password, held for `keep` minutes; none, not given.
fn answer(file: &Path, given: Option<(&str, u32)>) {
    let tx = QUESTIONS.with(|q| {
        let mut q = q.borrow_mut();
        let at = q.iter().position(|(f, _, _)| f == file).expect("a question of this file");
        q.remove(at).2
    });
    let _ = tx.send(given.map(|(master, keep)| crate::db::password::Given { master: zeroize::Zeroizing::new(master.into()), keep }));
}

/// Connections read at once from one KeePass file wait for one question of its master password, and so does one
/// read while it is asked, the background's too; given, the file stays open for its time: read again, asked nothing,
/// in the background too. Locked: the background reads nothing, a read as the user asks again.
#[gpui_kit::test]
fn one_question_a_keepass_file(cx: &mut gpui_kit::TestAppContext) {
    use crate::db::password::Asks;
    cx.executor().allow_parking();
    crate::db::password::ask_master_with(asked_in_test);
    let dir = std::env::temp_dir().join(format!("ideae-kdbx-one-question-{}", std::process::id()));
    let file = dir.join("tenants.kdbx");
    kdbx_file(&file, "m");
    let of = |entry: &str| connection(entry, Kdbx { file: file.clone(), entry: entry.into() }.reference());
    let got: Got = Default::default();
    read_now(cx, &got, &[of("Team/Stage"), of("Team/Billing")], Asks::User);
    run_until(cx, || !open_questions(&file).is_empty());
    assert_eq!(open_questions(&file), [2]);
    // While it is asked: one more connection, and the background's read of one of them, wait for the same answer.
    read_now(cx, &got, &[of("Plain")], Asks::User);
    read_now(cx, &got, &[of("Team/Stage")], Asks::Nobody);
    cx.run_until_parked();
    assert_eq!(open_questions(&file), [3], "one question, never two; one read twice counts once");
    answer(&file, Some(("m", 5)));
    run_until(cx, || got.borrow().len() == 4);
    assert_eq!(sorted(&got), [("Plain".into(), "p".into()), ("Team/Billing".into(), "w1".into()), ("Team/Stage".into(), "s1".into()), ("Team/Stage".into(), "s1".into())]);
    assert!(unlocked::is_open(&file), "open for its time");

    got.borrow_mut().clear();
    read_now(cx, &got, &[of("Team/Billing")], Asks::User);
    read_now(cx, &got, &[of("Plain")], Asks::Nobody);
    run_until(cx, || got.borrow().len() == 2);
    assert_eq!(sorted(&got), [("Plain".into(), "p".into()), ("Team/Billing".into(), "w1".into())]);
    assert!(open_questions(&file).is_empty(), "open: nothing asked");

    unlocked::lock(&file);
    got.borrow_mut().clear();
    read_now(cx, &got, &[of("Plain")], Asks::Nobody);
    run_until(cx, || got.borrow().len() == 1);
    assert!(got.borrow()[0].1.contains("tenants.kdbx is not open"), "{:?}", got.borrow());
    assert!(open_questions(&file).is_empty(), "the background asks nobody");
    read_now(cx, &got, &[of("Plain")], Asks::User);
    run_until(cx, || !open_questions(&file).is_empty());
    answer(&file, None);
    run_until(cx, || got.borrow().len() == 2);
    assert!(got.borrow()[1].1.contains("master password of tenants.kdbx was not given"), "{:?}", got.borrow());
    let _ = std::fs::remove_dir_all(dir);
}

/// A master password that is not right is told and not held; one given for each time is not held either: the next
/// read asks again.
#[gpui_kit::test]
fn a_master_password_not_right_or_for_each_time_is_not_held(cx: &mut gpui_kit::TestAppContext) {
    use crate::db::password::Asks;
    cx.executor().allow_parking();
    crate::db::password::ask_master_with(asked_in_test);
    let dir = std::env::temp_dir().join(format!("ideae-kdbx-not-held-{}", std::process::id()));
    let file = dir.join("team.kdbx");
    kdbx_file(&file, "m");
    let stage = connection("stage", Kdbx { file: file.clone(), entry: "Team/Stage".into() }.reference());
    let got: Got = Default::default();
    read_now(cx, &got, std::slice::from_ref(&stage), Asks::User);
    run_until(cx, || !open_questions(&file).is_empty());
    answer(&file, Some(("not it", 5)));
    run_until(cx, || got.borrow().len() == 1);
    assert!(got.borrow()[0].1.contains("master password of team.kdbx is not right"), "{:?}", got.borrow());
    assert!(!unlocked::is_open(&file), "not held");

    read_now(cx, &got, std::slice::from_ref(&stage), Asks::User);
    run_until(cx, || !open_questions(&file).is_empty());
    answer(&file, Some(("m", unlocked::EACH_TIME)));
    run_until(cx, || got.borrow().len() == 2);
    assert_eq!(got.borrow()[1].1, "s1");
    assert!(!unlocked::is_open(&file), "asked each time: not held");
    read_now(cx, &got, std::slice::from_ref(&stage), Asks::User);
    run_until(cx, || !open_questions(&file).is_empty());
    answer(&file, None);
    run_until(cx, || got.borrow().len() == 3);
    let _ = std::fs::remove_dir_all(dir);
}
