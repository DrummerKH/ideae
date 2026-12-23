//! One question with no conversation: a commit message, a check of a key.
//! The program that asks it (`ideae --own-ask`) is given the connection and
//! the question on its input: a key among its variables would be there for
//! any other program of the user's to read.

use std::io::Read as _;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use super::api::{self, Ask, CallResult, Msg, Picture, Without};
use super::http::{Failure, Stop};
use super::providers::{self, Link};
use super::{Connection, catalogue, tools};

/// Requests of one question that reads.
const STEPS_MOST: usize = 80;

/// Asks, thinking as little as the model can; with `folders`, it may read
/// what is in them, and nothing else.
pub fn once(conn: Connection, question: &str, folders: &[PathBuf], stop: &Stop) -> Result<String, String> {
    let conn = conn.with_key()?;
    let link = Link::new(&conn)?;
    let name = providers::name(&conn.provider);
    let mut model = conn.model.clone();
    if model.is_empty() {
        model = link.models(stop).map_err(|e| format!("{name}: {e}"))?.first().map(|m| m.0.clone()).ok_or("no model is chosen")?;
    }
    let info = catalogue::get().find(&conn.provider, &model).unwrap_or_default();
    let reads = !folders.is_empty();
    // One that weighs what it read thinks as it does by itself.
    let effort = if reads { providers::effort(&link, &info, &conn.effort) } else { providers::efforts(&link, &info).first().cloned().unwrap_or_default() };
    let specs: Vec<_> = tools::specs().into_iter().filter(|t| reads && t.name == "read").collect();
    let system = match reads {
        true => format!("You answer one question. You may read files and list folders in these, and nowhere else:\n{}\nRead what the question needs, then answer with the answer alone.", folders.iter().map(|f| format!("- {}\n", f.display())).collect::<String>()),
        false => "You answer briefly and exactly as asked, with nothing around the answer.".into(),
    };
    let most = if reads { 32_000 } else { 8_000 };
    let most = if info.output == 0 { most } else { info.output.min(most) };
    let mut msgs = vec![Msg::User { text: question.into(), images: Vec::new() }];
    let mut without = Without::default();
    for _ in 0..STEPS_MOST {
        let ask = Ask { link: &link, model: &model, info: &info, effort: &effort, system: &system, tools: &specs, msgs: &msgs, most, session: "" };
        let mut tries = 0;
        let said = loop {
            match api::talk(&ask, &without, stop, &mut |_| {}) {
                Ok((said, _)) => break said,
                Err(f) if without.learn(&f).is_some() => {}
                Err(f) if f.passes() && tries < 2 => {
                    tries += 1;
                    stop.pause(f.after.unwrap_or(Duration::from_secs(tries)).min(Duration::from_secs(20)));
                }
                Err(f) => return Err(format!("{name}: {f}")),
            }
        };
        if said.calls.is_empty() {
            return if said.text.trim().is_empty() { Err(format!("{name}: {model} gave no answer")) } else { Ok(said.text) };
        }
        let results = said
            .calls
            .iter()
            .map(|c| {
                let (text, images) = read(folders, &c.name, &api::object(&c.args)).unwrap_or_else(|why| (why, Vec::new()));
                CallResult { id: c.id.clone(), text, failed: false, images }
            })
            .collect();
        msgs.push(Msg::Said(said));
        msgs.push(Msg::Results(results));
    }
    Err(format!("{name}: {model} read on and gave no answer"))
}

fn read(folders: &[PathBuf], tool: &str, args: &Value) -> Result<(String, Vec<Picture>), String> {
    if tool != "read" {
        return Err(format!("There is no tool {tool} here: only read."));
    }
    let given = tools::word(args, &["path", "file_path"]).ok_or("path is missing")?;
    let path = tools::path(folders.first().map(PathBuf::as_path).unwrap_or(std::path::Path::new("")), given);
    // As it really is: a link in a folder may lead out of it.
    let path = path.canonicalize().map_err(|e| format!("{given}: {e}"))?;
    let within = folders.iter().filter_map(|f| f.canonicalize().ok()).find(|f| path.starts_with(f));
    if within.is_none_or(|folder| crate::acp::policy::leads_to_keys(&folder, &path)) {
        return Err(format!("{given} is not to be read."));
    }
    if path.is_dir() {
        return Ok((tools::listed(&path), Vec::new()));
    }
    // Not a pipe or a device: reading one may never end.
    let meta = std::fs::metadata(&path).map_err(|e| format!("{given}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{given} is not a file."));
    }
    if let Some(mime) = tools::picture(&path) {
        if meta.len() > tools::PICTURE_MOST {
            return Err(format!("{given} is over {} MB: too large to look at.", tools::PICTURE_MOST >> 20));
        }
        return Ok(("The picture:".into(), vec![Picture { mime: mime.into(), path: path.display().to_string() }]));
    }
    if meta.len() > 20 << 20 {
        return Err(format!("{given} is too large to read."));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{given}: {e}"))?;
    Ok((tools::shown(&String::from_utf8_lossy(&bytes), tools::number(args, "offset"), tools::number(args, "limit")), Vec::new()))
}

/// The models a connection offers: its address and key are good when they come.
pub fn models(conn: Connection, stop: &Stop) -> Result<Vec<(String, catalogue::Model)>, Failure> {
    let bad = |e: String| Failure::new(super::http::Kind::Bad, e);
    let conn = conn.with_key().map_err(bad)?;
    let link = Link::new(&conn).map_err(bad)?;
    catalogue::refresh(stop);
    link.models(stop)
}

/// `ideae --own-ask [folder…]`: whom to ask as a line of JSON on standard
/// input, then the question; the answer on output. The folders are what it may read.
pub fn run(folders: &[String]) -> i32 {
    let mut given = String::new();
    let _ = std::io::stdin().read_to_string(&mut given);
    let (conn, question) = given.split_once('\n').unwrap_or((&given, ""));
    let Ok(conn) = serde_json::from_str::<Connection>(conn) else {
        eprintln!("ideae --own-ask: the first line of its input is no connection");
        return 2;
    };
    let folders: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
    match once(conn, question, &folders, &Stop::default()) {
        Ok(answer) => {
            println!("{}", answer.trim());
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::fake::{self, Reply};
    use super::*;

    #[test]
    fn a_question_may_read_its_folders_and_no_more() {
        let dir = std::env::temp_dir().join(format!("ideae-own-ask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::write(dir.join("in/a.diff"), "+new").unwrap();
        std::fs::write(dir.join("secret"), "hidden").unwrap();
        let api = fake::start(|asked, n| match n {
            0 => Reply::calls(&[("read", json!({ "path": "." })), ("read", json!({ "path": "a.diff" })), ("read", json!({ "path": "../secret" })), ("shell", json!({ "command": "ls" }))]),
            _ if asked.body["tools"].is_null() => Reply::says("B"),
            _ => {
                let told = asked.body["messages"].to_string();
                assert!(told.contains("1\\t+new") && !told.contains("hidden") && told.contains("not to be read") && told.contains("no tool shell"), "{told}");
                Reply::says("A")
            }
        });
        let conn = Connection { provider: "custom".into(), base: api.base.clone(), model: "m".into(), ..Default::default() };
        assert_eq!(once(conn.clone(), "which?", &[dir.join("in")], &Stop::default()).unwrap(), "A");
        assert!(api.bodies()[0]["tools"].as_array().is_some_and(|t| t.len() == 1));
        assert!(once(conn, "which?", &[], &Stop::default()).is_ok() && api.bodies()[2]["tools"].is_null());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
