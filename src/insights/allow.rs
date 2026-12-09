//! A tool an agent keeps waiting for your permission to use, allowed in
//! the project's `.claude/settings.json`: the rule for a call, the file
//! with it added, and what changes, shown before anything is written.

/// The rule Claude Code's settings would allow a call by: a command's
/// program and what it does (`Bash(cargo test:*)`), a site
/// (`WebFetch(domain:docs.rs)`), else the tool. `said` is what the call
/// was told with: `$ command` of Bash, the address of WebFetch.
pub fn allow_rule(tool: &str, said: Option<&str>) -> Option<String> {
    if tool.is_empty() || matches!(tool, "AskUserQuestion" | "ExitPlanMode" | "TodoWrite") {
        return None;
    }
    Some(match (tool, said) {
        ("Bash", Some(said)) => {
            let head = ideae_core::sessions::command_head(said.trim_start_matches("$ "));
            if head.is_empty() { "Bash".to_string() } else { format!("Bash({head}:*)") }
        }
        ("WebFetch", Some(url)) => {
            let host = url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or_default();
            let host = host.rsplit('@').next().unwrap_or(host).split(':').next().unwrap_or(host);
            if host.is_empty() { "WebFetch".to_string() } else { format!("WebFetch(domain:{host})") }
        }
        ("MultiEdit" | "Write", _) => "Edit".to_string(),
        (tool, _) => tool.to_string(),
    })
}

/// The settings `before` (a file's text, empty when there is none) with
/// `rule` in `permissions.allow`; None when it is there already.
pub fn with_allow(before: &str, rule: &str) -> Result<Option<String>, String> {
    let mut v: serde_json::Value = if before.trim().is_empty() { serde_json::json!({}) } else { serde_json::from_str(before).map_err(|e| format!("it is not JSON as it is: {e}"))? };
    let Some(root) = v.as_object_mut() else { return Err("it does not hold an object".into()) };
    let permissions = root.entry("permissions").or_insert_with(|| serde_json::json!({}));
    let Some(permissions) = permissions.as_object_mut() else { return Err("its permissions are not an object".into()) };
    let allow = permissions.entry("allow").or_insert_with(|| serde_json::json!([]));
    let Some(allow) = allow.as_array_mut() else { return Err("its permissions.allow is not a list".into()) };
    if allow.iter().any(|r| r.as_str() == Some(rule)) {
        return Ok(None);
    }
    allow.push(serde_json::Value::String(rule.to_string()));
    serde_json::to_string_pretty(&v).map(|t| Some(t + "\n")).map_err(|e| e.to_string())
}

/// The lines that differ between `before` and `after`, with a few around
/// them: ' ' kept, '-' gone, '+' new.
pub fn changed_lines(before: &str, after: &str) -> Vec<(char, String)> {
    const AROUND: usize = 3;
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let same_start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let same_end = a[same_start..].iter().rev().zip(b[same_start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let mut out = Vec::new();
    for line in &a[same_start.saturating_sub(AROUND)..same_start] {
        out.push((' ', line.to_string()));
    }
    for line in &a[same_start..a.len() - same_end] {
        out.push(('-', line.to_string()));
    }
    for line in &b[same_start..b.len() - same_end] {
        out.push(('+', line.to_string()));
    }
    for line in a[a.len() - same_end..].iter().take(AROUND) {
        out.push((' ', line.to_string()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_allowed_by_what_it_runs_or_where_it_goes() {
        assert_eq!(allow_rule("Bash", Some("$ cd x && cargo test -p core")).as_deref(), Some("Bash(cargo test:*)"));
        assert_eq!(allow_rule("Bash", None).as_deref(), Some("Bash"));
        assert_eq!(allow_rule("WebFetch", Some("https://docs.rs/serde/latest?x=1")).as_deref(), Some("WebFetch(domain:docs.rs)"));
        assert_eq!(allow_rule("Write", None).as_deref(), Some("Edit"));
        assert_eq!(allow_rule("mcp__github__get_issue", None).as_deref(), Some("mcp__github__get_issue"));
        assert_eq!(allow_rule("AskUserQuestion", None), None);
    }

    #[test]
    fn the_rule_goes_into_the_list_keys_kept_in_their_order() {
        let before = "{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls:*)\"\n    ],\n    \"deny\": []\n  },\n  \"env\": {}\n}\n";
        let after = with_allow(before, "Bash(cargo test:*)").unwrap().unwrap();
        assert!(after.find("\"model\"").unwrap() < after.find("\"env\"").unwrap(), "{after}");
        assert_eq!(with_allow(&after, "Bash(cargo test:*)"), Ok(None), "there already");
        let changed = changed_lines(before, &after);
        let marks: Vec<char> = changed.iter().map(|(m, _)| *m).collect();
        assert_eq!(marks.iter().filter(|m| **m != ' ').count(), 3, "{changed:?}");
        assert!(changed.iter().any(|(m, l)| *m == '+' && l.contains("cargo test")));
        let fresh = with_allow("", "Edit").unwrap().unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&fresh).unwrap()["permissions"]["allow"][0], "Edit");
        assert!(with_allow("[1]", "Edit").is_err() && with_allow("{nope", "Edit").is_err());
        assert!(with_allow("{\"permissions\":{\"allow\":\"x\"}}", "Edit").is_err());
    }
}
