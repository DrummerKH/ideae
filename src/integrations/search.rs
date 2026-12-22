//! Tickets found by a query of yours (a list of the sidebar's Tickets): a
//! Jira JQL, read with your token, a page at a time up to a bound. Jira
//! Cloud answers it at `/search/jql` (its old `/search` is being taken
//! away), Data Center at `/search`. Or by a saved filter of the tracker's
//! (Jira's filter), its query read from it each time. Only reads; blocking,
//! off the UI thread.

use serde_json::Value;

use super::http::{get_json, query_value};
use super::{IntError, Integration, Kind};

/// The most tickets a list holds: what a sidebar can show.
pub const MOST: usize = 100;
/// The fields a list's row shows: no description (read when a ticket is opened).
const FIELDS: &str = "summary,status,priority,issuetype,assignee,statuscategorychangedate";

/// A ticket as a list shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub key: String,
    pub title: String,
    /// Its type and priority by name (`Bug`, `High`): their icons are behind your token.
    pub kind: String,
    pub priority: String,
    pub status: String,
    /// When its status last moved to another category: seconds since 1970.
    pub since: Option<u64>,
    pub assignee: String,
    /// Its key, title, status and type in small letters, a line each: what a search finds it by, made once.
    pub(crate) found_by: String,
}

impl Listed {
    /// Its words noted for a search.
    pub fn searchable(mut self) -> Self {
        self.found_by = [&self.key, &self.title, &self.status, &self.kind].map(|s| s.as_str()).join("\n").to_lowercase();
        self
    }

    /// Whether a search (in small letters, on one line) finds it: in its key, title, status or type.
    pub fn found_by(&self, query: &str) -> bool {
        query.is_empty() || self.found_by.contains(query)
    }

    /// Whole days in its status's category by `now`, as Jira's reports count them.
    pub fn days(&self, now: u64) -> Option<u64> {
        self.since.map(|since| now.saturating_sub(since) / 86_400)
    }
}

/// What a query found: its first `most` tickets, and whether it has more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub tickets: Vec<Listed>,
    pub more: bool,
}

/// The tickets `jql` finds in `integration`, read with `token`, at most `most`.
pub fn search(integration: &Integration, jql: &str, token: &str, most: usize) -> Result<Found, IntError> {
    askable(integration, integration.kind.lists(), "Lists")?;
    let found = read_pages(integration, jql, token, most);
    // Jira Cloud takes your email with the token: without it, the token alone is refused.
    match found {
        Err(IntError::NotSignedIn { .. }) if cloud(integration) && integration.account.is_empty() => {
            Err(IntError::NotSignedIn { hint: "Jira Cloud signs in with your email and an API token: give your email as its Account in Settings → Integrations".into() })
        }
        found => found,
    }
}

/// A saved filter of a tracker's (Jira's filter): its id, what it is called, its query.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedFilter {
    pub id: String,
    pub name: String,
    pub query: String,
}

/// The tickets a list finds: by `query`, or by the saved filter `filter` when there is one (its query as it is now).
pub fn list(integration: &Integration, query: &str, filter: &str, token: &str, most: usize) -> Result<Found, IntError> {
    if filter.is_empty() {
        return search(integration, query, token, most);
    }
    let saved = saved_filter(integration, filter, token)?;
    search(integration, &saved.query, token, most)
}

/// A saved filter by its id, as it is now.
pub fn saved_filter(integration: &Integration, id: &str, token: &str) -> Result<SavedFilter, IntError> {
    askable(integration, integration.kind.saved_filters(), "Saved filters")?;
    let v = get_json(&format!("{}/rest/api/2/filter/{}", integration.base, query_value(id)), &super::read::auth_of(integration, token)).map_err(|e| match e {
        IntError::NotFound | IntError::Forbidden => IntError::Network(format!("Filter {id} is gone, or not shared with you: its owner shares it in {}.", integration.kind.label())),
        e => e,
    })?;
    filter_of(&v).ok_or_else(|| IntError::Network(format!("Filter {id} has no query to read.")))
}

/// Your starred saved filters (Jira's favourites), as the tracker orders them.
pub fn starred_filters(integration: &Integration, token: &str) -> Result<Vec<SavedFilter>, IntError> {
    askable(integration, integration.kind.saved_filters(), "Saved filters")?;
    let v = get_json(&format!("{}/rest/api/2/filter/favourite", integration.base), &super::read::auth_of(integration, token))?;
    Ok(v.as_array().into_iter().flatten().filter_map(filter_of).collect())
}

/// What a saved filter is named by in `text`, for `kind`: Jira's id alone, or a link with it
/// (`…/issues/?filter=10042`, `…/IssueNavigator.jspa?requestId=10042`).
pub fn filter_in(kind: Kind, text: &str) -> Option<String> {
    if !kind.saved_filters() {
        return None;
    }
    let text = text.trim();
    let id = |s: &str| Some(s.to_string()).filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
    id(text).or_else(|| text.split(['?', '&', '#']).find_map(|part| part.strip_prefix("filter=").or_else(|| part.strip_prefix("requestId=")).and_then(id)))
}

/// Asked only of one with a token, and of a kind whose `what` is read (`read`).
fn askable(integration: &Integration, read: bool, what: &str) -> Result<(), IntError> {
    if !integration.connected {
        return Err(IntError::NotSignedIn { hint: "give it a token in Settings → Integrations".into() });
    }
    if !read {
        return Err(IntError::Network(format!("{what} of {} are not read yet: of Jira alone.", integration.kind.label())));
    }
    Ok(())
}

fn filter_of(v: &Value) -> Option<SavedFilter> {
    let id = match &v["id"] {
        Value::String(id) => id.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let query = v["jql"].as_str().filter(|q| !q.trim().is_empty())?.to_string();
    Some(SavedFilter { name: v["name"].as_str().unwrap_or(&id).to_string(), id, query })
}

/// Jira Cloud: signed in with an email, or at Atlassian's own address.
fn cloud(integration: &Integration) -> bool {
    let host = integration.host();
    !integration.account.is_empty() || host.ends_with(".atlassian.net") || host.ends_with(".jira.com")
}

/// The tickets of `keys` (`DEV-1`), in one query. Jira refuses all of it for a key it does not know (mistyped in a
/// branch, a ticket gone): then each is asked alone and those it does not know are left out. Not reached, or
/// failing otherwise, it is an error, never a key unknown.
pub fn by_keys(integration: &Integration, keys: &[String], token: &str) -> Result<Vec<Listed>, IntError> {
    let ask = |keys: &[String]| search(integration, &format!("key in ({})", keys.join(", ")), token, MOST).map(|f| f.tickets);
    match ask(keys) {
        Err(IntError::Refused(_)) if keys.len() > 1 => {
            let mut found = Vec::new();
            for key in keys {
                match ask(std::slice::from_ref(key)) {
                    Ok(one) => found.extend(one),
                    Err(IntError::Refused(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(found)
        }
        Err(IntError::Refused(_)) if keys.len() == 1 => Ok(Vec::new()),
        found => found,
    }
}

fn read_pages(integration: &Integration, jql: &str, token: &str, most: usize) -> Result<Found, IntError> {
    let auth = super::read::auth_of(integration, token);
    let (base, query) = (&integration.base, format!("jql={}&fields={FIELDS}", query_value(jql)));
    let mut found = Found::default();
    let cloud = cloud(integration);
    let mut next: Option<String> = None;
    loop {
        let page = (most - found.tickets.len()).min(MOST);
        // Cloud: pages by token, at /search/jql. Data Center: by place, its total told, at /search.
        let (path, from) = match cloud {
            true => ("search/jql", next.as_deref().map(|t| format!("nextPageToken={}&", query_value(t))).unwrap_or_default()),
            false => ("search", format!("startAt={}&", found.tickets.len())),
        };
        let v = get_json(&format!("{base}/rest/api/2/{path}?{from}{query}&maxResults={page}"), &auth)?;
        let before = found.tickets.len();
        found.tickets.extend(issues(&v));
        let more = match cloud {
            true => {
                next = v["nextPageToken"].as_str().filter(|_| v["isLast"].as_bool() != Some(true)).map(str::to_string);
                next.is_some()
            }
            false => found.tickets.len() < v["total"].as_u64().map_or(0, |t| usize::try_from(t).unwrap_or(usize::MAX)),
        };
        // A page that adds nothing ends it, whatever it says of more.
        if !more || found.tickets.len() == before {
            break;
        }
        if found.tickets.len() >= most {
            found.more = true;
            break;
        }
    }
    found.tickets.truncate(most);
    Ok(found)
}

fn issues(v: &Value) -> impl Iterator<Item = Listed> + '_ {
    v["issues"].as_array().into_iter().flatten().filter_map(listed)
}

fn listed(issue: &Value) -> Option<Listed> {
    let fields = &issue["fields"];
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    Some(Listed {
        key: issue["key"].as_str().filter(|k| !k.is_empty())?.to_string(),
        title: text(&fields["summary"]),
        kind: text(&fields["issuetype"]["name"]),
        priority: text(&fields["priority"]["name"]),
        status: text(&fields["status"]["name"]),
        since: fields["statuscategorychangedate"].as_str().and_then(ideae_core::time::epoch_zoned),
        assignee: text(&fields["assignee"]["displayName"]),
        found_by: String::new(),
    }
    .searchable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::http::fake;
    use serde_json::json;

    fn jira_at(base: &str, account: &str) -> Integration {
        Integration {
            id: "acme".into(),
            kind: Kind::Jira,
            name: "Acme".into(),
            base: base.into(),
            keys: vec!["DEV".into()],
            from: crate::layers::Layer::Global,
            account: account.into(),
            connected: true,
            agent_read: false,
        }
    }

    fn issue(key: &str, category: &str) -> Value {
        json!({"key": key, "fields": {
            "summary": format!("Fix {key}"),
            "status": {"name": "In review", "statusCategory": {"key": category}},
            "priority": {"name": "High"},
            "issuetype": {"name": "Bug"},
            "assignee": {"displayName": "Ann Example"},
            "statuscategorychangedate": "2026-12-15T12:15:11.373+0200",
            "updated": "2026-12-17T12:15:02.544+0200",
        }})
    }

    fn page(keys: &[&str], next: Option<&str>) -> String {
        let issues: Vec<Value> = keys.iter().map(|k| issue(k, "indeterminate")).collect();
        json!({"issues": issues, "nextPageToken": next, "isLast": next.is_none()}).to_string()
    }

    #[test]
    fn a_cloud_list_is_read_page_by_page() {
        let server = fake::start(vec![
            ("/rest/api/2/search/jql?nextPageToken=p2&", 200, page(&["DEV-3"], None)),
            ("/rest/api/2/search/jql?jql=", 200, page(&["DEV-1", "DEV-2"], Some("p2"))),
        ]);
        let jql = r#"assignee = currentUser() AND status = "In review" ORDER BY priority DESC"#;
        let found = search(&jira_at(&server.base, "me@example.com"), jql, "t0k", MOST).unwrap();
        assert_eq!(found.tickets.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["DEV-1", "DEV-2", "DEV-3"]);
        assert!(!found.more);
        let first = &found.tickets[0];
        assert_eq!((first.title.as_str(), first.kind.as_str(), first.priority.as_str(), first.status.as_str()), ("Fix DEV-1", "Bug", "High", "In review"));
        let moved = ideae_core::time::epoch("2026-12-15T10:15:11Z").unwrap();
        assert_eq!(first.since, Some(moved));
        assert_eq!(first.days(moved + 5 * 86_400 + 86_399), Some(5), "whole days");
        let seen = server.seen.lock().unwrap();
        assert!(seen[0].0.contains("jql=assignee%20%3D%20currentUser%28%29%20AND%20status%20%3D%20%22In%20review%22"), "{}", seen[0].0);
        assert!(seen[0].0.contains("fields=summary,status,") && seen[0].0.ends_with("&maxResults=100"), "{}", seen[0].0);
        assert!(seen[0].1.starts_with("Basic "), "Cloud: email and token");
    }

    #[test]
    fn a_list_stops_at_its_bound() {
        let server = fake::start(vec![("/rest/api/2/search/jql?", 200, page(&["DEV-1", "DEV-2"], Some("again")))]);
        let found = search(&jira_at(&server.base, "me@example.com"), "project = DEV", "t", 3).unwrap();
        assert_eq!(found.tickets.len(), 3);
        assert!(found.more, "more than it shows");
        assert!(server.seen.lock().unwrap()[1].0.ends_with("&maxResults=1"), "the next page only as large as is left");
        // A page with nothing on it ends the list, though it says there is more.
        let server = fake::start(vec![("/rest/api/2/search/jql?", 200, page(&[], Some("again")))]);
        assert_eq!(search(&jira_at(&server.base, "me@example.com"), "project = DEV", "t", MOST), Ok(Found::default()));
    }

    #[test]
    fn a_data_center_list_is_read_by_place() {
        let at = |keys: &[&str], total: u32| {
            let issues: Vec<Value> = keys.iter().map(|k| issue(k, "new")).collect();
            json!({"startAt": 0, "total": total, "issues": issues}).to_string()
        };
        let server = fake::start(vec![("/rest/api/2/search?startAt=0&", 200, at(&["DEV-1", "DEV-2"], 3)), ("/rest/api/2/search?startAt=2&", 200, at(&["DEV-3"], 3))]);
        let found = search(&jira_at(&server.base, ""), "project = DEV", "pat", MOST).unwrap();
        assert_eq!(found.tickets.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["DEV-1", "DEV-2", "DEV-3"]);
        assert!(!found.more);
        assert_eq!(server.seen.lock().unwrap()[0].1, "Bearer pat", "Data Center: a personal access token");
    }

    #[test]
    fn cloud_by_its_email_or_its_address() {
        assert!(cloud(&jira_at("https://acme.atlassian.net", "")), "Atlassian's address: Cloud, its email not given yet");
        assert!(cloud(&jira_at("https://corp.example.com/jira", "me@example.com")));
        assert!(!cloud(&jira_at("https://corp.example.com/jira", "")), "Data Center: a personal access token alone");
    }

    #[test]
    fn tickets_are_read_by_their_keys() {
        let both = json!({"issues": [issue("DEV-1", "new"), issue("DEV-2", "done")]}).to_string();
        let server = fake::start(vec![("/rest/api/2/search/jql?jql=key%20in%20%28DEV-1%2C%20DEV-2%29", 200, both)]);
        let jira = jira_at(&server.base, "me@example.com");
        let keys = |k: &[&str]| k.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        let found = by_keys(&jira, &keys(&["DEV-1", "DEV-2"]), "t").unwrap();
        assert_eq!(found.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["DEV-1", "DEV-2"], "one query for both");
        // A key it does not know refuses the whole query: each is asked alone, the unknown one left out.
        let refused = r#"{"errorMessages":["An issue with key 'DEV-404' does not exist for field 'key'."]}"#.to_string();
        let server = fake::start(vec![
            ("/rest/api/2/search/jql?jql=key%20in%20%28DEV-1%2C%20DEV-404%29", 400, refused.clone()),
            ("/rest/api/2/search/jql?jql=key%20in%20%28DEV-404%29", 400, refused),
            ("/rest/api/2/search/jql?jql=key%20in%20%28DEV-1%29", 200, json!({"issues": [issue("DEV-1", "new")]}).to_string()),
        ]);
        let jira = jira_at(&server.base, "me@example.com");
        let found = by_keys(&jira, &keys(&["DEV-1", "DEV-404"]), "t").unwrap();
        assert_eq!(found.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["DEV-1"]);
        assert_eq!(by_keys(&jira, &keys(&["DEV-404"]), "t"), Ok(Vec::new()), "one it does not know alone: none, no error");
        // Jira failing (a 502, no network) is not a key it does not know: an error, and no key asked alone.
        let server = fake::start(vec![("/rest/api/2/search/jql?jql=key%20in", 502, "Bad gateway".into())]);
        let jira = jira_at(&server.base, "me@example.com");
        assert!(matches!(by_keys(&jira, &keys(&["DEV-1", "DEV-2"]), "t"), Err(IntError::Network(_))));
        assert!(matches!(by_keys(&jira, &keys(&["DEV-1"]), "t"), Err(IntError::Network(_))));
        assert_eq!(server.seen.lock().unwrap().len(), 2, "once each, none alone");
    }

    #[test]
    fn a_list_follows_its_saved_filter() {
        let filter = json!({"id": "10042", "name": "Team review", "jql": "status = Review ORDER BY updated DESC"}).to_string();
        let server = fake::start(vec![
            ("/rest/api/2/filter/10042", 200, filter),
            ("/rest/api/2/search/jql?jql=status%20%3D%20Review%20ORDER%20BY%20updated%20DESC", 200, page(&["DEV-5"], None)),
            ("/rest/api/2/filter/favourite", 200, json!([{"id": "10042", "name": "Team review", "jql": "status = Review"}, {"id": 7, "name": "Mine", "jql": "assignee = currentUser()"}, {"id": "8", "name": "No query"}]).to_string()),
            ("/rest/api/2/filter/400", 400, r#"{"errorMessages":["The selected filter is not available to you, perhaps it has been deleted or had its permissions changed."]}"#.into()),
            ("/rest/api/2/filter/404", 404, String::new()),
        ]);
        let jira = jira_at(&server.base, "me@example.com");
        let found = list(&jira, "ignored", "10042", "t", MOST).unwrap();
        assert_eq!(found.tickets.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["DEV-5"], "its query as the filter has it now, its order too");
        let starred = starred_filters(&jira, "t").unwrap();
        assert_eq!(starred.iter().map(|f| (f.id.as_str(), f.name.as_str())).collect::<Vec<_>>(), [("10042", "Team review"), ("7", "Mine")], "ids as text; one without a query left out");
        assert!(matches!(list(&jira, "", "400", "t", MOST), Err(IntError::Refused(why)) if why.contains("not available to you")), "Jira's words");
        assert!(matches!(list(&jira, "", "404", "t", MOST), Err(IntError::Network(why)) if why.contains("not shared with you")), "said so, not Not found");
        assert!(starred_filters(&Integration { kind: Kind::Linear, ..jira }, "t").is_err(), "not read of another kind yet");
    }

    #[test]
    fn a_filter_is_named_by_its_id_or_a_link() {
        let cases = [
            ("10042", Some("10042")),
            (" https://acme.atlassian.net/issues/?filter=10042 ", Some("10042")),
            ("https://acme.atlassian.net/issues/?jql=project%20%3D%20DEV&filter=10042#x", Some("10042")),
            ("https://corp.example.com/jira/secure/IssueNavigator.jspa?mode=hide&requestId=77", Some("77")),
            ("https://acme.atlassian.net/issues/?filter=-1", None),
            ("project = DEV", None),
            ("фильтр=12", None),
            ("", None),
        ];
        for (text, id) in cases {
            assert_eq!(filter_in(Kind::Jira, text).as_deref(), id, "{text}");
        }
        assert_eq!(filter_in(Kind::Linear, "10042"), None, "another kind: not read yet");
    }

    #[test]
    fn what_a_list_is_not_read_for() {
        let server = fake::start(vec![("/rest/api/2/search/jql?", 400, r#"{"errorMessages":["Field 'stauts' does not exist."]}"#.into())]);
        let cloud = jira_at(&server.base, "me@example.com");
        assert_eq!(search(&cloud, "stauts = Open", "t", MOST), Err(IntError::Refused("Field 'stauts' does not exist.".into())), "Jira's words for a query it refused");
        let asked = server.seen.lock().unwrap().len();
        assert!(matches!(search(&Integration { connected: false, ..cloud.clone() }, "project = DEV", "t", MOST), Err(IntError::NotSignedIn { .. })));
        assert!(search(&Integration { kind: Kind::Linear, ..cloud }, "project = DEV", "t", MOST).is_err());
        assert_eq!(server.seen.lock().unwrap().len(), asked, "nothing asked of one not connected, nor of another kind");
        // A row without its key is left out; one without the rest still shows.
        let bare = json!({"issues": [{"fields": {}}, {"key": "DEV-9", "fields": {}}]});
        let rows: Vec<Listed> = issues(&bare).collect();
        assert_eq!((rows.len(), rows[0].key.as_str(), rows[0].since), (1, "DEV-9", None));
    }
}
