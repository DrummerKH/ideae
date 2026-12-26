/// A fork's request lives in its upstream: its review is read and posted
/// on the repository its URL names, not the checkout's own.
#[test]
fn a_review_goes_to_the_repository_of_the_request_s_url() {
    let pr = |url: &str| super::Pr { number: 12, url: url.into(), state: super::PrState::Open, checks: super::Checks::None, failed: Default::default(), open_feedback: 0, open_threads: 0, review: Default::default(), asks: Vec::new(), conflicts: None, target: String::new(), head: String::new() };
    let upstream = pr("https://github.com/upstream/proj/pull/12");
    assert_eq!(super::reviews_endpoint(&upstream).unwrap(), ("github.com".to_string(), "repos/upstream/proj/pulls/12/reviews".to_string()));
    let args = super::review_refs_args(&upstream).unwrap();
    assert_eq!(args, ["pr", "view", "12", "--repo", "github.com/upstream/proj", "--json", "headRefOid,baseRefOid"]);
    let enterprise = pr("https://ghe.example.com/team/svc/pull/12");
    assert_eq!(super::reviews_endpoint(&enterprise).unwrap(), ("ghe.example.com".to_string(), "repos/team/svc/pulls/12/reviews".to_string()));
    assert_eq!(super::owner_repo(&enterprise.url), Some(("team".to_string(), "svc".to_string())));
    assert!(super::reviews_endpoint(&pr("https://github.com/upstream")).is_err());
    assert!(super::review_refs_args(&pr("not a url")).is_err());
}

/// Open requests as `gh` lists them, yours and those asking your review marked.
#[test]
fn open_requests_are_marked_yours_or_asking_you() {
    let listed: serde_json::Value = serde_json::from_str(r#"[
            {"number":7,"title":"Fix login","url":"https://github.com/o/r/pull/7","headRefName":"DEV-7_fixLogin","author":{"login":"ann"},"isCrossRepository":false,"isDraft":false},
            {"number":8,"title":"Mine","url":"https://github.com/o/r/pull/8","headRefName":"mine","author":{"login":"me"},"isCrossRepository":false,"isDraft":true},
            {"number":9,"title":"From a fork","url":"https://github.com/o/r/pull/9","headRefName":"main","author":{"login":"bob"},"isCrossRepository":true,"isDraft":false}
        ]"#).unwrap();
    let status: serde_json::Value = serde_json::from_str(r#"{"createdBy":[{"number":8}],"needsReview":[{"number":7}],"currentBranch":null}"#).unwrap();
    let open = super::parse_open(&listed, &status);
    assert_eq!(open.iter().map(|r| (r.number, r.for_me, r.mine, r.draft, r.cross)).collect::<Vec<_>>(), [(7, true, false, false, false), (8, false, true, true, false), (9, false, false, false, true)]);
    assert_eq!((open[0].head.as_str(), open[0].author.as_str(), open[0].url.as_str()), ("DEV-7_fixLogin", "ann", "https://github.com/o/r/pull/7"));
    assert!(super::parse_open(&listed, &serde_json::Value::Null).iter().all(|r| !r.for_me && !r.mine), "no status: nothing marked");
}

#[test]
fn a_fork_s_head_names_its_owner() {
    assert_eq!(super::head_of_fork("me/app", "fix"), "me:fix");
    assert_eq!(super::head_of_fork("", "fix"), "fix");
}

use super::{parse, parse_feedback};
use crate::pr::{Checks, PrState};

#[test]
fn a_remote_s_url_names_its_github_repository() {
    assert_eq!(super::repo_of_url("git@github.com:owner/repo.git").as_deref(), Some("github.com/owner/repo"));
    assert_eq!(super::repo_of_url("https://github.com/owner/repo").as_deref(), Some("github.com/owner/repo"));
    assert_eq!(super::repo_of_url("https://user@github.com/owner/repo.git/").as_deref(), Some("github.com/owner/repo"));
    assert_eq!(super::repo_of_url("ssh://git@ghe.example.com:22/team/app.git").as_deref(), Some("ghe.example.com/team/app"));
    assert_eq!(super::repo_of_url("/srv/git/repo"), None);
}

#[test]
fn states_and_checks() {
    let pr = |json: &str| parse(&serde_json::from_str(json).unwrap()).unwrap();
    let open = r#"{"number":5,"url":"u","state":"OPEN","isDraft":false,"statusCheckRollup":[
            {"status":"COMPLETED","conclusion":"SUCCESS"},{"status":"IN_PROGRESS","conclusion":""}]}"#;
    assert_eq!((pr(open).state, pr(open).checks), (PrState::Open, Checks::Pending));
    let failed = r#"{"number":5,"url":"u","state":"OPEN","isDraft":true,"statusCheckRollup":[
            {"name":"lint","status":"COMPLETED","conclusion":"FAILURE"},{"context":"ci/build","state":"ERROR"},{"name":"test","state":"SUCCESS"}]}"#;
    assert_eq!((pr(failed).state, pr(failed).checks), (PrState::Draft, Checks::Failed));
    assert_eq!(pr(failed).failed, ["ci/build", "lint"], "the failed checks by name");
    let merged = r#"{"number":67,"url":"u","state":"MERGED","isDraft":false,"statusCheckRollup":[{"state":"SUCCESS"}]}"#;
    assert_eq!((pr(merged).state, pr(merged).checks), (PrState::Merged, Checks::Passed));
    assert_eq!(pr(merged).label(), "#67 merged");
}

/// What the reviewers decided: the repository's word where it gives one, else each reviewer's last say; a
/// conflict with the base.
#[test]
fn a_pr_s_review_and_conflicts() {
    use crate::pr::Review;
    let pr = |json: &str| super::parse_listed(&serde_json::from_str(json).unwrap()).unwrap();
    let open = |rest: &str| format!(r#"{{"number":9,"url":"u","state":"OPEN","isDraft":false{rest}}}"#);
    assert_eq!(pr(&open(r#","reviewDecision":"APPROVED","mergeable":"MERGEABLE""#)).review, Review::Approved);
    assert_eq!(pr(&open(r#","reviewDecision":"CHANGES_REQUESTED""#)).review, Review::ChangesRequested);
    assert_eq!(pr(&open(r#","reviewDecision":"REVIEW_REQUIRED","reviews":{"nodes":[{"state":"APPROVED","author":{"login":"a"}}]}"#)).review, Review::Waiting, "the rules ask for more");
    assert_eq!(pr(&open("")).review, Review::Waiting, "nobody said anything");
    let said = |reviews: &str| pr(&open(&format!(r#","reviewDecision":null,"reviews":{{"nodes":[{reviews}]}}"#))).review;
    assert_eq!(said(r#"{"state":"APPROVED","author":{"login":"a"}},{"state":"COMMENTED","author":{"login":"a"}}"#), Review::Approved, "a comment says neither");
    assert_eq!(said(r#"{"state":"CHANGES_REQUESTED","author":{"login":"a"}},{"state":"APPROVED","author":{"login":"a"}}"#), Review::Approved, "the last say");
    assert_eq!(said(r#"{"state":"APPROVED","author":{"login":"a"}},{"state":"CHANGES_REQUESTED","author":{"login":"b"}}"#), Review::ChangesRequested, "one asks for changes");
    assert_eq!(said(r#"{"state":"CHANGES_REQUESTED","author":{"login":"a"}},{"state":"DISMISSED","author":{"login":"a"}}"#), Review::Waiting, "taken back");
    assert_eq!(pr(&open(r#","mergeable":"CONFLICTING""#)).conflicts, Some(true));
    assert_eq!(pr(&open(r#","mergeable":"MERGEABLE""#)).conflicts, Some(false));
    assert_eq!(pr(&open(r#","mergeable":"UNKNOWN""#)).conflicts, None, "not known yet: not that it merges");
    // The branch it goes into.
    assert_eq!(pr(&open(r#","baseRefName":"production""#)).target, "production");
    // The commit its branch is at there.
    assert_eq!(pr(&open(r#","headRefOid":"c0ffee""#)).head, "c0ffee");
    assert_eq!(pr(&open("")).target, "", "not told");
}

#[test]
fn a_pr_asked_for_among_many() {
    let v: serde_json::Value = serde_json::from_str(r#"{"number":7,"url":"https://github.com/o/r/pull/7","state":"OPEN","isDraft":false,
            "commits":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"nodes":[
                {"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"},{"__typename":"StatusContext","state":"PENDING"}]}}}}]},
            "reviewThreads":{"nodes":[{"isResolved":true},{"isResolved":false}]},
            "reviews":{"nodes":[{"state":"APPROVED","body":"lgtm"},{"state":"COMMENTED","body":" "},{"state":"CHANGES_REQUESTED","body":"tests"}]}}"#).unwrap();
    let pr = super::parse_listed(&v).unwrap();
    assert_eq!((pr.number, pr.state, pr.checks, pr.open_feedback), (7, PrState::Open, Checks::Pending, 2));
    // Air's mark counts the open thread alone: a review's own text is no line to answer.
    assert_eq!(pr.open_threads, 1);
    // No checks at all, and no PR of the branch.
    let bare: serde_json::Value = serde_json::from_str(r#"{"number":8,"url":"u","state":"MERGED","isDraft":false,"commits":{"nodes":[{"commit":{"statusCheckRollup":null}}]}}"#).unwrap();
    assert_eq!(super::parse_listed(&bare).map(|pr| (pr.state, pr.checks)), Some((PrState::Merged, Checks::None)));
    assert!(super::parse_listed(&serde_json::Value::Null).is_none());
}

/// Needs gh, a login and the network, in a clone of a GitHub repository
/// (`IDEAE_PR_ROOT`, of its branches `IDEAE_PR_BRANCHES`, comma-separated):
/// `cargo test live_lookup_all -- --ignored --nocapture`. Each PR it
/// finds is told as `lookup` tells it.
#[test]
#[ignore]
fn live_lookup_all() {
    let root = std::env::var("IDEAE_PR_ROOT").unwrap_or_else(|_| ".".into());
    let root = std::path::Path::new(&root);
    let branches: Vec<String> = std::env::var("IDEAE_PR_BRANCHES").unwrap_or_else(|_| "main".into()).split(',').map(str::to_string).collect();
    let all = super::lookup_all(root, &branches).expect("gh answered");
    let one = |branch: &String| super::lookup_all(root, std::slice::from_ref(branch)).ok().and_then(|mut v| v.pop().flatten());
    assert_eq!(all.len(), branches.len());
    for (branch, pr) in branches.iter().zip(&all) {
        println!("{branch}: {pr:?}");
        assert_eq!(*pr, one(branch), "{branch}");
    }
}

/// Needs gh and the network: `cargo test live_feedback -- --ignored --nocapture`.
#[test]
#[ignore]
fn live_feedback() {
    let pr = super::Pr { number: 13400, url: "https://github.com/cli/cli/pull/13400".into(), state: PrState::Open, checks: Checks::None, open_feedback: 0, open_threads: 0, review: Default::default(), asks: Vec::new(), conflicts: None, target: String::new(), head: String::new(), failed: Vec::new() };
    let f = super::CodeHost::feedback(&super::GitHub, std::path::Path::new("."), &pr).expect("gh answered");
    assert!(f.len() > 0);
    println!("{}", f.message(&pr));
}

#[test]
fn unresolved_threads_and_asking_reviews() {
    let v: serde_json::Value = serde_json::from_str(r#"{"data":{"repository":{"pullRequest":{"headRefOid":"c0ffee",
            "reviewThreads":{"nodes":[
                {"isResolved":true,"isOutdated":false,"path":"a.rs","line":3,"originalLine":3,"comments":{"nodes":[{"body":"done","author":{"login":"r"},"diffHunk":"@@"}]}},
                {"id":"PRRT_1","isResolved":false,"isOutdated":true,"path":"b.rs","line":null,"originalLine":9,"diffSide":"RIGHT","viewerCanReply":true,"viewerCanResolve":true,"comments":{"nodes":[
                    {"body":"rename this","url":"https://github.com/o/r/pull/5#discussion_r1","author":{"login":"rev"},"diffHunk":"@@ -1 +1 @@\n-old\n+new"},
                    {"body":"agreed","author":{"login":"me"},"diffHunk":""}]}},
                {"id":"PRRT_2","isResolved":false,"isOutdated":false,"path":"c.rs","line":4,"originalLine":4,"diffSide":"RIGHT","viewerCanReply":true,"viewerCanResolve":false,"comments":{"nodes":[{"body":"why?","author":{"login":"rev"}}]}},
                {"id":"PRRT_3","isResolved":false,"isOutdated":false,"path":"c.rs","line":2,"originalLine":2,"diffSide":"LEFT","comments":{"nodes":[{"body":"keep it","author":{"login":"rev"}}]}},
                {"id":"PRRT_4","isResolved":false,"isOutdated":false,"path":"d.rs","line":null,"originalLine":null,"comments":{"nodes":[{"body":"split this file","author":{"login":"rev"}}]}}]},
            "reviews":{"nodes":[{"state":"APPROVED","body":"lgtm","author":{"login":"x"}},{"state":"CHANGES_REQUESTED","body":"Needs tests","author":{"login":"rev"}}]}
        }}}}"#).unwrap();
    let f = parse_feedback(&v).unwrap();
    assert_eq!((f.len(), f.head.as_str()), (5, "c0ffee"));
    assert_eq!(f.threads[0].line, Some(9));
    assert!(f.threads[0].outdated);
    assert_eq!((f.threads[0].id.as_str(), f.threads[0].url.as_str(), f.threads[0].line_in_head()), ("PRRT_1", "https://github.com/o/r/pull/5#discussion_r1", None));
    // In the last commit, on the new side: in the code. On the old side: only in the list.
    assert_eq!((f.threads[1].line_in_head(), f.threads[1].can_reply, f.threads[1].can_resolve), (Some(4), true, false));
    assert_eq!((f.threads[2].left, f.threads[2].line_in_head()), (true, None));
    // On the file as a whole: no line, and not outdated.
    assert_eq!((f.threads[3].line, f.threads[3].outdated), (None, false));
    assert_eq!(f.reviews, vec![("rev".to_string(), "Needs tests".to_string())]);
    let pr = super::Pr { number: 5, url: "https://github.com/o/r/pull/5".into(), state: PrState::Open, checks: Checks::None, open_feedback: 2, open_threads: 2, review: Default::default(), asks: Vec::new(), conflicts: None, target: String::new(), head: String::new(), failed: Vec::new() };
    let message = f.message(&pr);
    assert!(message.contains("b.rs:9 (outdated"), "{message}");
    assert!(message.contains("rev: rename this"));
    assert!(message.contains("Review by rev:\nNeeds tests"));
}

/// What reviewers still ask, to the agent and in the count alike: each review asking in words since its reviewer's
/// last approval or dismissal; what asks anew told, though the count stays.
#[test]
fn what_reviewers_still_ask() {
    use serde_json::{Value, json};
    let review = |id: &str, state: &str, body: &str, who: &str| json!({"id": id, "state": state, "body": body, "author": {"login": who}});
    let all = vec![
        review("r1", "CHANGES_REQUESTED", "Needs tests", "a"),
        review("r2", "APPROVED", "", "a"),
        review("r3", "CHANGES_REQUESTED", "Rename it", "b"),
        review("r4", "CHANGES_REQUESTED", "And the docs", "b"),
        review("r5", "COMMENTED", "Why a thread here?", "c"),
        review("r6", "CHANGES_REQUESTED", "Split it", "d"),
        review("r7", "COMMENTED", "Still?", "d"),
        // A review dismissed is told so where it is: taken back with what its reviewer asked before it.
        review("r8", "COMMENTED", "And this?", "e"),
        review("r9", "DISMISSED", "No", "e"),
        review("r10", "CHANGES_REQUESTED", " ", "f"),
        review("r11", "CHANGES_REQUESTED", "Redo it", "g"),
        review("r12", "CHANGES_REQUESTED", "", "g"),
        json!({"id": "r13", "state": "APPROVED", "body": "", "author": null}),
    ];
    let v = json!({"data": {"repository": {"pullRequest": {"headRefOid": "c0ffee", "reviewThreads": {"nodes": []}, "reviews": {"nodes": all}}}}});
    // Its words on lines (g's second) take nothing of the first; one of no login (a deleted account's) clears nothing.
    let asked = [("b", "Rename it"), ("b", "And the docs"), ("c", "Why a thread here?"), ("d", "Split it"), ("d", "Still?"), ("g", "Redo it")].map(|(who, text)| (who.to_string(), text.to_string()));
    assert_eq!(parse_feedback(&v).unwrap().reviews, asked);
    let listed = |threads: &[&str], reviews: &[Value]| {
        let threads: Vec<Value> = threads.iter().map(|id| json!({"id": id, "isResolved": false})).collect();
        super::parse_listed(&json!({"number": 3, "url": "u", "state": "OPEN", "isDraft": false, "reviewThreads": {"nodes": threads}, "reviews": {"nodes": reviews}})).unwrap()
    };
    let pr = listed(&["t1"], &all);
    assert_eq!(pr.open_feedback, 1 + asked.len(), "the open thread and what the agent is sent");
    assert_eq!(pr.asks, ["t1", "r3", "r4", "r5", "r6", "r7", "r11"]);
    // Asked again after a push, the first answered by an approval: the count stays, and it is told.
    let (asks, approves) = (review("r1", "CHANGES_REQUESTED", "Needs tests", "a"), review("r2", "APPROVED", "", "a"));
    let before = listed(&["t1"], std::slice::from_ref(&asks));
    let again = listed(&["t1"], &[asks.clone(), approves.clone(), review("r3", "CHANGES_REQUESTED", "Fix the race", "a")]);
    assert_eq!((before.open_feedback, again.open_feedback, again.new_asks(&before)), (2, 2, Some(1)));
    assert_eq!(before.new_asks(&before), None, "nothing new");
    // A thread resolved and another opened: told.
    assert_eq!(listed(&["t2"], std::slice::from_ref(&asks)).new_asks(&before), Some(1));
    // Two reviewers ask, the newer approves: nothing new, nothing told.
    let two = listed(&[], &[asks.clone(), review("r5", "CHANGES_REQUESTED", "Rename it", "b")]);
    let one = listed(&[], &[asks.clone(), review("r5", "CHANGES_REQUESTED", "Rename it", "b"), review("r6", "APPROVED", "", "b")]);
    assert_eq!((one.open_feedback, one.new_asks(&two)), (1, None));
    let approved = listed(&["t1"], &[asks, approves]);
    assert_eq!((approved.open_feedback, approved.new_asks(&before)), (1, None), "approved: nothing asked, nothing told");
}

#[test]
fn a_failed_log_keeps_its_lines_and_their_end() {
    let log = (0..300).map(|i| format!("build\tRun tests\t2024-05-01T10:00:00.1234567Z line {i}")).collect::<Vec<_>>().join("\n");
    let tail = super::log_tail(&log);
    assert!(tail.starts_with("line 180\n") && tail.ends_with("line 299"), "{tail}");
}
