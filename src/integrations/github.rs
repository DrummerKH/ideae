//! GitHub as a code host and its issues, through `gh`: run here, where the
//! user signed in. No `gh`, no login, no GitHub remote: nothing known.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{CodeHost, IntError, ListedPr};
use crate::pr::{Checks, Feedback, Pr, PrState, Review, Thread};

pub struct GitHub;

fn gh_run(root: &Path, args: &[&str]) -> Result<Vec<u8>, IntError> {
    let out = gh_for(root)
        .ok_or_else(|| IntError::NoRepository("gh: no GitHub repository known for its origin".into()))?
        .env("GH_PROMPT_DISABLED", "1")
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { IntError::ToolMissing("gh") } else { IntError::Network(format!("gh: {e}")) })?;
    if out.status.success() { Ok(out.stdout) } else { Err(IntError::from_cli("gh", "gh auth login", &String::from_utf8_lossy(&out.stderr))) }
}

/// `gh api` of `endpoint` with a JSON body on its standard input.
fn gh_api_json(root: &Path, host: &str, method: &str, endpoint: &str, body: &Value) -> Result<Value, IntError> {
    use std::io::Write as _;
    let mut child = gh_for(root)
        .ok_or_else(|| IntError::NoRepository("gh: no GitHub repository known for its origin".into()))?
        .env("GH_PROMPT_DISABLED", "1")
        .args(["api", "--hostname", host, "--method", method, endpoint, "--input", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { IntError::ToolMissing("gh") } else { IntError::Network(format!("gh: {e}")) })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(body.to_string().as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| IntError::Network(format!("gh: {e}")))?;
    if out.status.success() {
        json(&out.stdout)
    } else {
        Err(IntError::from_cli("gh", "gh auth login", &format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout))))
    }
}

/// A review's body for GitHub's API: its comments on lines of the head.
pub(crate) fn review_body(refs: &super::ReviewRefs, event: super::ReviewEvent, body: &str, comments: &[super::ReviewComment]) -> Value {
    // GitHub refuses a request for changes with no text.
    let body = match event {
        super::ReviewEvent::RequestChanges if body.trim().is_empty() => "Changes requested.",
        _ => body,
    };
    let event = match event {
        super::ReviewEvent::Comment => "COMMENT",
        super::ReviewEvent::RequestChanges => "REQUEST_CHANGES",
        super::ReviewEvent::Approve => "APPROVE",
    };
    let comments: Vec<Value> = comments
        .iter()
        .map(|c| {
            let side = if c.left { "LEFT" } else { "RIGHT" };
            let mut v = serde_json::json!({ "path": c.path, "line": c.line, "side": side, "body": c.body });
            if let Some(start) = c.start.filter(|s| *s < c.line) {
                v["start_line"] = start.into();
                v["start_side"] = side.into();
            }
            v
        })
        .collect();
    serde_json::json!({ "commit_id": refs.head, "event": event, "body": body, "comments": comments })
}

fn json(bytes: &[u8]) -> Result<Value, IntError> {
    serde_json::from_slice(bytes).map_err(|e| IntError::Parse(e.to_string()))
}

impl CodeHost for GitHub {
    fn review_refs(&self, root: &Path, pr: &Pr) -> Result<super::ReviewRefs, IntError> {
        let v = json(&gh_run(root, &review_refs_args(pr)?.iter().map(String::as_str).collect::<Vec<_>>())?)?;
        let field = |name: &str| v[name].as_str().map(str::to_string).filter(|s| !s.is_empty()).ok_or_else(|| IntError::Parse(format!("a pull request without its {name}")));
        let (head, start) = (field("headRefOid")?, field("baseRefOid")?);
        Ok(super::ReviewRefs { base: String::new(), start, head })
    }

    /// Posted as one review: all of it, or none.
    fn post_review(&self, root: &Path, pr: &Pr, refs: &super::ReviewRefs, event: super::ReviewEvent, body: &str, comments: &[super::ReviewComment]) -> Result<String, super::ReviewFailed> {
        let (host, endpoint) = reviews_endpoint(pr)?;
        let posted = gh_api_json(root, &host, "POST", &endpoint, &review_body(refs, event, body, comments))?;
        Ok(posted["html_url"].as_str().unwrap_or(&pr.url).to_string())
    }

    fn prs_for_branches(&self, root: &Path, branches: &[String]) -> Result<Vec<Option<Pr>>, IntError> {
        lookup_all(root, branches)
    }

    fn pr(&self, root: &Path, number: u64) -> Result<(Pr, String), IntError> {
        let v = json(&gh_run(root, &["pr", "view", &number.to_string(), "--json", "number,url,state,isDraft,headRefName,baseRefName"])?)?;
        Ok((parse(&v).ok_or_else(|| IntError::Parse("a pull request without its number".into()))?, v["headRefName"].as_str().unwrap_or_default().to_string()))
    }

    fn request_info(&self, root: &Path, number: u64) -> Result<super::RequestInfo, IntError> {
        let v = json(&gh_run(root, &["pr", "view", &number.to_string(), "--json", "number,url,state,isDraft,headRefName,baseRefName,title,isCrossRepository"])?)?;
        Ok(super::RequestInfo {
            pr: parse(&v).ok_or_else(|| IntError::Parse("a pull request without its number".into()))?,
            head: v["headRefName"].as_str().unwrap_or_default().to_string(),
            title: v["title"].as_str().unwrap_or_default().to_string(),
            cross: v["isCrossRepository"].as_bool().unwrap_or(false),
        })
    }

    fn feedback(&self, root: &Path, pr: &Pr) -> Result<Feedback, IntError> {
        let (owner, name) = owner_repo(&pr.url).ok_or_else(|| not_a_pr(pr))?;
        let out = gh_run(
            root,
            &["api", "graphql", "-f", &format!("query={FEEDBACK_QUERY}"), "-F", &format!("owner={owner}"), "-F", &format!("name={name}"), "-F", &format!("n={}", pr.number)],
        )?;
        parse_feedback(&json(&out)?).ok_or_else(|| IntError::Parse("no review threads in the answer".into()))
    }

    fn reply(&self, root: &Path, _pr: &Pr, thread: &str, text: &str) -> Result<(), IntError> {
        // -f, not -F: a body starting with @ would be read as a file's name.
        let query = "mutation($id:ID!,$body:String!){addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$id,body:$body}){comment{id}}}";
        gh_run(root, &["api", "graphql", "-f", &format!("query={query}"), "-f", &format!("id={thread}"), "-f", &format!("body={text}")]).map(|_| ())
    }

    fn resolve(&self, root: &Path, _pr: &Pr, thread: &str) -> Result<(), IntError> {
        let query = "mutation($id:ID!){resolveReviewThread(input:{threadId:$id}){thread{isResolved}}}";
        gh_run(root, &["api", "graphql", "-f", &format!("query={query}"), "-f", &format!("id={thread}")]).map(|_| ())
    }

    fn failed_ci_log(&self, root: &Path, branch: &str) -> Result<(String, String), IntError> {
        failed_log(root, branch)
    }

    fn create_pr(&self, root: &Path, head: &str, base: &str, title: &str, body: &str) -> Result<String, IntError> {
        let head = fork_head(root, head);
        let out = gh_run(root, &["pr", "create", "--head", &head, "--base", base, "--title", title, "--body", body])?;
        let out = String::from_utf8_lossy(&out);
        Ok(out.lines().rev().find(|l| l.starts_with("http")).unwrap_or(out.trim()).to_string())
    }

    fn existing_pr(&self, root: &Path, head: &str) -> Result<Option<String>, IntError> {
        match gh_run(root, &["pr", "view", &fork_head(root, head), "--json", "url", "-q", ".url"]) {
            Ok(out) => Ok(Some(String::from_utf8_lossy(&out).trim().to_string()).filter(|u| !u.is_empty())),
            Err(IntError::NotFound) => Ok(None),
            // `gh pr view` of a branch without one says "no pull requests found".
            Err(IntError::Network(said)) if said.contains("no pull requests") => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn merged_and_open(&self, root: &Path) -> Result<(Vec<ListedPr>, Vec<ListedPr>), IntError> {
        let list = |state: &str, mine: &[&str]| -> Result<Vec<ListedPr>, IntError> {
            let out = gh_run(root, &[&["pr", "list", "--state", state], mine, &["--limit", "300", "--json", LIST_FIELDS]].concat())?;
            Ok(crate::merged_branches::parse_prs(&String::from_utf8_lossy(&out)))
        };
        let merged = list("merged", &["--author", "@me"])?;
        if merged.is_empty() {
            return Ok((merged, Vec::new()));
        }
        Ok((merged, list("open", &[])?))
    }

    fn issue(&self, root: &Path, number: u64) -> Result<(String, String), IntError> {
        let v = json(&gh_run(root, &["issue", "view", &number.to_string(), "--json", "title,body"])?)?;
        Ok((v["title"].as_str().ok_or(IntError::NotFound)?.to_string(), v["body"].as_str().unwrap_or_default().to_string()))
    }

    fn open_requests(&self, root: &Path) -> Result<Vec<super::OpenRequest>, IntError> {
        let listed = json(&gh_run(root, &["pr", "list", "--state", "open", "--limit", "200", "--json", "number,title,url,headRefName,author,isCrossRepository,isDraft"])?)?;
        // Yours and those asking your review (a team's of yours too); not told, none.
        let status = gh_run(root, &["pr", "status", "--json", "number"]).ok().and_then(|out| json(&out).ok()).unwrap_or_default();
        Ok(parse_open(&listed, &status))
    }
}

/// `gh pr list` of open requests, marked by `gh pr status`: `createdBy`
/// yours, `needsReview` those asking your review.
fn parse_open(listed: &Value, status: &Value) -> Vec<super::OpenRequest> {
    let numbers = |key: &str| status[key].as_array().into_iter().flatten().filter_map(|v| v["number"].as_u64()).collect::<Vec<_>>();
    let (mine, for_me) = (numbers("createdBy"), numbers("needsReview"));
    listed
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let number = v["number"].as_u64()?;
            Some(super::OpenRequest {
                number,
                title: v["title"].as_str().unwrap_or_default().to_string(),
                url: v["url"].as_str().unwrap_or_default().to_string(),
                head: v["headRefName"].as_str()?.to_string(),
                author: v["author"]["login"].as_str().unwrap_or_default().to_string(),
                cross: v["isCrossRepository"].as_bool().unwrap_or(false),
                draft: v["isDraft"].as_bool().unwrap_or(false),
                for_me: for_me.contains(&number),
                mine: mine.contains(&number),
            })
        })
        .collect()
}

const LIST_FIELDS: &str = "number,title,headRefName,headRefOid,mergedAt,headRepository,headRepositoryOwner,isCrossRepository";

/// `gh` for the repository of `root`, run here, where the user signed in
/// to it. A remote task's repository is named (`GH_REPO`) as its origin
/// there names it, gh having no checkout here to read it from. Off the UI
/// thread: for a remote one it asks its host.
pub fn gh_for(root: &Path) -> Option<std::process::Command> {
    let mut gh = crate::procs::command("gh");
    if crate::hosts::is_remote(root) {
        gh.env("GH_REPO", github_repo(root)?).current_dir(std::env::temp_dir());
    } else {
        gh.current_dir(root);
    }
    Some(gh)
}

/// The head of a request made from `root`: its branch is pushed to origin,
/// the request goes where `request_remote` is (upstream before origin).
/// Origin a fork of that one: `owner:branch`, as GitHub reads a fork's head.
fn fork_head(root: &Path, branch: &str) -> String {
    let origin = crate::git::git_said(root, &["remote", "get-url", "origin"]).ok().and_then(|u| super::remote_path(&u));
    let into = super::request_remote(root).and_then(|u| super::remote_path(&u));
    match (origin, into) {
        (Some(origin), Some(into)) if !origin.eq_ignore_ascii_case(&into) => head_of_fork(&origin, branch),
        _ => branch.to_string(),
    }
}

fn head_of_fork(origin_path: &str, branch: &str) -> String {
    match origin_path.split('/').next() {
        Some(owner) if !owner.is_empty() => format!("{owner}:{branch}"),
        _ => branch.to_string(),
    }
}

/// `HOST/OWNER/REPO` of `root`'s origin, as gh takes it: asked of the
/// repository once found, and kept while the app runs.
fn github_repo(root: &Path) -> Option<String> {
    use std::{collections::HashMap, sync::Mutex};
    static KNOWN: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);
    if let Some(known) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(root) {
        return Some(known.clone());
    }
    // Not kept when not found: an origin may be added, a link come back.
    let found = super::request_remote(root).and_then(|url| repo_of_url(url.trim()))?;
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(root.to_path_buf(), found.clone());
    Some(found)
}

/// `github.com/owner/repo` of a remote's URL: `git@github.com:owner/repo.git`,
/// `https://github.com/owner/repo`, `ssh://git@host:22/owner/repo.git`.
fn repo_of_url(url: &str) -> Option<String> {
    let rest = url.strip_suffix('/').unwrap_or(url);
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (host, path) = match rest.split_once("://") {
        Some((_, rest)) => {
            let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
            let (host, path) = rest.split_once('/')?;
            (host.split(':').next()?, path)
        }
        None => {
            let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
            rest.split_once(':')?
        }
    };
    let mut parts = path.trim_start_matches('/').split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (!host.is_empty() && !owner.is_empty() && !name.is_empty() && parts.next().is_none()).then(|| format!("{host}/{owner}/{name}"))
}

/// What `lookup` tells of a PR, asked for many branches at once.
const PR_FIELDS: &str = "nodes{number url state isDraft reviewDecision mergeable baseRefName headRefOid \
commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){nodes{__typename ... on CheckRun{name status conclusion} ... on StatusContext{context state}}}}}}} \
reviewThreads(first:100){nodes{id isResolved}} reviews(last:50){nodes{id state body author{login}}}}";

/// The most branches one query asks about.
const BRANCHES_A_QUERY: usize = 20;

/// The PR of each of `branches`, in their order, with one question to
/// GitHub for all of them where `lookup` is two a branch. None when gh
/// did not answer (no gh, no login, no GitHub remote): then nothing is known.
fn lookup_all(root: &Path, branches: &[String]) -> Result<Vec<Option<Pr>>, IntError> {
    let mut found = Vec::with_capacity(branches.len());
    for chunk in branches.chunks(BRANCHES_A_QUERY) {
        let asked: String = chunk
            .iter()
            .enumerate()
            // A name no branch has asks about none, and keeps the place.
            .map(|(i, branch)| {
                let name = if branch.is_empty() || branch.starts_with('(') { "\"\"".to_string() } else { serde_json::to_string(branch).unwrap_or_default() };
                format!("b{i}:pullRequests(headRefName:{name},first:1,orderBy:{{field:CREATED_AT,direction:DESC}}){{{PR_FIELDS}}} ")
            })
            .collect();
        let query = format!("query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{asked}}}}}");
        // gh puts the repository of this directory in their place.
        let answer = json(&gh_run(root, &["api", "graphql", "-F", "owner={owner}", "-F", "name={repo}", "-f", &format!("query={query}")])?)?;
        let repository = answer["data"]["repository"].as_object().ok_or(IntError::NotFound)?;
        found.extend((0..chunk.len()).map(|i| parse_listed(&repository.get(&format!("b{i}"))?["nodes"][0])));
    }
    Ok(found)
}

/// A PR as `lookup_all` is told of it.
fn parse_listed(v: &Value) -> Option<Pr> {
    let mut pr = parse(v)?;
    let rollup = &v["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]["nodes"];
    (pr.checks, pr.failed) = (checks(rollup), failed_checks(rollup));
    if matches!(pr.state, PrState::Open | PrState::Draft) {
        let open = |thread: &&Value| thread["isResolved"].as_bool() != Some(true);
        let threads: Vec<&Value> = v["reviewThreads"]["nodes"].as_array().into_iter().flatten().filter(open).collect();
        let asked = still_asked(&v["reviews"]);
        (pr.open_threads, pr.open_feedback) = (threads.len(), threads.len() + asked.len());
        pr.asks = threads.into_iter().chain(asked).filter_map(|a| a["id"].as_str().map(str::to_string)).collect();
        pr.review = review_of(v);
        // UNKNOWN while GitHub works it out: not known, not "merges".
        pr.conflicts = match v["mergeable"].as_str() {
            Some("CONFLICTING") => Some(true),
            Some("MERGEABLE") => Some(false),
            _ => None,
        };
    }
    Some(pr)
}

/// What the reviewers decided: as the repository's rules count it, or, where they ask for no review, each
/// reviewer's last approval or request for changes (a comment says neither, a dismissal takes back).
fn review_of(v: &Value) -> Review {
    match v["reviewDecision"].as_str() {
        Some("APPROVED") => return Review::Approved,
        Some("CHANGES_REQUESTED") => return Review::ChangesRequested,
        Some("REVIEW_REQUIRED") => return Review::Waiting,
        _ => {}
    }
    let mut said: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for review in v["reviews"]["nodes"].as_array().into_iter().flatten() {
        let (Some(who), Some(state)) = (review["author"]["login"].as_str(), review["state"].as_str()) else { continue };
        if matches!(state, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
            said.insert(who, state);
        }
    }
    if said.values().any(|&state| state == "CHANGES_REQUESTED") {
        Review::ChangesRequested
    } else if said.values().any(|&state| state == "APPROVED") {
        Review::Approved
    } else {
        Review::Waiting
    }
}

/// "owner", "repo" from a PR's URL.
fn owner_repo(url: &str) -> Option<(String, String)> {
    pr_repo(url).map(|(_, owner, repo)| (owner, repo))
}

/// Host, owner and repository of a PR's URL (`https://host/owner/repo/pull/N`):
/// where it is, whatever the checkout's remotes or GH_REPO say (a fork's
/// request lives in its upstream).
fn pr_repo(url: &str) -> Option<(String, String, String)> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let mut parts = rest.split('/');
    let (host, owner, repo) = (parts.next()?, parts.next()?, parts.next()?);
    (!host.is_empty() && !owner.is_empty() && !repo.is_empty() && parts.next() == Some("pull")).then(|| (host.to_string(), owner.to_string(), repo.to_string()))
}

fn not_a_pr(pr: &Pr) -> IntError {
    IntError::Parse(format!("not a GitHub pull request: {}", pr.url))
}

/// `gh pr view` of the request where its URL says it is.
fn review_refs_args(pr: &Pr) -> Result<Vec<String>, IntError> {
    let (host, owner, repo) = pr_repo(&pr.url).ok_or_else(|| not_a_pr(pr))?;
    Ok(["pr", "view", &pr.number.to_string(), "--repo", &format!("{host}/{owner}/{repo}"), "--json", "headRefOid,baseRefOid"].map(str::to_string).to_vec())
}

/// The host and the API endpoint of the request's reviews, by its URL.
fn reviews_endpoint(pr: &Pr) -> Result<(String, String), IntError> {
    let (host, owner, repo) = pr_repo(&pr.url).ok_or_else(|| not_a_pr(pr))?;
    Ok((host, format!("repos/{owner}/{repo}/pulls/{}/reviews", pr.number)))
}

const FEEDBACK_QUERY: &str = "query($owner:String!,$name:String!,$n:Int!){repository(owner:$owner,name:$name){pullRequest(number:$n){headRefOid \
reviewThreads(first:100){nodes{id isResolved isOutdated path line originalLine diffSide viewerCanReply viewerCanResolve \
comments(first:30){nodes{body url author{login} diffHunk}}}}\
reviews(last:50){nodes{state body author{login}}}}}}";

fn parse_feedback(v: &Value) -> Option<Feedback> {
    let pr = &v["data"]["repository"]["pullRequest"];
    let mut feedback = Feedback { head: pr["headRefOid"].as_str().unwrap_or_default().to_string(), ..Feedback::default() };
    for t in pr["reviewThreads"]["nodes"].as_array()? {
        if t["isResolved"].as_bool() == Some(true) {
            continue;
        }
        let comments = t["comments"]["nodes"].as_array().cloned().unwrap_or_default();
        // An outdated thread's `line` is null: where it was is the line it was made on. One on a file as a whole
        // has no line at all, and is not outdated.
        let outdated = t["isOutdated"].as_bool() == Some(true);
        feedback.threads.push(Thread {
            id: t["id"].as_str().unwrap_or_default().to_string(),
            path: t["path"].as_str().unwrap_or_default().to_string(),
            line: t["line"].as_u64().or(t["originalLine"].as_u64()),
            left: t["diffSide"].as_str() == Some("LEFT"),
            outdated,
            can_reply: t["viewerCanReply"].as_bool() == Some(true),
            can_resolve: t["viewerCanResolve"].as_bool() == Some(true),
            url: comments.first().and_then(|c| c["url"].as_str()).unwrap_or_default().to_string(),
            hunk: comments.first().and_then(|c| c["diffHunk"].as_str()).unwrap_or_default().to_string(),
            comments: comments
                .iter()
                .map(|c| (c["author"]["login"].as_str().unwrap_or("someone").to_string(), c["body"].as_str().unwrap_or_default().to_string()))
                .collect(),
        });
    }
    feedback.reviews = still_asked(&pr["reviews"]).into_iter().map(|r| (author(r).unwrap_or("someone").to_string(), words(r).to_string())).collect();
    Some(feedback)
}

/// What reviewers still ask in words: each review with a text asking for changes or commenting, since its reviewer's
/// last approval or review dismissed (GitHub marks it so in its place); a later request does not answer an earlier one.
fn still_asked(reviews: &Value) -> Vec<&Value> {
    let mut asked: Vec<&Value> = Vec::new();
    for r in reviews["nodes"].as_array().into_iter().flatten() {
        match (r["state"].as_str(), author(r)) {
            (Some("APPROVED" | "DISMISSED"), Some(who)) => asked.retain(|a| author(a) != Some(who)),
            (Some("CHANGES_REQUESTED" | "COMMENTED"), _) if !words(r).is_empty() => asked.push(r),
            _ => {}
        }
    }
    asked
}

fn author(review: &Value) -> Option<&str> {
    review["author"]["login"].as_str()
}

fn words(review: &Value) -> &str {
    review["body"].as_str().unwrap_or_default().trim()
}

fn parse(v: &Value) -> Option<Pr> {
    let state = match v["state"].as_str()? {
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ if v["isDraft"].as_bool() == Some(true) => PrState::Draft,
        _ => PrState::Open,
    };
    Some(Pr {
        number: v["number"].as_u64()?,
        url: v["url"].as_str()?.to_string(),
        state,
        checks: checks(&v["statusCheckRollup"]),
        open_feedback: 0,
        open_threads: 0,
        review: Review::Waiting,
        asks: Vec::new(),
        conflicts: None,
        target: v["baseRefName"].as_str().unwrap_or_default().to_string(),
        head: v["headRefOid"].as_str().unwrap_or_default().to_string(),
        failed: failed_checks(&v["statusCheckRollup"]),
    })
}

/// What failed is so, by name: a check run's, a commit status's context.
fn failed_checks(rollup: &Value) -> Vec<String> {
    let mut names: Vec<String> = rollup
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            let outcome = item["conclusion"].as_str().filter(|s| !s.is_empty()).or(item["state"].as_str()).unwrap_or("");
            matches!(outcome, "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE")
        })
        .filter_map(|item| item["name"].as_str().or(item["context"].as_str()).filter(|n| !n.is_empty()).map(str::to_string))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Check runs report status and conclusion, commit statuses a state.
fn checks(rollup: &Value) -> Checks {
    let Some(items) = rollup.as_array().filter(|a| !a.is_empty()) else { return Checks::None };
    let mut pending = false;
    for item in items {
        let outcome = item["conclusion"].as_str().filter(|s| !s.is_empty()).or(item["state"].as_str()).unwrap_or("");
        match outcome {
            "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => return Checks::Failed,
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => {}
            _ => pending = true,
        }
        if item["status"].as_str().is_some_and(|s| s != "COMPLETED") {
            pending = true;
        }
    }
    if pending { Checks::Pending } else { Checks::Passed }
}

/// The most of a failed CI log sent on: its end, where the error is.


/// The latest failed run of `branch`'s workflows: its address, and the end
/// of the log of the steps that failed. Run off the UI thread.
fn failed_log(root: &Path, branch: &str) -> Result<(String, String), IntError> {
    let gh = |args: &[&str]| gh_run(root, args).map(|out| String::from_utf8_lossy(&out).into_owned());
    let runs: Value = serde_json::from_str(&gh(&["run", "list", "--branch", branch, "--limit", "20", "--json", "databaseId,conclusion,url"])?).map_err(|e| IntError::Parse(e.to_string()))?;
    let failed = runs
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| matches!(r["conclusion"].as_str(), Some("failure" | "timed_out" | "startup_failure")))
        .ok_or_else(|| IntError::Network(format!("No failed run of {branch} found")))?;
    let id = failed["databaseId"].as_u64().ok_or_else(|| IntError::Parse("a run without an id".into()))?.to_string();
    let url = failed["url"].as_str().unwrap_or_default().to_string();
    let log = gh(&["run", "view", &id, "--log-failed"])?;
    Ok((url, log_tail(&log)))
}

/// `gh run view --log-failed` gives "job<TAB>step<TAB>time line": the line
/// is what counts, the last of them, within bounds.
fn log_tail(log: &str) -> String {
    let lines: Vec<String> = log
        .lines()
        .map(|line| {
            let text = line.splitn(3, '\t').nth(2).unwrap_or(line);
            // The timestamp: 2024-05-01T10:00:00.1234567Z
            match text.split_once(' ') {
                Some((time, rest)) if time.len() > 20 && time.ends_with('Z') && time.as_bytes()[4] == b'-' => rest.to_string(),
                _ => text.to_string(),
            }
        })
        .collect();
    crate::pr::log_digest(&lines.join("\n"))
}

#[cfg(test)]
mod tests;
