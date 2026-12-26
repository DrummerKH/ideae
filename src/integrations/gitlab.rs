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
                    "query{{project(fullPath:{}){{mergeRequests(sourceBranches:{},first:100,sort:CREATED_DESC){{nodes{{iid webUrl state draft sourceBranch targetBranch diffHeadSha {review} headPipeline{{status}} discussions(first:100){{nodes{{resolvable resolved}}}}}}}}}}}}",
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
        let origin = crate::git::git_said(root, &["remote", "get-url", "origin"]).ok().and_then(|u| super::remote_path(u.trim()));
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
    let conflicts = conflicts(v["conflicts"].as_bool(), v["detailedMergeStatus"].as_str());
    // A job allowed to fail, or retried and passed since, failed at nothing.
    let failed = v["headPipeline"]["jobs"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|j| j["allowFailure"].as_bool() != Some(true) && j["retried"].as_bool() != Some(true))
        .filter_map(|j| j["name"].as_str().map(str::to_string))
        .collect();
    Some(Pr { number, url: v["webUrl"].as_str()?.to_string(), state, checks: checks(v["headPipeline"]["status"].as_str()), open_feedback, open_threads: open_feedback, review, asks: Vec::new(), conflicts, target: v["targetBranch"].as_str().unwrap_or_default().to_string(), head: v["diffHeadSha"].as_str().unwrap_or_default().to_string(), failed })
}

/// Whether it conflicts, as GitLab last found: not known while it checks again (after a push or a change of its
/// base, `conflicts` is the last check's until then).
fn conflicts(conflicts: Option<bool>, status: Option<&str>) -> Option<bool> {
    let checking = status.is_some_and(|s| ["checking", "unchecked", "preparing"].iter().any(|c| s.eq_ignore_ascii_case(c)));
    conflicts.filter(|_| !checking)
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
        asks: Vec::new(),
        conflicts: conflicts(v["has_conflicts"].as_bool(), v["detailed_merge_status"].as_str()),
        target: v["target_branch"].as_str().unwrap_or_default().to_string(),
        head: v["sha"].as_str().unwrap_or_default().to_string(),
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
mod tests;
