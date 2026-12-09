//! GitLab as a code host and its issues, through `glab api`: run here,
//! where the user signed in (`glab auth login`, `--hostname` for a server
//! of its own). Projects by their whole path, groups in groups included
//! (`group/sub/project`). A fork's merge requests live in its upstream:
//! asked there, made from origin into it.

use std::path::Path;

use serde_json::Value;

use super::{CodeHost, IntError, ListedPr};
use crate::pr::{Checks, Feedback, Pr, PrState, Review, Thread};

pub struct GitLab {
    /// What runs `glab`: the program, or a stand-in in the tests.
    pub program: String,
    pub host: String,
    /// The project requests are asked of: upstream, else origin.
    pub path: String,
}

impl GitLab {
    pub fn for_remote(url: &str) -> Result<Self, IntError> {
        let path = super::remote_path(url).ok_or_else(|| IntError::NoRepository(format!("not a GitLab project's address: {url}")))?;
        Ok(Self { program: "glab".into(), host: super::remote_host(url), path })
    }

    fn id(path: &str) -> String {
        path.replace('/', "%2F")
    }

    /// `glab api` of an endpoint (`projects/…`) or `graphql`, with fields.
    fn api(&self, method: &str, endpoint: &str, fields: &[(&str, &str)]) -> Result<Value, IntError> {
        let mut command = crate::procs::command(&self.program);
        command.args(["api", "--hostname", &self.host, "--method", method, endpoint]);
        for (k, v) in fields {
            command.arg("-f").arg(format!("{k}={v}"));
        }
        let out = command
            .env("GLAB_NO_PROMPT", "1")
            .env("NO_PROMPT", "1")
            .current_dir(std::env::temp_dir())
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { IntError::ToolMissing("glab") } else { IntError::Network(format!("glab: {e}")) })?;
        if !out.status.success() {
            // GraphQL's own errors are an answer, given with a failing exit: told as they are.
            if endpoint == "graphql" {
                if let Some(answer) = serde_json::from_slice::<Value>(&out.stdout).ok().filter(|answer| !answer["errors"].is_null()) {
                    return Ok(answer);
                }
            }
            let said = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
            return Err(IntError::from_cli("glab", &format!("glab auth login --hostname {}", self.host), &said));
        }
        // A job's trace is text, not JSON.
        Ok(serde_json::from_slice(&out.stdout).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&out.stdout).into_owned())))
    }

    /// `glab api` with a JSON body on its standard input.
    fn api_json(&self, method: &str, endpoint: &str, body: &Value) -> Result<Value, IntError> {
        use std::io::Write as _;
        let mut child = crate::procs::command(&self.program)
            .args(["api", "--hostname", &self.host, "--method", method, endpoint, "-H", "Content-Type: application/json", "--input", "-"])
            .env("GLAB_NO_PROMPT", "1")
            .env("NO_PROMPT", "1")
            .current_dir(std::env::temp_dir())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { IntError::ToolMissing("glab") } else { IntError::Network(format!("glab: {e}")) })?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(body.to_string().as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| IntError::Network(format!("glab: {e}")))?;
        if !out.status.success() {
            let said = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
            return Err(IntError::from_cli("glab", &format!("glab auth login --hostname {}", self.host), &said));
        }
        Ok(serde_json::from_slice(&out.stdout).unwrap_or(Value::Null))
    }

    fn get(&self, endpoint: &str) -> Result<Value, IntError> {
        self.api("GET", endpoint, &[])
    }

    fn project(&self) -> String {
        format!("projects/{}", Self::id(&self.path))
    }
}

/// Branches asked of GitLab in one query.
const BRANCHES_A_QUERY: usize = 50;

/// What its reviewers decided and a conflict, for Air's mark of a request: fields an older GitLab does not
/// know (`detailedMergeStatus` is of 15.6, `approved` of 16.3 on the free edition), which fail the whole query
/// there. Such a server is asked without them, from then on.
const REVIEW_FIELDS: &str = "conflicts detailedMergeStatus approved approvedBy{nodes{username}} headPipeline{jobs(statuses:[FAILED],first:20){nodes{name allowFailure retried}}}";

/// Whether GraphQL's errors say it does not know one of `REVIEW_FIELDS` ("Field 'approved' doesn't exist on type
/// 'MergeRequest'", an argument of `jobs` an older server has not), rather than anything else that went wrong.
fn refuses_review_fields(answer: &Value) -> bool {
    let named = |message: &str| ["conflicts", "detailedMergeStatus", "approved", "approvedBy", "jobs", "statuses", "allowFailure", "retried"].iter().any(|field| message.contains(&format!("'{field}'")));
    answer["errors"].as_array().into_iter().flatten().any(|error| error["message"].as_str().is_some_and(named))
}

/// The servers that refused `REVIEW_FIELDS`, by host.
static WITHOUT_REVIEW: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

impl CodeHost for GitLab {
    fn review_refs(&self, _root: &Path, pr: &Pr) -> Result<super::ReviewRefs, IntError> {
        let v = self.get(&format!("{}/merge_requests/{}", self.project(), pr.number))?;
        let refs = &v["diff_refs"];
        let field = |name: &str| refs[name].as_str().map(str::to_string).filter(|s| !s.is_empty()).ok_or_else(|| IntError::Parse(format!("a merge request without its {name}")));
        Ok(super::ReviewRefs { base: field("base_sha")?, start: field("start_sha")?, head: field("head_sha")? })
    }

    /// Each comment a discussion on its line; the text a note of its own;
    /// Approve an approval. GitLab has no "request changes" of a review:
    /// that is said in the text.
    /// One call each: failed at one, those before it are told as posted.
    fn post_review(&self, _root: &Path, pr: &Pr, refs: &super::ReviewRefs, event: super::ReviewEvent, body: &str, comments: &[super::ReviewComment]) -> Result<String, super::ReviewFailed> {
        let mr = format!("{}/merge_requests/{}", self.project(), pr.number);
        for (posted, c) in comments.iter().enumerate() {
            let old_path = if c.old_path.is_empty() { &c.path } else { &c.old_path };
            let mut position = serde_json::json!({
                "position_type": "text",
                "base_sha": refs.base, "start_sha": refs.start, "head_sha": refs.head,
                "new_path": c.path, "old_path": old_path,
            });
            if c.left {
                position["old_line"] = c.line.into();
            } else {
                position["new_line"] = c.line.into();
                // A line the request left as it was is placed by both of its numbers, or GitLab refuses it.
                if let Some(old) = c.old_line {
                    position["old_line"] = old.into();
                }
            }
            self.api_json("POST", &format!("{mr}/discussions"), &serde_json::json!({ "body": c.body, "position": position }))
                .map_err(|error| super::ReviewFailed { error, comments_posted: posted, text_posted: false })?;
        }
        let all = |error| super::ReviewFailed { error, comments_posted: comments.len(), text_posted: false };
        let body = match event {
            super::ReviewEvent::RequestChanges if body.trim().is_empty() => "Changes requested.".to_string(),
            super::ReviewEvent::RequestChanges => format!("Changes requested.\n\n{body}"),
            _ => body.to_string(),
        };
        let text = !body.trim().is_empty();
        if text {
            self.api_json("POST", &format!("{mr}/notes"), &serde_json::json!({ "body": body })).map_err(all)?;
        }
        if event == super::ReviewEvent::Approve {
            self.api("POST", &format!("{mr}/approve"), &[]).map_err(|error| super::ReviewFailed { text_posted: text, ..all(error) })?;
        }
        Ok(pr.url.clone())
    }

    fn prs_for_branches(&self, _root: &Path, branches: &[String]) -> Result<Vec<Option<Pr>>, IntError> {
        let mut found = Vec::with_capacity(branches.len());
        for chunk in branches.chunks(BRANCHES_A_QUERY) {
            let asked: Vec<&String> = chunk.iter().filter(|b| !b.is_empty() && !b.starts_with('(')).collect();
            if asked.is_empty() {
                found.extend(chunk.iter().map(|_| None));
                continue;
            }
            let query = |review: &str| {
                format!(
                    "query{{project(fullPath:{}){{mergeRequests(sourceBranches:{},first:100,sort:CREATED_DESC){{nodes{{iid webUrl state draft sourceBranch targetBranch {review} headPipeline{{status}} discussions(first:100){{nodes{{resolvable resolved}}}}}}}}}}}}",
                    serde_json::to_string(&self.path).unwrap_or_default(),
                    serde_json::to_string(&asked).unwrap_or_default()
                )
            };
            let refused = WITHOUT_REVIEW.lock().map(|hosts| hosts.contains(&self.host)).unwrap_or(false);
            // Not signed in, offline and the like fail as they did, at once.
            let mut answer = self.api("POST", "graphql", &[("query", &query(if refused { "" } else { REVIEW_FIELDS }))])?;
            if !refused && refuses_review_fields(&answer) {
                if let Ok(mut hosts) = WITHOUT_REVIEW.lock() {
                    hosts.push(self.host.clone());
                }
                answer = self.api("POST", "graphql", &[("query", &query(""))])?;
            }
            let project = &answer["data"]["project"];
            if project.is_null() {
                return Err(IntError::NotFound);
            }
            let nodes = project["mergeRequests"]["nodes"].as_array().cloned().unwrap_or_default();
            // Newest first: the first of a branch is its request.
            found.extend(chunk.iter().map(|branch| nodes.iter().find(|n| n["sourceBranch"].as_str() == Some(branch.as_str())).and_then(parse_listed)));
        }
        Ok(found)
    }

    fn pr(&self, _root: &Path, number: u64) -> Result<(Pr, String), IntError> {
        let v = self.get(&format!("{}/merge_requests/{number}", self.project()))?;
        let pr = parse_rest(&v).ok_or_else(|| IntError::Parse("a merge request without its number".into()))?;
        Ok((pr, v["source_branch"].as_str().unwrap_or_default().to_string()))
    }

    fn request_info(&self, _root: &Path, number: u64) -> Result<super::RequestInfo, IntError> {
        let v = self.get(&format!("{}/merge_requests/{number}", self.project()))?;
        Ok(super::RequestInfo {
            pr: parse_rest(&v).ok_or_else(|| IntError::Parse("a merge request without its number".into()))?,
            head: v["source_branch"].as_str().unwrap_or_default().to_string(),
            title: v["title"].as_str().unwrap_or_default().to_string(),
            cross: v["source_project_id"].as_u64() != v["target_project_id"].as_u64(),
        })
    }

    fn feedback(&self, _root: &Path, pr: &Pr) -> Result<Feedback, IntError> {
        let v = self.get(&format!("{}/merge_requests/{}/discussions?per_page=100", self.project(), pr.number))?;
        let mr = self.get(&format!("{}/merge_requests/{}", self.project(), pr.number))?;
        Ok(parse_discussions(&v, &mr, &pr.url))
    }

    fn reply(&self, _root: &Path, pr: &Pr, thread: &str, text: &str) -> Result<(), IntError> {
        self.api("POST", &format!("{}/merge_requests/{}/discussions/{thread}/notes", self.project(), pr.number), &[("body", text)]).map(|_| ())
    }

    fn resolve(&self, _root: &Path, pr: &Pr, thread: &str) -> Result<(), IntError> {
        self.api("PUT", &format!("{}/merge_requests/{}/discussions/{thread}", self.project(), pr.number), &[("resolved", "true")]).map(|_| ())
    }

    fn failed_ci_log(&self, _root: &Path, branch: &str) -> Result<(String, String), IntError> {
        let pipelines = self.get(&format!("{}/pipelines?ref={}&per_page=20", self.project(), query_value(branch)))?;
        let failed = pipelines
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["status"].as_str() == Some("failed"))
            .ok_or_else(|| IntError::Network(format!("No failed pipeline of {branch} found")))?;
        let id = failed["id"].as_u64().ok_or_else(|| IntError::Parse("a pipeline without an id".into()))?;
        let url = failed["web_url"].as_str().unwrap_or_default().to_string();
        let jobs = self.get(&format!("{}/pipelines/{id}/jobs?scope[]=failed&per_page=100", self.project()))?;
        let mut log = String::new();
        for job in jobs.as_array().into_iter().flatten().take(5) {
            let Some(job_id) = job["id"].as_u64() else { continue };
            let trace = self.get(&format!("{}/jobs/{job_id}/trace", self.project()))?;
            log.push_str(&format!("== {} ({})\n", job["name"].as_str().unwrap_or("job"), job["stage"].as_str().unwrap_or_default()));
            log.push_str(&without_sections(trace.as_str().unwrap_or_default()));
            log.push('\n');
        }
        Ok((url, crate::pr::log_digest(&log)))
    }

    fn create_pr(&self, root: &Path, head: &str, base: &str, title: &str, body: &str) -> Result<String, IntError> {
        // A fork's: made in origin, into upstream.
        let origin = crate::git::run(root, "git", &["remote", "get-url", "origin"]).ok().and_then(|u| super::remote_path(u.trim()));
        let source = origin.clone().unwrap_or_else(|| self.path.clone());
        let mut fields = vec![("source_branch", head.to_string()), ("target_branch", base.to_string()), ("title", title.to_string()), ("description", body.to_string())];
        if source != self.path {
            let target = self.get(&self.project())?;
            let id = target["id"].as_u64().ok_or(IntError::NotFound)?;
            fields.push(("target_project_id", id.to_string()));
        }
        let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let made = self.api("POST", &format!("projects/{}/merge_requests", Self::id(&source)), &fields)?;
        made["web_url"].as_str().map(str::to_string).ok_or_else(|| IntError::Parse("no address of the merge request made".into()))
    }

    fn existing_pr(&self, _root: &Path, head: &str) -> Result<Option<String>, IntError> {
        let v = self.get(&format!("{}/merge_requests?state=opened&source_branch={}", self.project(), query_value(head)))?;
        Ok(v.as_array().and_then(|all| all.first()).and_then(|mr| mr["web_url"].as_str()).map(str::to_string))
    }

    fn merged_and_open(&self, _root: &Path) -> Result<(Vec<ListedPr>, Vec<ListedPr>), IntError> {
        let list = |state: &str| -> Result<Vec<ListedPr>, IntError> {
            let scope = if state == "merged" { "&scope=created_by_me" } else { "" };
            let mut all = Vec::new();
            for page in 1..=3 {
                let v = self.get(&format!("{}/merge_requests?state={state}{scope}&per_page=100&page={page}&order_by=updated_at", self.project()))?;
                let got = parse_listed_rest(&v);
                let full = got.len() == 100;
                all.extend(got);
                if !full {
                    break;
                }
            }
            Ok(all)
        };
        let merged = list("merged")?;
        if merged.is_empty() {
            return Ok((merged, Vec::new()));
        }
        Ok((merged, list("opened")?))
    }

    fn issue(&self, _root: &Path, number: u64) -> Result<(String, String), IntError> {
        let v = self.get(&format!("{}/issues/{number}", self.project()))?;
        Ok((v["title"].as_str().ok_or(IntError::NotFound)?.to_string(), v["description"].as_str().unwrap_or_default().to_string()))
    }

    fn open_requests(&self, _root: &Path) -> Result<Vec<super::OpenRequest>, IntError> {
        // Who you are, to tell yours and those asking your review; not told, none.
        let me = self.get("user").ok().and_then(|v| v["username"].as_str().map(str::to_string)).unwrap_or_default();
        let v = self.get(&format!("{}/merge_requests?state=opened&per_page=100&order_by=updated_at", self.project()))?;
        Ok(parse_open_rest(&v, &me))
    }
}

/// Open merge requests as the REST API lists them; `me` the user's name.
fn parse_open_rest(v: &Value, me: &str) -> Vec<super::OpenRequest> {
    let is_me = |name: Option<&str>| !me.is_empty() && name == Some(me);
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|mr| {
            Some(super::OpenRequest {
                number: mr["iid"].as_u64()?,
                title: mr["title"].as_str().unwrap_or_default().to_string(),
                url: mr["web_url"].as_str().unwrap_or_default().to_string(),
                head: mr["source_branch"].as_str()?.to_string(),
                author: mr["author"]["username"].as_str().unwrap_or_default().to_string(),
                cross: mr["source_project_id"].as_u64() != mr["target_project_id"].as_u64(),
                draft: mr["draft"].as_bool().or_else(|| mr["work_in_progress"].as_bool()).unwrap_or(false),
                for_me: mr["reviewers"].as_array().into_iter().flatten().any(|r| is_me(r["username"].as_str())),
                mine: is_me(mr["author"]["username"].as_str()),
            })
        })
        .collect()
}

/// A value put in a query string: what is not a letter, digit or `-._~` escaped.
fn query_value(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn checks(status: Option<&str>) -> Checks {
    match status.map(str::to_ascii_lowercase).as_deref() {
        None | Some("") => Checks::None,
        Some("failed" | "canceled" | "canceling") => Checks::Failed,
        Some("success" | "skipped") => Checks::Passed,
        Some(_) => Checks::Pending,
    }
}

fn state(word: &str, draft: bool) -> PrState {
    match word.to_ascii_lowercase().as_str() {
        "merged" => PrState::Merged,
        "closed" | "locked" => PrState::Closed,
        _ if draft => PrState::Draft,
        _ => PrState::Open,
    }
}

/// A merge request as the GraphQL query of branches tells of it.
fn parse_listed(v: &Value) -> Option<Pr> {
    let number = v["iid"].as_str().and_then(|n| n.parse().ok()).or(v["iid"].as_u64())?;
    let state = state(v["state"].as_str()?, v["draft"].as_bool() == Some(true));
    let open_feedback = if matches!(state, PrState::Open | PrState::Draft) {
        v["discussions"]["nodes"].as_array().into_iter().flatten().filter(|d| d["resolvable"].as_bool() == Some(true) && d["resolved"].as_bool() != Some(true)).count()
    } else {
        0
    };
    // Approved once all the approvals its rules ask for are there and someone gave one: `approved` alone is
    // true of a request no rule asks anything of.
    let review = if v["detailedMergeStatus"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("requested_changes")) {
        Review::ChangesRequested
    } else if v["approved"].as_bool() == Some(true) && v["approvedBy"]["nodes"].as_array().is_some_and(|by| !by.is_empty()) {
        Review::Approved
    } else {
        Review::Waiting
    };
    let conflicts = v["conflicts"].as_bool() == Some(true);
    // A job allowed to fail, or retried and passed since, failed at nothing.
    let failed = v["headPipeline"]["jobs"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|j| j["allowFailure"].as_bool() != Some(true) && j["retried"].as_bool() != Some(true))
        .filter_map(|j| j["name"].as_str().map(str::to_string))
        .collect();
    Some(Pr { number, url: v["webUrl"].as_str()?.to_string(), state, checks: checks(v["headPipeline"]["status"].as_str()), open_feedback, open_threads: open_feedback, review, conflicts, target: v["targetBranch"].as_str().unwrap_or_default().to_string(), failed })
}

/// One as the REST API tells of it.
fn parse_rest(v: &Value) -> Option<Pr> {
    Some(Pr {
        number: v["iid"].as_u64()?,
        url: v["web_url"].as_str()?.to_string(),
        state: state(v["state"].as_str()?, v["draft"].as_bool() == Some(true) || v["work_in_progress"].as_bool() == Some(true)),
        checks: checks(v["head_pipeline"]["status"].as_str().or(v["pipeline"]["status"].as_str())),
        open_feedback: 0,
        open_threads: 0,
        review: if v["detailed_merge_status"].as_str() == Some("requested_changes") { Review::ChangesRequested } else { Review::Waiting },
        conflicts: v["has_conflicts"].as_bool() == Some(true),
        target: v["target_branch"].as_str().unwrap_or_default().to_string(),
        failed: Vec::new(),
    })
}

fn parse_listed_rest(v: &Value) -> Vec<ListedPr> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|mr| {
            Some(ListedPr {
                head: mr["source_branch"].as_str()?.to_string(),
                head_oid: mr["sha"].as_str().unwrap_or_default().to_string(),
                number: mr["iid"].as_u64()?,
                title: mr["title"].as_str().unwrap_or_default().to_string(),
                merged_at: mr["merged_at"].as_str().unwrap_or_default().to_string(),
                head_repo: None,
                cross: mr["source_project_id"].as_u64() != mr["target_project_id"].as_u64(),
            })
        })
        .collect()
}

/// The version of a request's diff a position is of, or the request's own (`diff_refs`): its base, start and head.
fn version(v: &Value) -> Option<(&str, &str, &str)> {
    Some((v["base_sha"].as_str()?, v["start_sha"].as_str()?, v["head_sha"].as_str()?))
}

/// The discussions not resolved: on a line of the diff, a thread; on the
/// request as a whole, a review's words. `mr`: the request, whose diff's
/// version the threads' lines are of.
fn parse_discussions(v: &Value, mr: &Value, url: &str) -> Feedback {
    let now = version(&mr["diff_refs"]);
    let head = now.map(|(_, _, head)| head).or(mr["sha"].as_str()).unwrap_or_default();
    let mut feedback = Feedback { head: head.to_string(), ..Feedback::default() };
    for d in v.as_array().into_iter().flatten() {
        let notes: Vec<&Value> = d["notes"].as_array().into_iter().flatten().filter(|n| n["system"].as_bool() != Some(true)).collect();
        let Some(first) = notes.first() else { continue };
        if first["resolvable"].as_bool() != Some(true) || first["resolved"].as_bool() == Some(true) {
            continue;
        }
        let author = |n: &Value| n["author"]["username"].as_str().unwrap_or("someone").to_string();
        let position = &first["position"];
        match position["new_path"].as_str().or(position["old_path"].as_str()) {
            Some(path) => feedback.threads.push(Thread {
                id: d["id"].as_str().unwrap_or_default().to_string(),
                path: path.to_string(),
                line: position["new_line"].as_u64().or(position["old_line"].as_u64()),
                left: position["new_line"].is_null() && !position["old_line"].is_null(),
                // As GitLab tells it (a diff note's `active?`): its position is of another version of the
                // request's diff than the one there is. GitLab carries a position on to each new version,
                // with the diff, while its line is there; right after a push, until GitLab has made the
                // new version, the request's diff is still the one before, and so are its threads. A
                // request with no diff yet told (being made): by the head alone.
                outdated: match (version(position), now) {
                    (Some(at), Some(now)) => at != now,
                    _ => position["head_sha"].as_str().is_some_and(|sha| !head.is_empty() && sha != head),
                },
                can_reply: true,
                can_resolve: true,
                url: first["id"].as_u64().map(|id| format!("{url}#note_{id}")).unwrap_or_default(),
                hunk: String::new(),
                comments: notes.iter().map(|n| (author(n), n["body"].as_str().unwrap_or_default().to_string())).collect(),
            }),
            None => {
                let words = notes.iter().map(|n| n["body"].as_str().unwrap_or_default().trim().to_string()).collect::<Vec<_>>().join("\n");
                feedback.reviews.push((author(first), words));
            }
        }
    }
    feedback
}

/// A job's trace without GitLab's section markers
/// (`section_start:1700000000:step_script\r\x1b[0K`): what is left is the
/// output, colours taken off later.
fn without_sections(trace: &str) -> String {
    trace
        .lines()
        .map(|line| {
            let mut line = line.to_string();
            for marker in ["section_start:", "section_end:"] {
                while let Some(at) = line.find(marker) {
                    // `section_start:<time>:<name>[options]` ends at the carriage return or the escape that follows.
                    let rest = &line[at..];
                    let end = rest.find(['\r', '\x1b']).map_or(rest.len(), |e| e);
                    line.replace_range(at..at + end, "");
                }
            }
            line.replace("\x1b[0K", "").replace('\r', "")
        })
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    /// Open merge requests: yours and those asking your review by your name.
    #[test]
    fn open_merge_requests_are_marked_yours_or_asking_you() {
        let v: serde_json::Value = serde_json::from_str(r#"[
            {"iid":3,"title":"Fix","web_url":"https://gitlab.com/g/p/-/merge_requests/3","source_branch":"DEV-3","author":{"username":"ann"},"source_project_id":1,"target_project_id":1,"draft":false,"reviewers":[{"username":"me"}]},
            {"iid":4,"title":"Mine","web_url":"https://gitlab.com/g/p/-/merge_requests/4","source_branch":"x","author":{"username":"me"},"source_project_id":2,"target_project_id":1,"work_in_progress":true,"reviewers":[]}
        ]"#).unwrap();
        let open = super::parse_open_rest(&v, "me");
        assert_eq!(open.iter().map(|r| (r.number, r.for_me, r.mine, r.draft, r.cross)).collect::<Vec<_>>(), [(3, true, false, false, false), (4, false, true, true, true)]);
        assert!(super::parse_open_rest(&v, "").iter().all(|r| !r.for_me && !r.mine), "nobody known: nothing marked");
    }

    use super::*;

    #[test]
    fn a_project_in_groups_of_groups() {
        let gl = GitLab::for_remote("ssh://git@gitlab.example.com:2222/group/sub/app.git").unwrap();
        assert_eq!((gl.host.as_str(), gl.path.as_str(), gl.project()), ("gitlab.example.com", "group/sub/app", "projects/group%2Fsub%2Fapp".to_string()));
        assert!(GitLab::for_remote("/srv/app").is_err());
        assert_eq!(query_value("feature/DEV-1 ä"), "feature%2FDEV-1%20%C3%A4");
    }

    /// An older server that knows no `jobs` of a pipeline, or not its
    /// arguments, is asked again without them; another error is not.
    #[test]
    fn an_older_server_refuses_the_fields_it_does_not_know() {
        let said = |m: &str| serde_json::json!({ "data": { "project": null }, "errors": [{ "message": m }] });
        assert!(refuses_review_fields(&said("Field 'jobs' doesn't exist on type 'Pipeline'")));
        assert!(refuses_review_fields(&said("Field 'jobs' doesn't accept argument 'statuses'")));
        assert!(refuses_review_fields(&said("Field 'approved' doesn't exist on type 'MergeRequest'")));
        assert!(!refuses_review_fields(&said("The resource that you are attempting to access does not exist")));
    }

    #[test]
    fn merge_requests_of_branches() {
        let v: Value = serde_json::from_str(
            r#"{"iid":"12","webUrl":"https://gitlab.example.com/g/s/a/-/merge_requests/12","state":"opened","draft":true,"sourceBranch":"fix",
            "headPipeline":{"status":"FAILED","jobs":{"nodes":[{"name":"rspec"},{"name":"lint","allowFailure":true},{"name":"flaky","retried":true}]}},"discussions":{"nodes":[{"resolvable":true,"resolved":false},{"resolvable":true,"resolved":true},{"resolvable":false,"resolved":false}]}}"#,
        )
        .unwrap();
        let pr = parse_listed(&v).unwrap();
        assert_eq!(pr.failed, ["rspec"], "a job allowed to fail or retried is no failure");
        assert_eq!((pr.number, pr.state, pr.checks, pr.open_feedback), (12, PrState::Draft, Checks::Failed, 1));
        assert_eq!(pr.label(), "#12 draft");
        let merged: Value = serde_json::from_str(r#"{"iid":"3","webUrl":"u","state":"merged","draft":false,"headPipeline":null}"#).unwrap();
        assert_eq!(parse_listed(&merged).map(|pr| (pr.state, pr.checks)), Some((PrState::Merged, Checks::None)));
        assert_eq!(checks(Some("RUNNING")), Checks::Pending);
        assert_eq!(checks(Some("SUCCESS")), Checks::Passed);
        // What its reviewers decided, and a conflict.
        let review = |rest: &str| parse_listed(&serde_json::from_str(&format!(r#"{{"iid":"4","webUrl":"u","state":"opened","draft":false{rest}}}"#)).unwrap()).unwrap();
        assert_eq!(review("").review, crate::pr::Review::Waiting);
        assert_eq!(review(r#","approved":true,"approvedBy":{"nodes":[{"username":"a"}]}"#).review, crate::pr::Review::Approved);
        assert_eq!(review(r#","approved":false,"approvedBy":{"nodes":[{"username":"a"}]}"#).review, crate::pr::Review::Waiting, "its rules ask for more");
        assert_eq!(review(r#","approved":true,"approvedBy":{"nodes":[]}"#).review, crate::pr::Review::Waiting, "no rule, and nobody approved");
        assert_eq!(review(r#","approvedBy":{"nodes":[{"username":"a"}]}"#).review, crate::pr::Review::Waiting, "not told whether its rules are met");
        assert_eq!(review(r#","approved":true,"approvedBy":{"nodes":[{"username":"a"}]},"detailedMergeStatus":"REQUESTED_CHANGES""#).review, crate::pr::Review::ChangesRequested);
        assert!(review(r#","conflicts":true"#).conflicts && !review(r#","conflicts":false"#).conflicts);
        // The branch it goes into.
        assert_eq!(review(r#","targetBranch":"production""#).target, "production");
    }

    #[test]
    fn unresolved_discussions_are_its_feedback() {
        let v: Value = serde_json::from_str(
            r#"[
            {"notes":[{"system":true,"body":"added 1 commit","resolvable":false}]},
            {"id":"d1","notes":[{"id":11,"type":"DiffNote","resolvable":true,"resolved":false,"body":"rename this","author":{"username":"rev"},
                "position":{"base_sha":"ba5e","start_sha":"57a7","head_sha":"c0ffee","old_path":"src/a.rs","new_path":"src/a.rs","position_type":"text","old_line":null,"new_line":7,"line_range":null}},
                      {"resolvable":true,"resolved":false,"body":"agreed","author":{"username":"me"}}]},
            {"notes":[{"resolvable":true,"resolved":true,"body":"done","author":{"username":"rev"},"position":{"new_path":"b.rs","new_line":1}}]},
            {"notes":[{"resolvable":true,"resolved":false,"body":"Needs tests","author":{"username":"lead"}}]},
            {"id":"d2","notes":[{"id":12,"type":"DiffNote","resolvable":true,"resolved":false,"body":"why gone?","author":{"username":"rev"},
                "position":{"base_sha":"ba5e","start_sha":"57a7","head_sha":"c0ffee","old_path":"c.rs","new_path":"c.rs","position_type":"text","old_line":3,"new_line":null}}]},
            {"id":"d3","notes":[{"id":13,"type":"DiffNote","resolvable":true,"resolved":false,"body":"old","author":{"username":"rev"},
                "position":{"base_sha":"ba5e","start_sha":"57a7","head_sha":"0ld","old_path":"c.rs","new_path":"c.rs","position_type":"text","old_line":null,"new_line":9}}]},
            {"id":"d4","notes":[{"id":14,"type":"DiffNote","resolvable":true,"resolved":false,"body":"on the base before","author":{"username":"rev"},
                "position":{"base_sha":"01d","start_sha":"01d","head_sha":"c0ffee","old_path":"c.rs","new_path":"c.rs","position_type":"text","old_line":null,"new_line":2}}]}
        ]"#,
        )
        .unwrap();
        // The request as the API tells it: its newest diff's version, and the branch's last commit, pushed after it.
        let mr: Value = serde_json::from_str(r#"{"iid":9,"sha":"f00d","diff_refs":{"base_sha":"ba5e","head_sha":"c0ffee","start_sha":"57a7"}}"#).unwrap();
        let f = parse_discussions(&v, &mr, "https://gitlab.example.com/g/s/a/-/merge_requests/9");
        assert_eq!(f.len(), 5);
        assert_eq!((f.threads[0].path.as_str(), f.threads[0].line, f.threads[0].comments.len()), ("src/a.rs", Some(7), 2));
        assert_eq!((f.threads[0].id.as_str(), f.threads[0].line_in_head(), f.head.as_str()), ("d1", Some(7), "c0ffee"));
        assert_eq!(f.threads[0].url, "https://gitlab.example.com/g/s/a/-/merge_requests/9#note_11");
        // A removed line's, and one left at an older version: not in the code.
        assert_eq!((f.threads[1].left, f.threads[1].line_in_head()), (true, None));
        assert_eq!((f.threads[2].outdated, f.threads[2].line_in_head()), (true, None));
        assert!(f.threads[3].outdated, "of a version on another base");
        // No diff told yet: by the request's last commit alone.
        let bare: Value = serde_json::from_str(r#"{"iid":9,"sha":"c0ffee","diff_refs":null}"#).unwrap();
        let g = parse_discussions(&v, &bare, "u");
        assert_eq!(g.head, "c0ffee");
        assert_eq!(g.threads.iter().map(|t| t.outdated).collect::<Vec<_>>(), [false, false, true, false]);
        // Pushed, and GitLab has not yet made the new version: the threads are of the one there is, its head.
        assert!(!f.threads[0].outdated);
        assert_eq!(f.head, "c0ffee", "the diff's head, not the branch's newer one");
        assert_eq!(f.reviews, vec![("lead".to_string(), "Needs tests".to_string())]);
    }

    #[test]
    fn merged_requests_listed() {
        let v: Value = serde_json::from_str(
            r#"[{"iid":5,"title":"Fix","source_branch":"fix","sha":"abc","merged_at":"2026-11-17T10:00:00Z","source_project_id":1,"target_project_id":1},
               {"iid":6,"title":"From a fork","source_branch":"main","sha":"def","merged_at":"2026-11-18T10:00:00Z","source_project_id":2,"target_project_id":1}]"#,
        )
        .unwrap();
        let all = parse_listed_rest(&v);
        assert_eq!(all.iter().map(|p| (p.head.as_str(), p.number, p.cross)).collect::<Vec<_>>(), [("fix", 5, false), ("main", 6, true)]);
    }

    #[test]
    fn a_trace_without_its_sections() {
        let trace = "\x1b[0Ksection_start:1700000000:step_script\r\x1b[0K\x1b[0K\x1b[36;1mExecuting \"step_script\"\x1b[0;m\nerror: it broke\nsection_end:1700000001:step_script\r\x1b[0K\n";
        let plain = without_sections(trace);
        assert!(!plain.contains("section_"), "{plain:?}");
        assert!(plain.contains("error: it broke"));
    }

    /// A stand-in `glab` answers from files: the request of a branch and
    /// the log of its failed pipeline go through the program as they would.
    #[cfg(unix)]
    #[test]
    fn a_stand_in_glab_is_asked() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("ideae-glab-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("glab");
        // The endpoint is the sixth word: api --hostname H --method M ENDPOINT.
        std::fs::write(
            &script,
            r#"#!/bin/sh
case "$6" in
  graphql) echo '{"data":{"project":{"mergeRequests":{"nodes":[{"iid":"9","webUrl":"https://gitlab.example.com/g/s/a/-/merge_requests/9","state":"opened","draft":false,"sourceBranch":"fix","headPipeline":{"status":"SUCCESS"},"discussions":{"nodes":[]}}]}}}}' ;;
  *pipelines\?ref=*) echo '[{"id":77,"status":"failed","web_url":"https://gitlab.example.com/g/s/a/-/pipelines/77"}]' ;;
  */pipelines/77/jobs*) echo '[{"id":5,"name":"test","stage":"test"}]' ;;
  */jobs/5/trace) printf 'compiling\nerror[E0308]: mismatched types\n' ;;
  *) echo "404 Not Found" >&2; exit 1 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let gl = GitLab { program: script.display().to_string(), host: "gitlab.example.com".into(), path: "g/s/a".into() };
        let root = Path::new("/nowhere");
        let prs = gl.prs_for_branches(root, &["fix".into(), "other".into(), String::new()]).unwrap();
        assert_eq!(prs.iter().map(|p| p.as_ref().map(|p| (p.number, p.checks))).collect::<Vec<_>>(), [Some((9, Checks::Passed)), None, None]);
        let (url, log) = gl.failed_ci_log(root, "fix").unwrap();
        assert!(url.ends_with("/pipelines/77"));
        assert!(log.contains("mismatched types"), "{log}");
        assert_eq!(gl.issue(root, 1), Err(IntError::NotFound));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A review posted on a merge request: its refs read, each comment a
    /// discussion on its line, the text a note, an approval only when asked.
    #[cfg(unix)]
    #[test]
    fn a_review_is_posted_on_a_merge_request() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("ideae-glab-review-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("glab");
        let log = dir.join("calls");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
body=""
case " $* " in *" --input - "*) body=$(cat) ;; esac
printf '%s %s %s\n' "$5" "$6" "$body" >> '{}'
case "$6" in
  */merge_requests/9) echo '{{"diff_refs":{{"base_sha":"b1","start_sha":"s1","head_sha":"h1"}}}}' ;;
  *) echo '{{}}' ;;
esac
"#,
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let gl = GitLab { program: script.display().to_string(), host: "gitlab.example.com".into(), path: "g/a".into() };
        let (root, pr) = (Path::new("/nowhere"), Pr {
            number: 9,
            url: "https://gitlab.example.com/g/a/-/merge_requests/9".into(),
            state: crate::pr::PrState::Open,
            checks: Checks::None,
            open_feedback: 0,
            open_threads: 0,
            review: crate::pr::Review::Waiting,
            conflicts: false,
            target: "main".into(),
            failed: Vec::new(),
        });
        let refs = gl.review_refs(root, &pr).unwrap();
        assert_eq!(refs, super::super::ReviewRefs { base: "b1".into(), start: "s1".into(), head: "h1".into() });
        let comments = [
            super::super::ReviewComment { path: "src/a.rs".into(), line: 12, body: "the token leaks".into(), ..Default::default() },
            super::super::ReviewComment { path: "src/b.rs".into(), old_path: "src/old.rs".into(), line: 4, old_line: Some(3), body: "unchanged".into(), ..Default::default() },
        ];
        gl.post_review(root, &pr, &refs, super::super::ReviewEvent::RequestChanges, "Two things.", &comments).unwrap();
        let calls = std::fs::read_to_string(&log).unwrap();
        let calls: Vec<&str> = calls.lines().collect();
        assert_eq!(calls.len(), 4, "{calls:?}");
        assert!(calls[0].starts_with("GET projects/g%2Fa/merge_requests/9"), "{calls:?}");
        let discussion: serde_json::Value = serde_json::from_str(calls[1].trim_start_matches("POST projects/g%2Fa/merge_requests/9/discussions ")).unwrap();
        assert_eq!(discussion["position"]["new_line"], 12);
        assert!(discussion["position"].get("old_line").is_none(), "an added line by its new number alone");
        assert_eq!((discussion["position"]["head_sha"].as_str(), discussion["position"]["new_path"].as_str(), discussion["body"].as_str()), (Some("h1"), Some("src/a.rs"), Some("the token leaks")));
        let unchanged: serde_json::Value = serde_json::from_str(calls[2].trim_start_matches("POST projects/g%2Fa/merge_requests/9/discussions ")).unwrap();
        assert_eq!((unchanged["position"]["old_line"].as_u64(), unchanged["position"]["new_line"].as_u64()), (Some(3), Some(4)), "a line left as it was by both");
        assert_eq!((unchanged["position"]["old_path"].as_str(), unchanged["position"]["new_path"].as_str()), (Some("src/old.rs"), Some("src/b.rs")));
        assert!(calls[3].starts_with("POST projects/g%2Fa/merge_requests/9/notes ") && calls[3].contains("Changes requested.\\n\\nTwo things."), "{calls:?}");
        std::fs::remove_file(&log).unwrap();
        gl.post_review(root, &pr, &refs, super::super::ReviewEvent::Approve, "", &[]).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "POST projects/g%2Fa/merge_requests/9/approve", "no empty note, an approval");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A review whose second comment is refused: the first is told as
    /// posted, so a retry sends the others alone; one refused after all its
    /// comments went on tells them all.
    #[cfg(unix)]
    #[test]
    fn a_review_failed_part_way_tells_what_was_posted() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("ideae-glab-part-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (script, log) = (dir.join("glab"), dir.join("calls"));
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
body=""
case " $* " in *" --input - "*) body=$(cat) ;; esac
case "$body" in *refused*) echo "500 Internal Server Error" >&2; exit 1 ;; esac
printf '%s %s %s\n' "$5" "$6" "$body" >> '{}'
echo '{{}}'
"#,
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let gl = GitLab { program: script.display().to_string(), host: "gitlab.example.com".into(), path: "g/a".into() };
        let pr = Pr { number: 9, url: "https://gitlab.example.com/g/a/-/merge_requests/9".into(), state: crate::pr::PrState::Open, failed: Default::default(), checks: Checks::None, open_feedback: 0, open_threads: 0, review: crate::pr::Review::Waiting, conflicts: false, target: "main".into() };
        let refs = super::super::ReviewRefs { base: "b".into(), start: "s".into(), head: "h".into() };
        let comment = |line: usize, body: &str| super::super::ReviewComment { path: "a.rs".into(), line, body: body.into(), note: line, ..Default::default() };
        let comments = [comment(1, "first"), comment(2, "refused here"), comment(3, "third")];
        let failed = gl.post_review(Path::new("/nowhere"), &pr, &refs, super::super::ReviewEvent::Comment, "", &comments).unwrap_err();
        assert_eq!(failed.comments_posted, 1);
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1, "the third not tried after the second failed");
        let failed = gl.post_review(Path::new("/nowhere"), &pr, &refs, super::super::ReviewEvent::Comment, "refused text", &comments[2..]).unwrap_err();
        assert_eq!(failed.comments_posted, 1, "its comment on, its text refused");
        let calls = std::fs::read_to_string(&log).unwrap();
        assert_eq!(calls.matches("\"first\"").count(), 1, "{calls}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A GitLab older than the review fields refuses the query that names them (glab failing, the errors on its
    /// output): its requests, CI and threads are still read, without the review's mark, and it is not asked for them
    /// again. A server that fails otherwise (offline here) fails as before, at once, and is not taken for an old one.
    #[cfg(unix)]
    #[test]
    fn an_older_gitlab_is_asked_without_the_review_fields() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("ideae-glab-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (script, asked) = (dir.join("glab"), dir.join("asked"));
        // The host is the third word, the query the eighth: api --hostname H --method M graphql -f query=…
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
echo "$3 $8" >> '{}'
case "$3 $8" in
  down.*) echo 'dial tcp: connection refused' >&2; exit 1 ;;
  *detailedMergeStatus*) echo '{{"errors":[{{"message":"Field '"'"'detailedMergeStatus'"'"' doesn'"'"'t exist on type '"'"'MergeRequest'"'"'"}}]}}'; exit 1 ;;
  *) echo '{{"data":{{"project":{{"mergeRequests":{{"nodes":[{{"iid":"9","webUrl":"u","state":"opened","draft":false,"sourceBranch":"fix","headPipeline":{{"status":"FAILED"}},"discussions":{{"nodes":[{{"resolvable":true,"resolved":false}}]}}}}]}}}}}}}}' ;;
esac
"#,
                asked.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A test on another thread that forks while the script is written holds it open for writing until its child
        // runs its own program: run before then, it is busy (ETXTBSY). Tried until it runs; its line is of no host.
        for _ in 0..200 {
            match std::process::Command::new(&script).args(["-", "-", "ready"]).output() {
                Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(std::time::Duration::from_millis(5)),
                _ => break,
            }
        }
        let gitlab = |host: &str| GitLab { program: script.display().to_string(), host: host.into(), path: "g/s/a".into() };
        let old = gitlab("old.gitlab.example.com");
        for _ in 0..2 {
            let prs = old.prs_for_branches(Path::new("/nowhere"), &["fix".into()]).unwrap();
            let pr = prs[0].as_ref().expect("its request");
            assert_eq!((pr.checks, pr.open_feedback, pr.review, pr.conflicts), (Checks::Failed, 1, crate::pr::Review::Waiting, false));
        }
        let down = gitlab("down.gitlab.example.com");
        for _ in 0..2 {
            assert!(matches!(down.prs_for_branches(Path::new("/nowhere"), &["fix".into()]), Err(IntError::Network(_))));
        }
        let asked = std::fs::read_to_string(&asked).unwrap();
        let of = |host: &str| asked.lines().filter(|q| q.starts_with(host)).map(|q| q.contains("detailedMergeStatus")).collect::<Vec<_>>();
        assert_eq!(of("old."), [true, false, false], "refused once, not asked again: {asked}");
        assert_eq!(of("down."), [true, true], "once a time, the fields still asked: {asked}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Against a real GitLab, signed in with glab: `IDEAE_LIVE_GITLAB=host/group/project`
    /// and `IDEAE_LIVE_GITLAB_BRANCHES=a,b`, then
    /// `cargo test a_real_gitlab -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn a_real_gitlab() {
        let Ok(at) = std::env::var("IDEAE_LIVE_GITLAB") else { return };
        let gl = GitLab::for_remote(&format!("https://{at}")).expect("host/group/project");
        let branches: Vec<String> = std::env::var("IDEAE_LIVE_GITLAB_BRANCHES").unwrap_or_else(|_| "main".into()).split(',').map(str::to_string).collect();
        let root = Path::new(".");
        let prs = gl.prs_for_branches(root, &branches).expect("glab answered");
        for (branch, pr) in branches.iter().zip(&prs) {
            println!("{branch}: {pr:?}");
            if let Some(pr) = pr {
                println!("{}", gl.feedback(root, pr).expect("discussions").message(pr));
            }
        }
        let (merged, open) = gl.merged_and_open(root).expect("lists");
        println!("{} merged, {} open", merged.len(), open.len());
    }
}
