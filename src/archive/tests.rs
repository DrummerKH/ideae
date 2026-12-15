use super::*;
use crate::pr::PrState;

fn profile(id: &str, kind: Kind) -> Profile {
    Profile { id: id.into(), name: id.into(), kind, command: kind.program().into(), env: Default::default(), ..Default::default() }
}

#[test]
fn short_ids_of_whatever_an_archive_says() {
    assert_eq!(CommitLine { sha: "0123456789ab".into(), subject: String::new() }.short(), "01234567");
    assert_eq!(prefix("ééééééééé", 8), "éééééééé");
    assert_eq!(prefix("abc", 8), "abc");
}

/// A review is archived a review: its Push asks first once restored.
/// Others write nothing of it, as before.
#[test]
fn a_review_is_archived_a_review() {
    let review = Meta { reviewing: true, ..meta_with(&[]) };
    let written = serde_json::to_string(&review).unwrap();
    assert!(serde_json::from_str::<Meta>(&written).unwrap().reviewing);
    assert!(!serde_json::to_string(&meta_with(&[])).unwrap().contains("reviewing"));
}

fn meta_with(sessions: &[(&str, Option<&str>)]) -> Meta {
    Meta {
        title: "Fix login".into(),
        sessions: sessions.iter().map(|(p, id)| SessionMeta { profile: p.to_string(), name: p.to_string(), id: id.map(str::to_string), ..Default::default() }).collect(),
        unpushed: vec![CommitLine { sha: "a".repeat(40), subject: "wip".into() }],
        uncommitted: vec!["f.txt".into()],
        ..Default::default()
    }
}

#[test]
fn a_merged_pr_starts_from_origin_an_open_one_offers_its_branch() {
    let all = [profile("claude", Kind::Claude), profile("other", Kind::Generic)];
    let meta = meta_with(&[("claude", Some("s-1"))]);
    let merged = PrNow { state: PrState::Merged, head: "fix".into() };
    let open = PrNow { state: PrState::Open, head: "fix".into() };
    let o = offer(&meta, Some(&merged), &all, None, false);
    assert_eq!((o.start, o.pr_branch, o.commits, o.changes), (Start::Origin, None, 1, 1));
    assert_eq!(o.conversation, Conversation::Resume { profile: all[0].clone(), session: 0, id: "s-1".into() });
    let o = offer(&meta, Some(&open), &all, None, false);
    assert_eq!((o.start, o.pr_branch.as_deref()), (Start::PrBranch("fix".into()), Some("fix")));
    assert_eq!(offer(&meta, None, &all, None, false).start, Start::Origin, "no PR known");
    // A summary when asked, or when the profile is gone or cannot resume.
    assert!(matches!(offer(&meta, None, &all, None, true).conversation, Conversation::Summary { profile: Some(p), .. } if p.id == "claude"));
    let gone = offer(&meta, None, &all[1..], Some(&all[1]), false);
    assert!(matches!(&gone.conversation, Conversation::Summary { profile: Some(p), why } if p.id == "other" && why.contains("no longer")), "{gone:?}");
    let generic = offer(&meta_with(&[("other", Some("x"))]), None, &all, None, false);
    assert!(matches!(generic.conversation, Conversation::Summary { .. }));
}

#[test]
fn the_note_tells_the_story() {
    let mut meta = meta_with(&[]);
    meta.archived = 1_760_000_000;
    meta.worktree = PathBuf::from("/w/repo.worktrees/fix");
    meta.pr = Some(PrMeta { number: 12, url: "https://example.com/pr/12".into(), state: "open".into() });
    meta.commits = vec![CommitLine { sha: "abcdef1234".into(), subject: "Fix the form".into() }];
    let restored = Restored { path: "/w/repo.worktrees/fix-2".into(), branch: "fix-2".into(), start_word: "origin's main branch".into(), commits: Applied::Done, changes: Applied::Failed { why: "patch does not apply".into(), kept: "/g/p.patch".into() }, ..Default::default() };
    let text = note(&meta, Some(&PrNow { state: PrState::Merged, head: "fix".into() }), &restored);
    for part in [
        "archived on 2025-10-09",
        "/w/repo.worktrees/fix-2",
        "PR #12 (https://example.com/pr/12), which is merged",
        "re-check the current code",
        "- abcdef12 Fix the form",
        "The 1 commit that was on no remote has been applied again",
        "the patch is at /g/p.patch",
        "comes in my next message",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    meta.pr = None;
    let told = summary(&meta, None, &Restored { commits: Applied::Left, ..restored });
    assert!(told.contains("no pull request") && told.contains("not brought back") && told.contains("The task: Fix login"), "{told}");
}

#[test]
fn names_stay_inside() {
    assert_eq!(safe_rel("a/b.jsonl"), Some(PathBuf::from("a/b.jsonl")));
    assert_eq!(safe_rel("../x"), None);
    assert_eq!(safe_rel("/etc/x"), None);
    assert_eq!(archive_name(Path::new("s/x.jsonl")).as_deref(), Some("s/x.jsonl"));
    assert_eq!(new_key("feat/DEV-1 x", 5), "feat-DEV-1-x-5");
    assert_eq!(key_of(&file_of(Path::new("/a"), Path::new("/w/repo"), "k-1")), "k-1");
    assert!(project_dir(Path::new("/a"), Path::new("/w/repo")).file_name().unwrap().to_string_lossy().starts_with("repo-"));
}

#[test]
fn old_archives_are_cleaned_up() {
    let dir = std::env::temp_dir().join(format!("ideae-archive-age-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = dir.join("repo-1");
    std::fs::create_dir_all(&project).unwrap();
    let now = crate::state::now();
    let made = |name: &str, days: u64| {
        let path = project.join(name);
        std::fs::write(&path, "x").unwrap();
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(now - days * 86_400);
        File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
        path
    };
    let old = made("old-1.tar.gz", 100);
    let new = made("new-1.tar.gz", 10);
    let put_off = made("later-1.tar.gz", 300);
    set_deferred(&dir, &put_off, Some(Deferred { since: now, until: None })).unwrap();
    let half = made(".old-1.tar.gz.tmp1", 2);
    assert_eq!(clean_up(&dir, 0, now), 0, "off");
    assert!(old.exists() && !half.exists(), "what was left half-made goes anyway");
    assert_eq!(clean_up(&dir, 90 * 86_400, now), 1);
    assert!(!old.exists() && new.exists());
    assert!(put_off.exists(), "a deferred task stays, however old");
    // Back to an archive like the others, its age from now.
    set_deferred(&dir, &put_off, None).unwrap();
    assert_eq!(clean_up(&dir, 90 * 86_400, now), 0);
    assert!(put_off.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

// Scripted with sh, which Windows lacks.
#[cfg(unix)]
use crate::testing::sh;

/// A task with a Claude Code session (and a subagent's file), a commit
/// on no remote, a changed file and a new binary one: archived, its
/// worktree removed, restored from origin with all of it back, the
/// transcript under the new worktree's folder by the same id.
#[cfg(unix)]
#[test]
fn a_task_goes_into_an_archive_and_comes_back() {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = crate::testing::fresh("archive");
    // SAFETY: under the lock the tests share; the chat's journal goes next to this state.
    unsafe { std::env::set_var("IDEAE_STATE", dir.join("state.json")) };
    sh(&dir, "git init -q --bare remote.git; git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t
            echo one > f.txt; git add f.txt; git commit -qm base; git remote add origin ../remote.git; git push -q origin main
            git fetch -q origin; git worktree add -q -b fix ../fix origin/main
            cd ../fix; echo pushed > p.txt; git add p.txt; git commit -qm 'pushed one'; git push -q origin fix
            echo two >> f.txt; git commit -qam 'not pushed'
            echo changed >> f.txt; printf 'bin\\000ary' > new.bin
            git update-index --assume-unchanged f.txt");
    let (repo, task) = (dir.join("repo").canonicalize().unwrap(), dir.join("fix").canonicalize().unwrap());
    let unpushed_now = unpushed(&task);
    assert_eq!(unpushed_now.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["not pushed"], "the pushed commit is on a remote");

    let config = dir.join("claude");
    let mut claude = Profile::claude_code();
    claude.env.insert("CLAUDE_CONFIG_DIR".into(), config.display().to_string());
    let projects = config.join("projects").join(crate::agents::claude::project_dir(&task));
    std::fs::create_dir_all(projects.join("s-1/subagents")).unwrap();
    std::fs::write(projects.join("s-1.jsonl"), "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Done with the form.\"}]}}\n").unwrap();
    std::fs::write(projects.join("s-1/subagents/agent-a.jsonl"), "{}\n").unwrap();
    let chat = crate::acp::journal_path(&task);
    std::fs::create_dir_all(chat.parent().unwrap()).unwrap();
    std::fs::write(&chat, "{\"op\":\"Title\",\"title\":\"login\"}\n").unwrap();
    // What its subagent did, beside it.
    let children = ideae_core::acp::children_dir(&chat);
    std::fs::create_dir_all(&children).unwrap();
    std::fs::write(children.join("acp-c1.jsonl"), "{\"sessionUpdate\":\"agent_message_chunk\"}\n").unwrap();
    // Its results, out of git.
    ideae_core::out::ensure_excluded(&task);
    std::fs::create_dir_all(task.join(".ideae/out/shots")).unwrap();
    std::fs::write(task.join(".ideae/out/report.md"), "# found").unwrap();
    std::fs::write(task.join(".ideae/out/shots/a.png"), b"\x89PNG").unwrap();
    // What it was given, beside them.
    std::fs::create_dir_all(task.join(".ideae/in")).unwrap();
    std::fs::write(task.join(".ideae/in/image.png"), b"\x89PNG").unwrap();

    let base = git(&task, &["merge-base", "HEAD", "origin/main"]).unwrap().trim().to_string();
    let meta = Meta {
        title: "Fix login".into(),
        project: repo.clone(),
        worktree: task.clone(),
        branch: "fix".into(),
        base,
        sessions: vec![SessionMeta { profile: "claude".into(), name: "Claude Code".into(), kind: Kind::Claude, id: Some("s-1".into()), ..Default::default() }],
        kept: vec![crate::state::Kept { path: Some(".ideae/out/report.md".into()), found: true, ..Default::default() }],
        memo: "Acme, jane@acme.example".into(),
        ..Default::default()
    };
    let index_before = std::fs::read(git(&task, &["rev-parse", "--path-format=absolute", "--git-path", "index"]).unwrap().trim()).unwrap();
    let archives = dir.join("archive");
    // Somewhere it cannot be written: nothing is left, nothing changed.
    std::fs::write(dir.join("a-file"), "").unwrap();
    let refused = write(Job { meta: meta.clone(), profiles: vec![Some(claude.clone())], dest: dir.join("a-file/x/k.tar.gz") });
    assert!(refused.is_err());
    let dest = file_of(&archives, &repo, "fix-1");
    let written = write(Job { meta, profiles: vec![Some(claude.clone())], dest: dest.clone() }).unwrap();
    assert_eq!(std::fs::read(git(&task, &["rev-parse", "--path-format=absolute", "--git-path", "index"]).unwrap().trim()).unwrap(), index_before, "its index untouched");
    assert_eq!(written.said.as_deref(), Some("Done with the form."));
    assert_eq!(written.uncommitted, ["f.txt", "new.bin"], "one marked assume-unchanged too");
    assert_eq!(written.commits.len(), 2);
    let names: Vec<String> = entries(&dest).unwrap().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["task.json", "sessions/0/s-1.jsonl", "sessions/0/s-1/subagents/agent-a.jsonl", "out/report.md", "out/shots/a.png", "in/image.png", "chat-children/acp-c1.jsonl", BUNDLE, PATCH, CHAT]);
    // Its sessions taken out for reading, and nothing else.
    let out = dir.join("extracted");
    assert_eq!(extract_sessions(&dest, &out).unwrap(), ["sessions/0/s-1.jsonl", "sessions/0/s-1/subagents/agent-a.jsonl", CHAT]);
    assert_eq!(std::fs::read_to_string(out.join(CHAT)).unwrap(), "{\"op\":\"Title\",\"title\":\"login\"}\n");
    assert!(!out.join("out").exists());
    let listed = list(&archives);
    assert_eq!((listed.len(), listed[0].meta.title.as_str(), listed[0].key()), (1, "Fix login", "fix-1".to_string()));
    // Its note: the task's, one written on the archive over it, its own again.
    assert_eq!(listed[0].memo, "Acme, jane@acme.example");
    set_memo(&archives, &dest, Some("Acme: answered, waits for logs #support")).unwrap();
    let noted = list(&archives);
    assert_eq!(noted[0].memo, "Acme: answered, waits for logs #support");
    let fields = noted[0].fields("repo");
    assert!(fields.matches(&crate::found::words("#SUPPORT login")) && fields.matches(&crate::found::words("not pushed")), "its note and its commits");
    let shown = ["title", "note lead"];
    assert_eq!(fields.hit(&crate::found::words("logs"), &shown), None, "its row shows the note's first line");
    assert_eq!(fields.hit(&crate::found::words("logs pushed"), &shown).map(|h| h.field), Some("commit"));
    set_memo(&archives, &dest, None).unwrap();
    assert_eq!(list(&archives)[0].memo, "Acme, jane@acme.example");
    assert!(std::fs::read(&dest).unwrap().starts_with(&[0x28, 0xb5, 0x2f, 0xfd]), "zstd");
    // One of before zstd, gzip, is read the same; archived again by its key, it is replaced.
    let old = dest.with_file_name(format!("old-1{GZ_EXT}"));
    let tar = zstd::decode_all(File::open(&dest).unwrap()).unwrap();
    let mut gz = flate2::write::GzEncoder::new(File::create(&old).unwrap(), flate2::Compression::default());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap();
    assert_eq!(entries(&old).unwrap(), entries(&dest).unwrap());
    assert_eq!(read_meta(&old).unwrap().title, "Fix login");
    assert_eq!(read_meta(&old).unwrap().kept, [crate::state::Kept { path: Some(".ideae/out/report.md".into()), found: true, ..Default::default() }], "its tabs under it, as they were");
    assert_eq!(key_of(&old), "old-1");
    assert_eq!(list(&archives).len(), 2);
    // A note of an archive deleted goes with it.
    set_memo(&archives, &old, Some("gone with it")).unwrap();
    let kept_aside = dir.join("old-aside");
    std::fs::rename(&old, &kept_aside).unwrap();
    assert_eq!(list(&archives).len(), 1);
    assert!(!read_memos(&archives).values().any(|m| m == "gone with it"));
    std::fs::rename(&kept_aside, &old).unwrap();
    assert_eq!(list(&archives).iter().find(|a| a.file == old).map(|a| a.memo.as_str()), Some("Acme, jane@acme.example"), "back, it has its own");
    let again = write(Job { meta: written.clone(), profiles: vec![None], dest: file_of(&archives, &repo, "old-1") }).unwrap();
    assert_eq!(again.title, "Fix login");
    assert!(!old.exists(), "the gzip one replaced");
    std::fs::remove_file(file_of(&archives, &repo, "old-1")).unwrap();

    // Gone, as an archive leaves it.
    crate::git::remove_task_worktree(&repo, &task, "fix", false).unwrap();
    assert!(!task.exists() && !crate::git::branch_exists(&repo, "fix"));
    assert!(!git(&repo, &["worktree", "list", "--porcelain"]).unwrap().contains(&*task.to_string_lossy()), "out of git's list at once");
    assert!(!chat.exists(), "the chat went with its task");

    let plan = Plan { start: Start::Origin, branch: crate::git::free_branch_name(&repo, "fix"), commits: true, changes: true, profiles: vec![Some(claude)], copy_env: false };
    assert_eq!(plan.branch, "fix-2", "origin has a fix");
    // An archive it cannot read: no worktree or branch is left of the try.
    let broken = Plan { branch: "broken".into(), ..plan.clone() };
    assert!(restore(&repo, &dir.join("a-file"), &written, &broken).is_err());
    assert!(!crate::git::branch_exists(&repo, "broken"), "its branch went with it");
    assert!(!git(&repo, &["worktree", "list"]).unwrap().contains("broken"), "and its worktree");
    let restored = restore(&repo, &dest, &written, &plan).unwrap();
    let at = &restored.path;
    assert_eq!((&restored.commits, &restored.changes, restored.placed), (&Applied::Done, &Applied::Done, 2));
    assert_eq!(git(at, &["log", "-1", "--format=%s"]).unwrap().trim(), "not pushed");
    assert_eq!(std::fs::read_to_string(at.join("f.txt")).unwrap(), "one\ntwo\nchanged\n");
    assert_eq!(std::fs::read(at.join("new.bin")).unwrap(), b"bin\0ary");
    assert!(!at.join("p.txt").exists(), "from origin's main, not the old branch");
    assert!(std::fs::read_to_string(crate::acp::journal_path(at)).unwrap().contains("login"), "the chat back, for the new worktree");
    assert!(ideae_core::acp::children_dir(&crate::acp::journal_path(at)).join("acp-c1.jsonl").is_file(), "its subagents' with it");
    assert_eq!(std::fs::read_to_string(at.join(".ideae/out/report.md")).unwrap(), "# found", "its results back");
    let made = std::fs::metadata(at.join(".ideae/out/report.md")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    assert_eq!(made, written.archived, "as old as the archive: not taken for a result its agent just made");
    assert!(at.join(".ideae/out/shots/a.png").is_file());
    assert_eq!(std::fs::read(at.join(".ideae/in/image.png")).unwrap(), b"\x89PNG", "what it was given back");
    assert!(git(at, &["status", "--porcelain"]).unwrap().lines().all(|l| !l.contains(".ideae")), "and out of git");
    let moved = config.join("projects").join(crate::agents::claude::project_dir(at));
    assert!(moved.join("s-1.jsonl").is_file() && moved.join("s-1/subagents/agent-a.jsonl").is_file(), "the session under the new folder, by its id");
    let claude = Profile { env: [("CLAUDE_CONFIG_DIR".to_string(), config.display().to_string())].into(), ..Profile::claude_code() };
    assert_eq!(crate::agents::Kind::Claude.adapter().transcript(&claude, at, Some("s-1")), Some(moved.join("s-1.jsonl")));

    // Again, where the patch no longer applies: kept, and said where.
    sh(&repo, "echo other > f.txt; git commit -qam moved; git push -q origin main");
    let plan = Plan { branch: crate::git::free_branch_name(&repo, "fix"), commits: false, profiles: vec![None], ..plan };
    let again = restore(&repo, &dest, &written, &plan).unwrap();
    assert_eq!(again.commits, Applied::Left);
    let Applied::Failed { kept, .. } = &again.changes else { panic!("{:?}", again.changes) };
    assert!(Path::new(kept).is_file(), "the patch kept");
    assert!(again.left_something());

    // What a run that ended left in the trash goes at the next.
    let left = dir.join(".ideae-trash/fix-1-1/deep");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("f"), "x").unwrap();
    // A read-only folder is deleted; one a link points to, elsewhere, is not touched.
    let outside = dir.join("outside/ro");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("kept"), "x").unwrap();
    sh(&dir, "chmod 0555 outside/ro; mkdir -p .ideae-trash/fix-1-1/cache/ro; touch .ideae-trash/fix-1-1/cache/ro/f; chmod 0555 .ideae-trash/fix-1-1/cache/ro
            ln -s ../../../outside/ro .ideae-trash/fix-1-1/linked; ln -s ../../outside .ideae-trash/fix-1-1/cache/up");
    crate::git::empty_trash(&dir);
    assert!(!dir.join(".ideae-trash").exists());
    assert!(outside.join("kept").is_file(), "not followed into");
    use std::os::unix::fs::PermissionsExt as _;
    assert_eq!(std::fs::metadata(&outside).unwrap().permissions().mode() & 0o777, 0o555, "nor made writable");
    sh(&dir, "chmod 0755 outside/ro");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chat is archived without a bundle or a patch, whatever its agent
/// committed or left: its files as they are, back in its folder when it
/// is restored.
#[cfg(unix)]
#[test]
fn a_chat_is_archived_with_its_files_not_its_git() {
    let dir = crate::testing::fresh("archive-chat");
    sh(&dir, "git init -q -b main chats; cd chats; git config user.email t@t; git config user.name t; git commit -q --allow-empty -m Chats
            git worktree add -q -b chat-1 ../chat-1; cd ../chat-1; mkdir notes; echo plan > notes/plan.md; echo x > committed.txt; git add committed.txt; git commit -qm 'by its agent'
            echo loose > run.sh; mkdir -p .ideae/out; echo r > .ideae/out/said.md");
    let (repo, chat) = (dir.join("chats").canonicalize().unwrap(), dir.join("chat-1").canonicalize().unwrap());
    let meta = Meta { title: "A chat".into(), project: repo.clone(), worktree: chat.clone(), branch: "chat-1".into(), chat: true, ..Default::default() };
    let dest = file_of(&dir.join("archive"), &repo, "chat-1-1");
    let written = write(Job { meta, profiles: Vec::new(), dest: dest.clone() }).unwrap();
    assert!(written.unpushed.is_empty() && written.uncommitted.is_empty(), "{written:?}");
    let names: Vec<String> = entries(&dest).unwrap().into_iter().map(|(n, _)| n).collect();
    assert!(!names.iter().any(|n| n == BUNDLE || n == PATCH), "{names:?}");
    for name in ["out/said.md", "files/committed.txt", "files/notes/plan.md", "files/run.sh"] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
    assert!(!names.iter().any(|n| n.starts_with("files/.git") || n.starts_with("files/.ideae")), "{names:?}");
    crate::git::remove_task_worktree(&repo, &chat, "chat-1", false).unwrap();
    let plan = Plan { start: Start::Origin, branch: "chat-2".into(), commits: true, changes: true, profiles: Vec::new(), copy_env: false };
    let restored = restore(&repo, &dest, &written, &plan).unwrap();
    assert_eq!((&restored.commits, &restored.changes), (&Applied::None, &Applied::None));
    assert_eq!(std::fs::read_to_string(restored.path.join("notes/plan.md")).unwrap(), "plan\n");
    assert_eq!(std::fs::read_to_string(restored.path.join("run.sh")).unwrap(), "loose\n");
    // What it would not keep stops the archive, the folder left as it is.
    sh(&restored.path, "ln -s notes/plan.md latest.md");
    let meta = Meta { title: "A chat".into(), project: repo.clone(), worktree: restored.path.clone(), branch: "chat-2".into(), chat: true, ..Default::default() };
    let refused = write(Job { meta, profiles: Vec::new(), dest: file_of(&dir.join("archive"), &repo, "chat-2-1") }).unwrap_err();
    assert!(refused.contains("latest.md") && refused.starts_with("Not archived"), "{refused}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A task's worktree an agent left on no branch: its commits on its own
/// branch alone are its to keep, not another branch's.
#[cfg(unix)]
#[test]
fn a_detached_task_s_own_branch_is_not_another_branch() {
    let dir = crate::testing::fresh("archive-detached");
    crate::testing::new_repo(&dir, "echo one > f; git add f; git commit -qm base
            git worktree add -q -b task ../wt; cd ../wt; echo two >> f; git commit -qam mine; git checkout -q --detach");
    let wt = dir.join("wt");
    assert!(unpushed(&wt).is_empty(), "as before: the branch task has it");
    assert_eq!(unpushed_of(&wt, "task").len(), 1, "the task's branch goes with it");
    let _ = std::fs::remove_dir_all(&dir);
}
