//! An agent's plan as a list of steps, each with its status (pending,
//! in_progress, completed), from whatever form its agent gives it in: a
//! todo list (Claude Code's TodoWrite, OpenCode's todos), Codex's
//! update_plan, ideae's own update_plan tool, or the Markdown of a plan
//! put up for approval (Claude Code's ExitPlanMode).

use serde_json::Value;

/// A step's text is a line of the Plan panel and a commit's subject.
const STEP_CHARS: usize = 200;
/// More is no plan to follow step by step.
const MOST_STEPS: usize = 60;

pub type Plan = Vec<(String, String)>;

/// An approved plan's text kept whole, up to this many characters.
pub const TEXT_KEPT: usize = 100_000;

/// A plan as a report carries it (hook.rs): its steps, and the whole text
/// of one approved.
pub fn of_report(json: &str) -> Option<(Plan, Option<String>)> {
    let v: Value = serde_json::from_str(json).ok()?;
    if v.is_array() {
        return Some((serde_json::from_value(v).ok()?, None));
    }
    let steps: Plan = serde_json::from_value(v.get("steps")?.clone()).ok()?;
    Some((steps, v.get("text").and_then(Value::as_str).map(str::to_string)))
}

/// A plan given as JSON text: see [`of_value`].
pub fn of_json(json: &str) -> Option<Plan> {
    of_value(&serde_json::from_str(json).ok()?)
}

/// A list of steps under `todos`, `plan` or `steps`, or the list itself;
/// each step's text under `content`, `text`, `subject` or `step`. A status
/// of its own (OpenCode's `cancelled`) is kept as it is. None when it is no
/// plan.
pub fn of_value(v: &Value) -> Option<Plan> {
    let items = v.get("todos").or_else(|| v.get("plan")).or_else(|| v.get("steps")).unwrap_or(v).as_array()?;
    let plan: Plan = items
        .iter()
        .filter_map(|i| {
            let text = ["content", "text", "subject", "step"].iter().find_map(|k| i.get(*k)?.as_str())?;
            let text = step_text(text)?;
            let status = i.get("status").and_then(Value::as_str).map(status).unwrap_or("pending");
            Some((text, status.to_string()))
        })
        .take(MOST_STEPS)
        .collect();
    (!plan.is_empty()).then_some(plan)
}

/// A status in the words agents use for it, as one of the panel's.
fn status(word: &str) -> &str {
    match word.trim().to_lowercase().replace(['-', ' '], "_").as_str() {
        "" | "todo" | "pending" | "not_started" => "pending",
        "in_progress" | "active" | "doing" | "started" | "inprogress" => "in_progress",
        "completed" | "complete" | "done" | "finished" => "completed",
        "cancelled" | "canceled" | "skipped" | "dropped" => "cancelled",
        _ => word.trim(),
    }
}

/// The steps of a plan written as Markdown, all pending: its numbered
/// headings (`## 1. The model`, `### Step 2: …`) at one level, else its
/// longest numbered list at the margin. None for prose, or a single step.
pub fn of_markdown(text: &str) -> Option<Plan> {
    let lines = outside_fences(text);
    let steps = numbered_headings(&lines).or_else(|| numbered_list(&lines))?;
    let plan: Plan = steps.into_iter().filter_map(|s| step_text(&s)).map(|s| (s, "pending".to_string())).take(MOST_STEPS).collect();
    (plan.len() >= 2).then_some(plan)
}

fn outside_fences(text: &str) -> Vec<&str> {
    let mut fence: Option<&str> = None;
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(mark) = fence {
            if trimmed.starts_with(mark) {
                fence = None;
            }
            continue;
        }
        if let Some(mark) = ["```", "~~~"].into_iter().find(|m| trimmed.starts_with(m)) {
            fence = Some(mark);
            continue;
        }
        out.push(line);
    }
    out
}

/// `1. text`, `1) text`, `Step 1: text`, `Step 1 — text`: the text; none
/// for a line that is not numbered so.
fn after_number(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let line = ["Step ", "step ", "Шаг ", "шаг "].iter().find_map(|w| line.strip_prefix(w)).unwrap_or(line);
    let digits = line.find(|c: char| !c.is_ascii_digit())?;
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = line.get(digits..)?;
    let rest = [". ", ") ", ": ", " — ", " - ", " – "].iter().find_map(|sep| rest.strip_prefix(sep))?;
    Some(rest.trim()).filter(|r| !r.is_empty())
}

fn numbered_headings(lines: &[&str]) -> Option<Vec<String>> {
    // By level: the numbered headings of each.
    let mut by_level: [Vec<String>; 7] = Default::default();
    for line in lines {
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if !(1..=6).contains(&hashes) {
            continue;
        }
        let Some(rest) = line.get(hashes..).filter(|r| r.starts_with(' ')) else { continue };
        if let Some(text) = after_number(rest) {
            by_level[hashes].push(text.to_string());
        }
    }
    by_level.into_iter().find(|steps| steps.len() >= 2)
}

/// The longest run of items numbered at the margin; blank lines, indented
/// lines (an item's own) and text right under an item (its text going on)
/// stay in a run; a heading, or text at the margin after a blank line, ends
/// it.
fn numbered_list(lines: &[&str]) -> Option<Vec<String>> {
    let mut best: Vec<String> = Vec::new();
    let mut run: Vec<String> = Vec::new();
    // The line before was an item's or went on it, no blank line between.
    let mut in_item = false;
    for line in lines {
        let at_margin = !line.starts_with([' ', '\t']);
        if let Some(text) = at_margin.then(|| after_number(line)).flatten() {
            run.push(text.to_string());
            in_item = true;
        } else if line.trim().is_empty() {
            in_item = false;
        } else if !at_margin || (in_item && !line.starts_with('#')) {
            continue;
        } else {
            if run.len() > best.len() {
                best = std::mem::take(&mut run);
            }
            run.clear();
            in_item = false;
        }
    }
    if run.len() > best.len() {
        best = run;
    }
    Some(best).filter(|b| b.len() >= 2)
}

/// A step's text on one line, its Markdown marks taken out, at most
/// [`STEP_CHARS`] characters.
fn step_text(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = crate::said::inline(line);
    let line = line.trim().trim_end_matches(':').trim();
    if line.is_empty() {
        return None;
    }
    Some(if line.chars().count() > STEP_CHARS { format!("{}…", line.chars().take(STEP_CHARS - 1).collect::<String>().trim_end()) } else { line.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(plan: Option<Plan>) -> Vec<String> {
        plan.unwrap_or_default().into_iter().map(|(t, _)| t).collect()
    }

    #[test]
    fn a_todo_list_in_any_agent_s_words() {
        let todo = r#"{"todos":[{"content":"Read the schema","status":"completed","activeForm":"Reading"},{"content":"Add the migration","status":"in_progress"},{"content":"  ","status":"pending"},{"content":"Test it"}]}"#;
        assert_eq!(of_json(todo).unwrap(), vec![("Read the schema".into(), "completed".into()), ("Add the migration".into(), "in_progress".into()), ("Test it".into(), "pending".into())]);
        assert_eq!(of_json(r#"[{"text":"One","status":"completed"}]"#).unwrap().len(), 1, "a chat agent's list");
        assert_eq!(of_json(r#"{"plan":[{"step":"Ship it","status":"pending"}],"explanation":"x"}"#).unwrap()[0].0, "Ship it", "Codex's and ideae's update_plan");
        assert_eq!(of_json(r#"{"todos":[{"content":"Drop it","status":"cancelled","priority":"low","id":"1"}]}"#).unwrap()[0].1, "cancelled", "OpenCode's");
        assert_eq!(of_json(r#"{"todos":[{"content":"**Bold** `code`\nmore","status":"pending"}]}"#).unwrap()[0].0, "Bold code");
        assert_eq!(of_json(r#"{"plan":[{"step":"A","status":"Done"},{"step":"B","status":"in progress"},{"step":"C","status":"canceled"}]}"#).unwrap().into_iter().map(|(_, s)| s).collect::<Vec<_>>(), ["completed", "in_progress", "cancelled"]);
        assert_eq!(of_json("{}"), None);
        assert_eq!(of_json("not json"), None);
    }

    #[test]
    fn a_plan_s_numbered_list_is_its_steps() {
        let plan = "# Rename main\n\n## Context\nThe file is old.\n\n## Steps\n1. Rename `main.rs` to `app.rs`\n   - keep its history\n2. Add a **greeting** function\n\n3. Add a test\n\n## Verification\n- cargo test\n";
        assert_eq!(texts(of_markdown(plan)), vec!["Rename main.rs to app.rs", "Add a greeting function", "Add a test"]);
        assert!(of_markdown(plan).unwrap().iter().all(|(_, s)| s == "pending"));
        // The longest of several lists; one in a fence is code.
        let two = "Risks:\n1. Slow\n2. Big\n\nPlan:\n1) One\n2) Two\n3) Three\n\n```\n1. a\n2. b\n3. c\n4. d\n```\n";
        assert_eq!(texts(of_markdown(two)), vec!["One", "Two", "Three"]);
        // An item's text going on at the margin, right under it, is still that item.
        assert_eq!(texts(of_markdown("1. Rename foo\nThis keeps history.\n2. Add bar\n3. Test\n")), vec!["Rename foo", "Add bar", "Test"]);
        assert_eq!(texts(of_markdown("1. A\n2. B\n# Then\n1. C\n2. D\n3. E\n")), vec!["C", "D", "E"]);
    }

    #[test]
    fn numbered_headings_come_before_lists() {
        let plan = "# Plan\n\n## 1. The model\nText.\n1. a\n2. b\n3. c\n4. d\n\n## 2. Sources\n\n## Not confirmed\n\n## 3. Tests\n### 3.1 Units\n";
        assert_eq!(texts(of_markdown(plan)), vec!["The model", "Sources", "Tests"]);
        assert_eq!(texts(of_markdown("### Step 1: Read\n### Step 2 — Write\n")), vec!["Read", "Write"]);
        assert_eq!(texts(of_markdown("## Шаг 1. Модель\n## Шаг 2. Тесты\n")), vec!["Модель", "Тесты"]);
    }

    #[test]
    fn prose_or_one_step_is_no_plan() {
        assert_eq!(of_markdown("I will rename the file and add a test."), None);
        assert_eq!(of_markdown("1. Only this"), None);
        assert_eq!(of_markdown("- a\n- b\n"), None);
        assert_eq!(of_markdown("2026. A year\n"), None);
    }

    #[test]
    fn a_long_step_is_cut_at_a_character() {
        let long = "Шаг ".repeat(100);
        let plan = of_markdown(&format!("1. {long}\n2. {long}\n")).unwrap();
        assert_eq!(plan[0].0.chars().count(), STEP_CHARS);
        assert!(plan[0].0.ends_with('…'));
    }
}
