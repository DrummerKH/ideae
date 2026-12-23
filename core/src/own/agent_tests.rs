//! The agent whole: a host of its own on a thread, a stand-in API, a folder
//! to work in.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::Connection;
use super::super::fake::{self, Api, Asked, Reply};
use super::nudge;
use crate::acp::host::{Event, spawn_in_process};
use crate::acp::thread::{Entry, Status, Thread};
use crate::acp::wire::{HostSpec, ToHost, ToWindow};
use crate::own::api::End;

struct Chat {
    tx: mpsc::Sender<Event>,
    rx: async_channel::Receiver<ToWindow>,
    thread: Thread,
    dir: PathBuf,
    spec: HostSpec,
}

fn models(asked: &Asked) -> Option<Reply> {
    asked.body.is_null().then(|| Reply::json(200, json!({ "data": [{ "id": "m", "context_length": 100000 }, { "id": "big" }] })))
}

fn api(answer: impl Fn(&Asked, usize) -> Reply + Send + Sync + 'static) -> Api {
    fake::start(move |asked, n| models(asked).unwrap_or_else(|| answer(asked, n)))
}

impl Chat {
    fn open(name: &str, api: &Api, policy: &str) -> Chat {
        let dir = std::env::temp_dir().join(format!("ideae-own-agent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("w")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let own = Connection { provider: "custom".into(), base: api.base.clone(), key: "secret-key".into(), model: "m".into(), ..Default::default() };
        let spec = HostSpec { cwd: dir.join("w"), journal: Some(dir.join("j.jsonl")), own: Some(own), policy: policy.into(), ..Default::default() };
        Chat::start(spec, dir)
    }

    fn start(spec: HostSpec, dir: PathBuf) -> Chat {
        let (tx, rx) = spawn_in_process(spec.clone());
        let mut chat = Chat { tx, rx, thread: Thread::default(), dir, spec };
        chat.send(ToHost::Attach { version: crate::acp::wire::VERSION });
        chat.until("it is ready", |t| matches!(t.status, Status::Idle | Status::Done | Status::SignIn));
        chat
    }

    fn again(self) -> Chat {
        let (spec, dir) = (self.spec.clone(), self.dir.clone());
        self.stop();
        Chat::start(spec, dir)
    }

    fn stop(self) {
        let _ = self.tx.send(Event::Window(ToHost::Stop));
        while self.rx.recv_blocking().is_ok() {}
    }

    fn end(self) {
        let dir = self.dir.clone();
        self.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    fn send(&self, msg: ToHost) {
        self.tx.send(Event::Window(msg)).unwrap();
    }

    fn until(&mut self, what: &str, is: impl Fn(&Thread) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is(&self.thread) {
            assert!(Instant::now() < end, "never: {what}\n{:#?}", self.thread);
            match self.rx.try_recv() {
                Ok(ToWindow::Hello { thread, .. }) => self.thread = *thread,
                Ok(ToWindow::Op { op }) => self.thread.apply(op),
                Ok(ToWindow::Read { request, .. }) => self.send(ToHost::Buffer { request, text: None }),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(3)),
            }
        }
    }

    fn ask(&mut self, text: &str) {
        let ended = self.thread.turns.values().filter(|t| t.ended.is_some()).count();
        self.send(ToHost::prompt(text));
        self.until("the turn ends", |t| t.turns.values().filter(|t| t.ended.is_some()).count() > ended && t.status == Status::Done);
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join("w").join(name)
    }

    fn said(&self) -> String {
        self.thread.last_said().unwrap_or_default().to_string()
    }

    fn notices(&self) -> String {
        self.thread.entries.iter().filter_map(|e| if let Entry::Notice { text } = e { Some(format!("{text}\n")) } else { None }).collect()
    }
}

/// The text of the last result the model was given.
fn result(body: &Value) -> String {
    body["messages"].as_array().unwrap().iter().rev().find(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap_or_default().to_string()).unwrap_or_default()
}

fn last(body: &Value) -> String {
    body["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap_or_default().to_string()
}

#[test]
fn it_reads_edits_runs_and_goes_on_after_a_restart() {
    let api = api(|_, n| match n {
        0 => Reply::calls(&[("read", json!({ "path": "a.txt" }))]),
        1 => Reply::calls(&[("edit", json!({ "path": "a.txt", "old_text": "two", "new_text": "2" })), ("write", json!({ "path": "new/b.txt", "content": "b\n" }))]),
        2 => Reply::calls(&[("shell", json!({ "command": "cat a.txt; echo \"[$IDEAE_API_KEY]\"; exit 3" }))]),
        3 => Reply::says("done"),
        _ => Reply::says("I remember"),
    });
    let mut chat = Chat::open("works", &api, "all");
    std::fs::write(chat.file("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(chat.file("AGENTS.md"), "Use tabs.").unwrap();
    chat.ask("change it");
    assert_eq!(chat.said(), "done", "{:#?}", chat.thread);
    assert_eq!(std::fs::read_to_string(chat.file("a.txt")).unwrap(), "one\n2\n");
    assert_eq!(std::fs::read_to_string(chat.file("new/b.txt")).unwrap(), "b\n");
    let bodies = api.bodies();
    assert!(bodies[0]["messages"][0]["content"].as_str().unwrap().contains("Use tabs."));
    assert_eq!(result(&bodies[1]), "1\tone\n2\ttwo\n");
    assert!(result(&bodies[3]).starts_with("one\n2\n[]\n[exit code 3]"), "{}", result(&bodies[3]));
    // The chat shows the change, the command and what was used of the model.
    let tools: Vec<_> = chat.thread.entries.iter().filter_map(|e| if let Entry::Tool(t) = e { Some((t.kind.as_str(), t.status.as_str(), t.diffs.len())) } else { None }).collect();
    assert_eq!(tools, [("read", "completed", 0), ("edit", "completed", 1), ("edit", "completed", 1), ("execute", "failed", 0)]);
    let usage = chat.thread.usage.clone().unwrap();
    assert_eq!((usage.used, usage.size, usage.session.unwrap().cache_read), (110, 100_000, 240));
    assert!(chat.thread.option("model").unwrap().values.iter().any(|v| v.value == "big"));

    // The key is with the request alone, not in the journal.
    assert!(api.asked().iter().all(|a| a.headers.contains("Bearer secret-key")));
    assert!(!std::fs::read_to_string(chat.dir.join("j.jsonl")).unwrap().contains("secret-key"));

    let mut chat = chat.again();
    chat.ask("and now?");
    let bodies = api.bodies();
    let (before, after) = (bodies[3]["messages"].as_array().unwrap(), bodies[4]["messages"].as_array().unwrap());
    assert_eq!(before[..], after[..before.len()], "what was sent once is sent the same: the cache holds");
    assert_eq!(bodies[3]["tools"], bodies[4]["tools"]);
    assert_eq!((chat.said().as_str(), last(&bodies[4]).as_str()), ("I remember", "and now?"));
    chat.end();
}

#[test]
fn it_asks_before_it_changes_and_hears_no() {
    let api = api(|_, n| match n {
        0 => Reply::calls(&[("write", json!({ "path": "x.txt", "content": "x" }))]),
        1 => Reply::calls(&[("read", json!({ "path": ".env" }))]),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("asks", &api, "ask");
    std::fs::write(chat.file(".env"), "KEY=1").unwrap();
    chat.send(ToHost::prompt("go"));
    for _ in 0..2 {
        chat.until("it asks", |t| t.asking().is_some());
        let asked = chat.thread.asking().unwrap().permission.clone().unwrap();
        chat.send(ToHost::Answer { request: asked.request, option: None });
        chat.until("it was answered", |t| t.asking().is_none_or(|t| t.permission.as_ref().unwrap().request != asked.request));
    }
    chat.until("it ends", |t| t.status == Status::Done);
    assert!(!chat.file("x.txt").exists());
    let bodies = api.bodies();
    assert!(result(&bodies[1]).contains("declined") && result(&bodies[2]).contains("declined") && !result(&bodies[2]).contains("KEY=1"));
    chat.end();
}

#[test]
fn a_stop_ends_the_answer_the_command_and_the_wait() {
    let api = api(|_, n| match n {
        0 => Reply { status: 200, events: vec![json!({ "choices": [{ "delta": { "content": "Half" } }] }), fake::end("stop")], ..Default::default() }.after(Duration::from_secs(15)),
        1 => Reply::calls(&[("shell", json!({ "command": "echo begun; sleep 30" }))]),
        2 => Reply { status: 429, headers: "Retry-After: 60\r\n".into(), json: Some(json!({ "error": { "message": "slow down" } })), ..Default::default() },
        _ => Reply::says("fine"),
    });
    let mut chat = Chat::open("stops", &api, "all");
    let begun = Instant::now();
    chat.send(ToHost::prompt("one"));
    chat.until("it speaks", |t| t.last_said() == Some("Half"));
    chat.send(ToHost::Cancel);
    chat.until("it stopped", |t| t.status == Status::Done);
    chat.send(ToHost::prompt("two"));
    chat.until("the command runs", |t| t.entries.iter().any(|e| matches!(e, Entry::Tool(t) if t.output.contains("begun"))));
    chat.send(ToHost::Cancel);
    chat.until("it stopped", |t| t.status == Status::Done);
    chat.send(ToHost::prompt("three"));
    chat.until("it waits", |t| t.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("slow down"))));
    chat.send(ToHost::Cancel);
    chat.until("it stopped", |t| t.status == Status::Done);
    assert!(begun.elapsed() < Duration::from_secs(10));
    chat.ask("four");
    assert_eq!(chat.said(), "fine");
    let said = api.bodies().last().unwrap()["messages"].to_string();
    assert!(said.contains("Half") && said.contains("Stopped by the user"), "{said}");
    chat.end();
}

#[test]
fn it_is_told_in_the_midst_of_its_turn() {
    let api = api(|_, n| match n {
        0 => Reply::calls(&[("shell", json!({ "command": "while [ ! -e go ]; do sleep 0.02; done" }))]),
        1 => Reply::says("heard"),
        // Told as it ends: a prompt then.
        2 => Reply { status: 200, events: vec![json!({ "choices": [{ "delta": { "content": "bye" } }] }), fake::end("stop")], ..Default::default() }.after(Duration::from_millis(300)),
        _ => Reply::says("late too"),
    });
    let mut chat = Chat::open("steers", &api, "all");
    chat.send(ToHost::prompt("work"));
    chat.until("the command runs", |t| t.entries.iter().any(|e| matches!(e, Entry::Tool(t) if t.status == "in_progress")));
    chat.send(ToHost::prompt("not that way"));
    chat.until("it waits", |t| t.queued.len() == 1);
    chat.send(ToHost::Tell { at: 0 });
    chat.until("it was told", |t| t.queued.is_empty() && t.telling.len() == 1);
    assert_eq!(chat.thread.turns.len(), 1, "in the conversation once it is heard");
    std::fs::write(chat.file("go"), "").unwrap();
    chat.until("it ends", |t| t.status == Status::Done);
    assert_eq!((chat.said().as_str(), chat.thread.turns.len(), chat.thread.telling.len()), ("heard", 2, 0));
    let order: Vec<&str> = chat.thread.entries.iter().map(|e| match e { Entry::User { .. } => "user", Entry::Tool(_) => "tool", _ => "agent" }).collect();
    assert_eq!(order, ["user", "tool", "user", "agent"], "where it was heard");
    let bodies = api.bodies();
    assert!(last(&bodies[1]).ends_with("not that way") && bodies[1]["messages"].as_array().unwrap().iter().any(|m| m["role"] == "tool"));

    chat.send(ToHost::prompt("again"));
    chat.until("it speaks", |t| t.last_said() == Some("bye"));
    chat.send(ToHost::prompt("one more"));
    chat.send(ToHost::Tell { at: 0 });
    chat.until("both ended", |t| t.status == Status::Done && t.turns.len() == 4 && t.turns.values().all(|t| t.ended.is_some()));
    assert_eq!(chat.said(), "late too");
    assert_eq!(chat.thread.entries.iter().filter(|e| matches!(e, Entry::User { text } if text == "one more")).count(), 1);
    chat.end();
}

/// One told and not heard, another sent at once: that one goes, the first waits.
#[test]
fn one_sent_now_goes_before_one_told() {
    let api = api(|_, n| match n {
        0 => Reply::calls(&[("shell", json!({ "command": "sleep 20" }))]),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("sent-now", &api, "all");
    chat.send(ToHost::prompt("work"));
    chat.until("the command runs", |t| t.entries.iter().any(|e| matches!(e, Entry::Tool(t) if t.status == "in_progress")));
    chat.send(ToHost::prompt("a word aside"));
    chat.send(ToHost::Tell { at: 0 });
    chat.send(ToHost::prompt("now"));
    chat.send(ToHost::SendNow { at: 0 });
    chat.until("it is answered", |t| t.status == Status::Done && t.last_said() == Some("ok"));
    let bodies = api.bodies();
    assert!(bodies.len() == 2 && last(&bodies[1]).ends_with("now") && !bodies[1]["messages"].to_string().contains("a word aside"), "{}", bodies[1]["messages"]);
    assert_eq!((chat.thread.queued.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), chat.thread.held), (vec!["a word aside"], true));
    // Written nowhere it was not said: the agent of the next run goes on.
    let mut chat = chat.again();
    assert_eq!(chat.thread.queued.len(), 1);
    chat.send(ToHost::Unhold);
    chat.until("it is asked", |t| t.queued.is_empty() && t.status == Status::Done && t.turns.len() == 3);
    chat.end();
}

/// What a chat's model is: the one chosen in it, a restart or not; another
/// provider's, or one chosen for it anew, over that.
#[test]
fn a_model_chosen_outlives_a_restart() {
    let api = api(|_, _| Reply::says("ok"));
    let mut chat = Chat::open("chosen", &api, "all");
    chat.ask("one");
    chat.until("the models are listed", |t| t.options.iter().any(|o| o.id == "model" && o.values.len() == 2));
    chat.send(ToHost::Choose { id: "model".into(), value: "big".into() });
    chat.until("it is chosen", |t| t.options.iter().any(|o| o.id == "model" && o.current == "big"));
    let mut chat = chat.again();
    chat.ask("two");
    chat.spec.options = vec![("model".into(), "unlisted".into())];
    let mut chat = chat.again();
    chat.ask("three");
    chat.spec.anew = true;
    let mut chat = chat.again();
    chat.ask("four");
    chat.spec.anew = false;
    chat.spec.options = vec![("model".into(), "m".into())];
    chat.spec.own.as_mut().unwrap().base.push('/');
    let mut chat = chat.again();
    chat.ask("five");
    chat.spec.own.as_mut().unwrap().provider = "ollama".into();
    let mut chat = chat.again();
    chat.ask("six");
    let asked: Vec<String> = api.bodies().iter().filter(|b| b["messages"].is_array()).map(|b| b["model"].as_str().unwrap().to_string()).collect();
    assert_eq!(asked, ["m", "big", "big", "unlisted", "unlisted", "m"]);
    chat.end();
}

/// A model that holds little is given what it read, summary or not, and
/// does not sum up over and over.
#[test]
fn little_room_is_enough_to_go_on() {
    let api = fake::start(|asked, _| {
        if asked.body.is_null() {
            return Reply::json(200, json!({ "data": [{ "id": "m", "context_length": 32000 }] }));
        }
        let messages = asked.body["messages"].as_array().unwrap();
        if last(&asked.body).contains("about to be replaced by your summary") {
            return Reply::says(&"SUMMARY of what was read. ".repeat(8));
        }
        let size = asked.body["messages"].to_string().len() as u64 / 4;
        assert!(size < 32_000, "{size}");
        // Which file is next: the one after the last it was given.
        let read = (0..9).rev().find(|n| messages.iter().any(|m| m["role"] == "tool" && m["content"].to_string().contains(&format!("file {n} "))));
        let mut reply = match read {
            Some(8) => Reply::says("all read"),
            n => Reply::calls(&[("read", json!({ "path": format!("f{}", n.map_or(0, |n| n + 1)) }))]),
        };
        reply.events.last_mut().unwrap()["usage"] = json!({ "prompt_tokens": size, "completion_tokens": 20 });
        reply
    });
    let mut chat = Chat::open("little", &api, "all");
    chat.until("the models are listed", |t| t.options.iter().any(|o| o.id == "model" && o.values.len() == 1));
    for n in 0..9 {
        std::fs::write(chat.file(&format!("f{n}")), format!("file {n} is of words\n").repeat(3_000)).unwrap();
    }
    chat.ask("read them all");
    assert_eq!(chat.said(), "all read", "{}", chat.notices());
    let summed = chat.notices().matches("was summed up").count();
    assert!((1..=8).contains(&summed), "{summed}");
    chat.end();
}

/// A new file somebody made while its writing waited to be allowed is theirs.
#[test]
fn a_file_made_meanwhile_is_not_written_over() {
    let api = api(|_, n| match n {
        0 => Reply::calls(&[("write", json!({ "path": "new", "content": "mine" }))]),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("meanwhile", &api, "ask");
    chat.send(ToHost::prompt("go"));
    chat.until("it asks", |t| t.asking().is_some());
    std::fs::write(chat.file("new"), "theirs").unwrap();
    let asked = chat.thread.asking().unwrap().permission.clone().unwrap();
    chat.send(ToHost::Answer { request: asked.request, option: Some("yes".into()) });
    chat.until("it ends", |t| t.status == Status::Done && t.last_said() == Some("ok"));
    assert_eq!(std::fs::read_to_string(chat.file("new")).unwrap(), "theirs");
    assert!(result(&api.bodies()[1]).contains("made while you waited"));
    chat.end();
}

/// With its window closed nobody is asked for a file, nor waited for.
#[test]
fn a_closed_window_is_not_waited_for() {
    let api = api(|_, n| match n {
        0 => Reply::calls(&[("read", json!({ "path": "a" }))]),
        1 => Reply::calls(&[("edit", json!({ "path": "a", "old_text": "one", "new_text": "two" }))]),
        _ => Reply::says("ok"),
    });
    let chat = Chat::open("closed", &api, "all");
    std::fs::write(chat.file("a"), "one").unwrap();
    chat.send(ToHost::Detached);
    chat.send(ToHost::prompt("go"));
    let end = Instant::now() + Duration::from_secs(20);
    while api.bodies().len() < 3 {
        assert!(Instant::now() < end && !matches!(chat.rx.try_recv(), Ok(ToWindow::Read { .. })));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(std::fs::read_to_string(chat.file("a")).unwrap(), "two");
    chat.end();
}

/// Told twice to a turn that is stopped for going round in circles: neither
/// is lost, both are heard after it.
#[test]
fn what_no_turn_heard_is_a_prompt_after_it() {
    let api = api(|_, n| match n {
        0..super::SAME_MOST => Reply::calls(&[("shell", json!({ "command": "echo same" }))]).after(Duration::from_millis(if n == super::SAME_MOST - 1 { 400 } else { 0 })),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("unheard", &api, "all");
    chat.send(ToHost::prompt("go"));
    let end = Instant::now() + Duration::from_secs(20);
    while api.bodies().len() < super::SAME_MOST {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(3));
    }
    for text in ["one more", "and another"] {
        chat.send(ToHost::prompt(text));
        chat.send(ToHost::Tell { at: 0 });
    }
    chat.until("all is answered", |t| t.status == Status::Done && t.last_said() == Some("ok") && t.turns.values().all(|t| t.ended.is_some()));
    let bodies = api.bodies();
    assert_eq!((bodies.len(), chat.thread.turns.len()), (super::SAME_MOST + 1, 3), "both in one turn");
    let heard = bodies.last().unwrap()["messages"].to_string();
    assert!(heard.matches("one more").count() == 1 && heard.matches("and another").count() == 1, "{heard}");
    assert_eq!(chat.thread.entries.iter().filter(|e| matches!(e, Entry::User { .. })).count(), 3, "none shown twice");
    chat.end();
}

/// The folder a command is judged in is the one it runs in, whatever names
/// the model gives them.
#[cfg(unix)]
#[test]
fn a_command_is_judged_where_it_runs() {
    let api = api(|_, n| match n {
        0 => Reply::calls(&[("shell", json!({ "command": "cat other", "cwd": ".", "workdir": "/" }))]),
        1 => Reply::calls(&[("shell", json!({ "command": "cat other", "cwd": "." }))]),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("where", &api, "rules");
    std::fs::write(chat.file("other"), "here").unwrap();
    chat.spec.judge_secs = 0;
    chat.send(ToHost::Rules { always: Default::default(), judge_secs: 0, auto_unanswered_secs: 0 });
    chat.send(ToHost::prompt("go"));
    chat.until("it asks", |t| t.asking().is_some());
    let request = chat.thread.asking().unwrap().permission.clone().unwrap().request;
    chat.send(ToHost::Answer { request, option: None });
    chat.until("it ends", |t| t.status == Status::Done && t.last_said() == Some("ok"));
    assert!(result(&api.bodies()[1]).contains("declined") && result(&api.bodies()[2]) == "here");
    chat.end();
}

/// On Auto it goes on when nobody answers, told why it was asked; not for
/// ever, and not when you say you will answer.
#[test]
fn a_question_nobody_answers_is_declined_with_its_reason() {
    let api = api(|asked, n| if last(&asked.body).contains("did not answer") && n > 4 { Reply::says("ok") } else { Reply::calls(&[("shell", json!({ "command": format!("git push origin b{n}") }))]) });
    let mut chat = Chat::open("unanswered", &api, "rules");
    chat.send(ToHost::Rules { always: Default::default(), judge_secs: 5, auto_unanswered_secs: 1 });
    chat.send(ToHost::prompt("go"));
    chat.until("it is asked with a deadline", |t| t.asking().and_then(|a| a.permission.as_ref()).is_some_and(|p| p.until.is_some()));
    chat.until("the fourth waits", |t| t.asking().and_then(|a| a.permission.as_ref()).is_some_and(|p| p.until.is_none()));
    let decided: Vec<String> = chat.thread.entries.iter().filter_map(|e| match e { Entry::Tool(t) => t.decided.clone(), _ => None }).collect();
    assert_eq!(decided, vec!["Declined: no answer in 1 s. Always asked: it pushes"; 3]);
    let told = result(&api.bodies()[1]);
    assert!(told.contains("did not answer in 1 s") && told.contains("Why it was asked: Always asked: it pushes."), "{told}");
    // Yours resets the count: the next has its time again, until you say wait.
    let request = |chat: &Chat| chat.thread.asking().unwrap().permission.clone().unwrap().request;
    chat.send(ToHost::Answer { request: request(&chat), option: None });
    chat.until("timed again", |t| t.asking().and_then(|a| a.permission.as_ref()).is_some_and(|p| p.until.is_some()));
    chat.send(ToHost::Wait { request: request(&chat) });
    chat.until("it waits", |t| t.asking().and_then(|a| a.permission.as_ref()).is_some_and(|p| p.until.is_none()));
    let asked = request(&chat);
    std::thread::sleep(std::time::Duration::from_millis(1300));
    assert_eq!(request(&chat), asked);
    chat.send(ToHost::Policy { policy: "ask".into() });
    chat.send(ToHost::Cancel);
    chat.until("it ends", |t| t.asking().is_none());
    chat.end();
}

/// A prompt changed while no agent could start is kept, not lost.
#[test]
fn a_changed_prompt_outlives_a_start_with_no_key() {
    let api = api(|_, _| Reply::says("first"));
    let mut chat = Chat::open("keyless", &api, "all");
    chat.ask("one");
    let (mut spec, dir) = (chat.spec.clone(), chat.dir.clone());
    chat.stop();
    spec.own.as_mut().unwrap().key = "$(exit 1)".into();
    let (tx, rx) = spawn_in_process(spec.clone());
    let mut chat = Chat { tx, rx, thread: Thread::default(), dir, spec };
    chat.send(ToHost::Instead { ix: 0, text: "two".into(), files: Vec::new(), images: Vec::new(), files_back: false });
    chat.send(ToHost::Attach { version: crate::acp::wire::VERSION });
    chat.until("it is kept", |t| t.status == Status::SignIn && t.queued.first().is_some_and(|p| p.text == "two") && t.held);
    assert!(!chat.notices().contains("could not continue") && matches!(&chat.thread.entries[0], Entry::User { text } if text == "one"), "{}", chat.notices());
    chat.end();
}

#[test]
fn a_prompt_is_changed_and_what_followed_forgotten() {
    let api = api(|_, n| match n {
        0 => Reply::says("first"),
        1 => Reply::calls(&[("write", json!({ "path": "wrong.txt", "content": "x" }))]),
        2 => Reply::says("wrong"),
        _ => Reply::says("right"),
    });
    let mut chat = Chat::open("edits", &api, "all");
    let git = |args: &[&str]| assert!(std::process::Command::new("git").current_dir(chat.file("")).args(args).output().unwrap().status.success());
    git(&["init", "-q"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x"]);
    chat.ask("one");
    chat.ask("two");
    assert!(chat.file("wrong.txt").exists());
    let ix = chat.thread.entries.iter().position(|e| matches!(e, Entry::User { text } if text == "two")).unwrap();
    let put_back = ix;
    chat.send(ToHost::Instead { ix, text: "three".into(), files: Vec::new(), images: Vec::new(), files_back: true });
    chat.until("it answers anew", |t| t.last_said() == Some("right") && t.status == Status::Done);
    assert!(!chat.file("wrong.txt").exists(), "the files are as before it");
    let said = api.bodies().last().unwrap()["messages"].to_string();
    assert!(said.contains("one") && said.contains("three") && !said.contains("two") && !said.contains("wrong"), "{said}");
    // What the files were has a way back.
    assert!(matches!(&chat.thread.entries[put_back], Entry::Notice { text } if text.contains("wrong.txt")) && chat.thread.checkpoints.contains_key(&put_back));
    let ix = ix + 1;
    assert!(matches!(&chat.thread.entries[ix], Entry::User { text } if text == "three"));
    chat.send(ToHost::Restore { ix: put_back });
    chat.until("they are back", |t| t.entries.iter().filter(|e| matches!(e, Entry::Notice { .. })).count() == 2);
    assert!(chat.file("wrong.txt").exists());
    // As much after a restart.
    let mut chat = chat.again();
    chat.ask("four");
    assert!(!api.bodies().last().unwrap()["messages"].to_string().contains("wrong"));
    // Asked while the agent starts: done once it is there.
    let (spec, dir) = (chat.spec.clone(), chat.dir.clone());
    chat.stop();
    let (tx, rx) = spawn_in_process(spec.clone());
    let mut chat = Chat { tx, rx, thread: Thread::default(), dir, spec };
    chat.send(ToHost::Attach { version: crate::acp::wire::VERSION });
    chat.send(ToHost::Instead { ix, text: "five".into(), files: Vec::new(), images: Vec::new(), files_back: false });
    chat.until("it is answered", |t| t.status == Status::Done && t.last_said() == Some("right") && t.entries.iter().any(|e| matches!(e, Entry::User { text } if text == "five")));
    let said = api.bodies().last().unwrap()["messages"].to_string();
    assert!(said.contains("five") && !said.contains("three") && !said.contains("four"), "{said}");
    // What is no prompt has nothing in its place: said, and the words kept.
    chat.send(ToHost::Instead { ix: ix + 1, text: "six".into(), files: Vec::new(), images: Vec::new(), files_back: false });
    chat.until("it is kept", |t| t.held && t.queued.iter().any(|p| p.text == "six"));
    chat.end();
}

#[test]
fn a_long_conversation_is_summed_up_and_goes_on() {
    let long = "слово ".repeat(12_000);
    let api = api(move |asked, n| match n {
        0 => Reply::says("noted"),
        1 => Reply::json(400, json!({ "error": { "message": "This model's maximum context length is 100000 tokens" } })),
        2 => {
            assert!(last(&asked.body).contains("about to be replaced by your summary") && !asked.body.to_string().contains("the wish"));
            Reply::says(&"SUMMARY of all that was done so far. ".repeat(5))
        }
        3 => Reply::says("went on"),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("sums-up", &api, "all");
    chat.ask(&format!("remember {long}"));
    chat.ask("the wish");
    assert_eq!(chat.said(), "went on", "{}", chat.notices());
    let bodies = api.bodies();
    let after = bodies[3]["messages"].as_array().unwrap();
    assert_eq!(after.len(), 2, "the rules; the summary with the prompt after it");
    let summary = last(&bodies[3]);
    assert!(summary.contains("SUMMARY") && !summary.contains("слово слово") && summary.ends_with("the wish"));
    assert!(chat.notices().contains("was summed up"));
    chat.ask("/compact keep the names");
    assert!(last(&api.bodies()[4]).contains("keep the names"));
    chat.end();
}

#[test]
fn what_fails_is_told_or_asked_again() {
    let api = api(|_, n| match n {
        0 => Reply { status: 503, headers: "Retry-After: 0\r\n".into(), json: Some(json!({ "error": { "message": "overloaded" } })), ..Default::default() },
        1 => Reply::json(400, json!({ "error": { "message": "Unknown field: stream_options" } })),
        2 => Reply::calls(&[("nonsense", json!({}))]),
        3 => Reply::says(""),
        4 => Reply::says("there"),
        5 => Reply::json(402, json!({ "error": { "message": "Insufficient Balance" } })),
        6 => Reply::json(401, json!({ "error": { "message": "Authentication Fails" } })),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("fails", &api, "all");
    chat.ask("go");
    assert_eq!(chat.said(), "there", "{}", chat.notices());
    let bodies = api.bodies();
    assert!(bodies[1]["stream_options"].is_object() && bodies[2]["stream_options"].is_null());
    assert!(result(&bodies[3]).contains("no tool nonsense") && last(&bodies[4]).contains("empty"));
    chat.ask("more");
    assert!(chat.notices().contains("nothing left to pay with"));
    chat.send(ToHost::prompt("again"));
    chat.until("a key is wanted", |t| t.status == Status::SignIn);
    assert_eq!(chat.thread.auth.first().map(|m| m.id.as_str()), Some(super::KEY_METHOD));
    chat.end();
}

#[test]
fn going_round_in_circles_is_stopped() {
    let api = api(|_, _| Reply::calls(&[("shell", json!({ "command": "echo same" }))]));
    let mut chat = Chat::open("circles", &api, "all");
    chat.ask("go");
    assert_eq!(api.bodies().len(), super::SAME_MOST);
    assert!(result(&api.bodies()[super::SAME_TOLD]).contains("3 times in a row") && chat.notices().contains("same call 6 times"));
    chat.end();
}

#[test]
fn a_command_outlives_its_wait_and_is_looked_at_again() {
    let api = api(|asked, n| match n {
        0 => Reply::calls(&[("shell", json!({ "command": "echo one; while [ ! -e go ]; do sleep 0.02; done; echo two", "timeout_seconds": 1 }))]),
        1 => Reply::calls(&[("write", json!({ "path": "go", "content": "" })), ("shell", json!({ "terminal": "t1" }))]),
        2 => {
            assert!(result(&asked.body).contains("two"));
            Reply::says("done")
        }
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("waits", &api, "all");
    chat.ask("go");
    assert!(result(&api.bodies()[1]).contains("one\n[still running after 1 s, as terminal t1"), "{}", result(&api.bodies()[1]));
    assert_eq!(chat.said(), "done");
    chat.end();
}

/// One it may not look into is asked about, then written as any other.
#[test]
fn a_file_of_keys_is_written_once_allowed() {
    let api = api(|_, n| match n {
        0 => Reply::calls(&[("read", json!({ "path": ".env" }))]),
        1 => Reply::calls(&[("write", json!({ "path": ".env", "content": "KEY=2" }))]),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("keys", &api, "ask");
    std::fs::write(chat.file(".env"), "KEY=1").unwrap();
    chat.send(ToHost::prompt("go"));
    let mut before = None;
    for _ in 0..2 {
        chat.until("it asks", |t| t.asking().is_some_and(|t| Some(t.permission.as_ref().unwrap().request) != before));
        let asked = chat.thread.asking().unwrap().permission.clone().unwrap();
        before = Some(asked.request);
        let yes = asked.options.iter().find(|o| o.kind.starts_with("allow")).map(|o| o.id.clone());
        chat.send(ToHost::Answer { request: asked.request, option: yes });
    }
    chat.until("it ends", |t| t.status == Status::Done && t.last_said() == Some("ok"));
    assert_eq!(std::fs::read_to_string(chat.file(".env")).unwrap(), "KEY=2", "{}", result(&api.bodies()[2]));
    chat.end();
}

#[test]
fn a_file_changed_or_not_read_is_not_written_over() {
    let api = api(|_, n| match n {
        0 | 2 | 4 => Reply::calls(&[("write", json!({ "path": "a", "content": "mine" }))]),
        1 => Reply::calls(&[("read", json!({ "path": "a" })), ("shell", json!({ "command": "echo theirs > a" }))]),
        3 => Reply::calls(&[("read", json!({ "path": "a" }))]),
        _ => Reply::says("ok"),
    });
    let mut chat = Chat::open("overwrites", &api, "all");
    std::fs::write(chat.file("a"), "yours").unwrap();
    chat.ask("go");
    let bodies = api.bodies();
    assert!(result(&bodies[1]).contains("have not read it") && result(&bodies[3]).contains("changed since you read it"));
    assert_eq!(std::fs::read_to_string(chat.file("a")).unwrap(), "mine");
    chat.end();
}

#[test]
fn a_turn_that_stopped_short_is_asked_to_go_on() {
    let on = |text: &str| nudge(text, End::Done, true).is_some();
    assert!(on("") && on("Let me check the tests:") && on("Found it. Now let me fix this.") && on("Сейчас посмотрю файл:"));
    assert!(on("<tool_call>{\"name\": \"read\"}</tool_call>"));
    assert!(!on("Done: the tests pass.") && !on("Let me know if you want more.") && !on("I changed `a.rs`.\n\nShall I commit?") && !on("Теперь всё проходит."));
    assert!(nudge("I'll wait for your word.", End::Done, false).is_none());
}
