use super::*;

const MERGED: &str = r#"[
        {"number":10,"title":"Squashed","headRefName":"squashed","headRefOid":"aaa","mergedAt":"2026-11-10T12:00:00Z","headRepository":{"name":"Repo"},"headRepositoryOwner":{"login":"Me"},"isCrossRepository":false},
        {"number":11,"title":"Merged in","headRefName":"merged-in","headRefOid":"old","mergedAt":"2026-11-11T12:00:00Z","headRepository":{"name":"repo"},"headRepositoryOwner":{"login":"me"},"isCrossRepository":false},
        {"number":12,"title":"Kept working","headRefName":"kept","headRefOid":"ccc","mergedAt":"2026-11-12T12:00:00Z","headRepository":{"name":"repo"},"headRepositoryOwner":{"login":"me"},"isCrossRepository":false},
        {"number":13,"title":"From a fork","headRefName":"forked","headRefOid":"ddd","mergedAt":"2026-11-12T12:00:00Z","headRepository":{"name":"repo"},"headRepositoryOwner":{"login":"other"},"isCrossRepository":true},
        {"number":14,"title":"Again","headRefName":"again","headRefOid":"eee","mergedAt":"2026-11-01T12:00:00Z","headRepository":{"name":"repo"},"headRepositoryOwner":{"login":"me"},"isCrossRepository":false},
        {"number":15,"title":"Task","headRefName":"task","headRefOid":"fff","mergedAt":"2026-11-01T12:00:00Z","headRepository":{"name":"repo"},"headRepositoryOwner":{"login":"me"},"isCrossRepository":false},
        {"number":16,"title":"Main","headRefName":"main","headRefOid":"ggg","mergedAt":"2026-11-01T12:00:00Z","headRepository":{"name":"repo"},"headRepositoryOwner":{"login":"me"},"isCrossRepository":false},
        {"number":17,"title":"Late","headRefName":"late","headRefOid":"hhh","mergedAt":"2026-11-13T12:00:00Z","headRepository":{"name":"repo"},"headRepositoryOwner":{"login":"me"},"isCrossRepository":false}
    ]"#;
const OPEN: &str = r#"[{"number":20,"title":"Again, more","headRefName":"again","headRefOid":"x","mergedAt":null,"headRepository":{"name":"repo"},"headRepositoryOwner":{"login":"me"},"isCrossRepository":false}]"#;

fn at(iso: &str) -> u64 {
    // Seconds of a day in November 2026, for the tests' dates.
    let day: u64 = iso[8..10].parse().unwrap();
    let hour: u64 = iso[11..13].parse().unwrap();
    1_793_491_200 + (day - 1) * 86_400 + hour * 3600
}

fn branch(name: &str, tip: &str, time: &str, in_default: bool) -> RemoteBranch {
    RemoteBranch { name: name.into(), tip: tip.into(), time: at(time), in_default }
}

#[test]
fn the_clock_of_the_tests() {
    assert_eq!(format!("{}.000Z", ideae_core::time::iso(at("2026-11-10T12") as i64)), "2026-11-10T12:00:00.000Z");
}

#[test]
fn which_branches_go() {
    let branches = [
        // Squash-merged: its tip is not in main, but is what was merged.
        branch("squashed", "aaa", "2026-11-10T11", false),
        // Merged with a merge commit: its tip is in main.
        branch("merged-in", "bbb", "2026-11-11T10", true),
        // A commit after the merge, in no PR.
        branch("kept", "c2", "2026-11-12T15", false),
        branch("forked", "ddd", "2026-11-12T10", false),
        // A new PR of the same branch is open.
        branch("again", "eee", "2026-11-01T10", false),
        // A task of the app has it checked out.
        branch("task", "fff", "2026-11-01T10", false),
        branch("main", "ggg", "2026-11-01T10", true),
        branch("HEAD", "ggg", "2026-11-01T10", true),
        // In main, but committed after the merge: someone went on.
        branch("late", "h2", "2026-11-14T10", true),
        // No PR at all.
        branch("lonely", "iii", "2026-11-01T10", true),
    ];
    let in_use: HashSet<String> = ["task".to_string()].into();
    let got = select(&parse_prs(MERGED), &parse_prs(OPEN), &branches, "main", &in_use, Some("me/repo"));
    let names: Vec<&str> = got.iter().map(|b| b.branch.as_str()).collect();
    assert_eq!(names, ["merged-in", "squashed"]);
    assert_eq!(got[1], MergedBranch { branch: "squashed".into(), number: 10, title: "Squashed".into(), merged: "2026-11-10".into() });
}

#[test]
fn a_fork_is_told_by_its_repository() {
    // Origin is the fork: its PRs to upstream are cross-repository, yet their heads are origin's.
    let prs = parse_prs(MERGED);
    let branches = [branch("forked", "ddd", "2026-11-12T10", false)];
    let none = HashSet::new();
    assert_eq!(select(&prs, &[], &branches, "main", &none, Some("other/repo")).len(), 1);
    assert!(select(&prs, &[], &branches, "main", &none, Some("me/repo")).is_empty());
    // Origin's repository unknown (not on GitHub): forks are left out.
    assert!(select(&prs, &[], &branches, "main", &none, None).is_empty());
}

#[test]
fn the_latest_merge_of_a_name_counts() {
    let json = r#"[
            {"number":1,"title":"First","headRefName":"b","headRefOid":"one","mergedAt":"2026-11-01T12:00:00Z","isCrossRepository":false},
            {"number":2,"title":"Second","headRefName":"b","headRefOid":"two","mergedAt":"2026-11-05T12:00:00Z","isCrossRepository":false}]"#;
    let prs = parse_prs(json);
    let none = HashSet::new();
    let got = select(&prs, &[], &[branch("b", "two", "2026-11-05T10", false)], "main", &none, None);
    assert_eq!(got.iter().map(|b| b.number).collect::<Vec<_>>(), [2]);
    // The tip of the first merge, the second not in: work since.
    assert!(select(&prs, &[], &[branch("b", "one", "2026-11-01T10", false)], "main", &none, None).is_empty());
}

#[test]
fn remote_urls() {
    assert_eq!(owner_repo("git@github.com:Me/Repo.git").as_deref(), Some("me/repo"));
    assert_eq!(owner_repo("https://github.com/me/repo").as_deref(), Some("me/repo"));
    assert_eq!(owner_repo("ssh://git@ghe.example.com:2222/me/repo.git/").as_deref(), Some("me/repo"));
    assert_eq!(owner_repo("/tmp/origin.git"), None);
}

/// A local origin: one branch deleted, one gone already, one its
/// hook refuses; the remote-tracking refs follow.
#[cfg(unix)]
#[test]
fn deletes_from_a_local_origin() {
    use std::process::Command;
    let root = std::env::temp_dir().join(format!("ideae-merged-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git").current_dir(dir).args(["-c", "user.name=T", "-c", "user.email=t@example.com"]).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // With main as the remote's HEAD, as git 2.48+ then makes origin/HEAD on fetch.
    git(&root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(&root, &["init", "-q", "-b", "main", "repo"]);
    let repo = root.join("repo");
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&repo, &["remote", "add", "origin", "../origin.git"]);
    for to in ["main", "done", "gone", "kept"] {
        git(&repo, &["push", "-q", "origin", &format!("main:{to}")]);
    }
    git(&repo, &["fetch", "-q", "origin"]);
    git(&root.join("origin.git"), &["branch", "-D", "gone"]);
    crate::testing::script(&root.join("origin.git/hooks/update"), "#!/bin/sh\n[ \"$1\" = refs/heads/kept ] && exit 1\nexit 0\n");
    let done = delete(&repo, &["done".into(), "gone".into(), "kept".into()]);
    assert_eq!(done.deleted, ["gone", "done"]);
    assert_eq!(done.failed.iter().map(|(b, _)| b.as_str()).collect::<Vec<_>>(), ["kept"]);
    let left = git(&repo, &["for-each-ref", "--format=%(refname:strip=3)", "refs/remotes/origin"]);
    assert_eq!(left.lines().filter(|b| *b != "HEAD").collect::<Vec<_>>(), ["kept", "main"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_push_told_branch_by_branch() {
    let stdout = "To github.com:me/repo.git\n-\t:refs/heads/a\t[deleted]\n!\t:refs/heads/b\t[remote rejected] (protected branch hook declined)\nDone\n";
    let stderr = "error: unable to delete 'c': remote ref does not exist\nerror: failed to push some refs";
    let asked = ["a", "b", "c", "d"].map(String::from);
    let done = parse_push(stdout, stderr, &asked);
    assert_eq!(done.deleted, ["a", "c"]);
    assert_eq!(done.failed[0], ("b".to_string(), "protected: protected branch hook declined".to_string()));
    assert_eq!(done.failed[1].0, "d");
}
