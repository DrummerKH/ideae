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
    let op = dir.join("op");
    std::fs::write(
        &op,
        format!(
            r#"#!/bin/sh
echo "$1" >> "{calls}"
case "$1" in
inject)
  in=$(cat)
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

/// Reads asked at the same moment (an agent's query on many connections) go in one call; the next moment's in
/// another: nothing is kept.
#[gpui_kit::test]
fn reads_at_once_share_one_call(cx: &mut gpui_kit::TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    cx.executor().allow_parking();
    let (op, log) = stand_in(&std::env::temp_dir().join(format!("ideae-op-batch-{}", std::process::id())));
    // SAFETY: only this test reads it.
    unsafe { std::env::set_var("IDEAE_OP", &op) };
    let connection = |item: &str| crate::db::config::Connection { id: item.into(), name: item.into(), driver: Default::default(), host: "db".into(), port: 3306, user: "u".into(), database: None, bastion: None, ssh: None, tls: Default::default(), color: None, production: false, agents: true, mask: None, masked_columns: None, password_ref: Some(format!("op://Databases/{item}/password")) };
    let got: Rc<RefCell<Vec<String>>> = Rc::default();
    let ask = |cx: &mut gpui_kit::TestAppContext, items: &[&str]| {
        cx.update(|cx| {
            for item in items {
                let reading = crate::db::password::read_for(&connection(item), cx);
                let got = got.clone();
                cx.spawn(async move |_| {
                    let value = reading.await.ok().flatten().unwrap_or_default();
                    got.borrow_mut().push(value);
                })
                .detach();
            }
        });
    };
    let wait = |cx: &mut gpui_kit::TestAppContext, n: usize| {
        for _ in 0..500 {
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
            cx.run_until_parked();
            if got.borrow().len() >= n {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain");
    };
    ask(cx, &["t1", "t2", "t3"]);
    wait(cx, 3);
    let mut each = got.borrow().clone();
    each.sort();
    assert_eq!(each, ["pw-t1", "pw-t2", "pw-t3"]);
    assert_eq!(calls(&log), ["inject"]);
    ask(cx, &["t1"]);
    wait(cx, 4);
    assert_eq!(calls(&log), ["inject", "inject"], "read again, not kept");
    unsafe { std::env::remove_var("IDEAE_OP") };
}

/// Against the real 1Password of this machine, by hand: `IDEAE_LIVE_OP_REF=op://vault/item/field cargo test -- --ignored
/// a_real_1password_reference` (its app may ask once). Three reads of it in one call; only their lengths are printed.
#[test]
#[ignore]
fn a_real_1password_reference() {
    let Ok(reference) = std::env::var("IDEAE_LIVE_OP_REF") else { return eprintln!("IDEAE_LIVE_OP_REF not set: skipped") };
    let started = std::time::Instant::now();
    let read = read_all(&[reference.clone(), reference.clone(), reference], &HashMap::new());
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
    let refs = [Kdbx { file: "/a.kdbx".into(), entry: "x".into() }, Kdbx { file: "/b.kdbx".into(), entry: "y".into() }, Kdbx { file: "/a.kdbx".into(), entry: "z".into() }].map(|k| k.reference());
    let mut asked: Vec<String> = refs.to_vec();
    asked.push("op://v/i/f".into());
    asked.push(refs[0].clone());
    assert_eq!(kdbx_files(&asked), [(PathBuf::from("/a.kdbx"), 2), (PathBuf::from("/b.kdbx"), 1)], "each file once, in order, its connections counted once: its master password asked once");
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
    let read = read_kdbx(&file, "m", &["Team/Stage", " Team / Billing ", "Plain", "Root/Team/Stage", "Team/Nope"]);
    assert_eq!(read[..4], [Ok("s1".to_string()), Ok("w1".to_string()), Ok("p".to_string()), Ok("s1".to_string())]);
    assert!(read[4].as_ref().is_err_and(|e| e.contains("no entry Team/Nope in team.kdbx")), "{:?}", read[4]);
    let wrong = read_kdbx(&file, "not it", &["Plain", "Team/Billing"]);
    assert!(wrong.iter().all(|r| r.as_ref().is_err_and(|e| e.contains("master password of team.kdbx is not right"))), "{wrong:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn references_of_several_stores_and_files_are_read_together() {
    let dir = std::env::temp_dir().join(format!("ideae-kdbx-all-{}", std::process::id()));
    let (one, two) = (dir.join("one.kdbx"), dir.join("two.kdbx"));
    kdbx_file(&one, "m1");
    kdbx_file(&two, "m2");
    let refs: Vec<String> = [(&one, "Team/Stage"), (&two, "Plain"), (&one, "Team/Billing")].iter().map(|(file, entry)| Kdbx { file: file.to_path_buf(), entry: entry.to_string() }.reference()).collect();
    let masters: HashMap<PathBuf, String> = [(one.clone(), "m1".to_string())].into();
    let read = read_all(&refs, &masters);
    assert_eq!((&read[0], &read[2]), (&Ok("s1".to_string()), &Ok("w1".to_string())));
    assert!(read[1].as_ref().is_err_and(|e| e.contains("master password of two.kdbx was not given")), "{:?}", read[1]);
    let _ = std::fs::remove_dir_all(dir);
}

/// Connections read at once from one KeePass file each get theirs: the file opened once with its master password
/// (given here by the debug builds' stand-in for its question).
#[gpui_kit::test]
fn keepass_entries_read_at_once(cx: &mut gpui_kit::TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-kdbx-batch-{}", std::process::id()));
    let file = dir.join("tenants.kdbx");
    kdbx_file(&file, "m");
    // SAFETY: only this test reads it.
    unsafe { std::env::set_var("IDEAE_KDBX_MASTER", "m") };
    let connection = |entry: &str| crate::db::config::Connection { id: entry.into(), name: entry.into(), driver: Default::default(), host: "db".into(), port: 3306, user: "u".into(), database: None, bastion: None, ssh: None, tls: Default::default(), color: None, production: false, agents: true, mask: None, masked_columns: None, password_ref: Some(Kdbx { file: file.clone(), entry: entry.into() }.reference()) };
    let got: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
    cx.update(|cx| {
        for entry in ["Team/Stage", "Team/Billing"] {
            let reading = crate::db::password::read_for(&connection(entry), cx);
            let got = got.clone();
            cx.spawn(async move |_| {
                let value = reading.await.map_or_else(|e| e.to_string(), |v| v.unwrap_or_default());
                got.borrow_mut().push((entry.to_string(), value));
            })
            .detach();
        }
    });
    for _ in 0..500 {
        cx.executor().advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        if got.borrow().len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut each = got.borrow().clone();
    each.sort();
    assert_eq!(each, [("Team/Billing".to_string(), "w1".to_string()), ("Team/Stage".to_string(), "s1".to_string())]);
    unsafe { std::env::remove_var("IDEAE_KDBX_MASTER") };
    let _ = std::fs::remove_dir_all(dir);
}
