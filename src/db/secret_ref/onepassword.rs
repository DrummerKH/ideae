//! 1Password's: `op://vault/item/field`, read with its CLI (`op`, which its app lets in). The references read at
//! once go in one call of it, `op inject`, so its app asks once for them all.

use std::ffi::OsString;
use std::time::Duration;

/// How long it is given to answer: its app may ask the user first.
const ANSWER: Duration = Duration::from_secs(120);

/// What the form says of a reference that is not one: why.
pub(super) fn check(reference: &str) -> Result<(), String> {
    let path = reference.strip_prefix("op://").unwrap_or_default();
    if path.split('/').filter(|part| !part.is_empty()).count() < 3 {
        return Err("A 1Password reference names a vault, an item and a field: op://vault/item/field".into());
    }
    if reference.contains("{{") || reference.contains("}}") || reference.contains('\n') {
        return Err("A 1Password reference has no braces and no line breaks".into());
    }
    Ok(())
}

/// Its CLI: `op` on PATH; a debug build's stand-in in the tests (`IDEAE_OP`), never a release's.
fn op() -> OsString {
    std::env::var_os("IDEAE_OP").filter(|p| cfg!(debug_assertions) && !p.is_empty()).unwrap_or_else(|| "op".into())
}

/// These references' values (checked already), or why not: all in one call. Blocks.
pub(super) fn read(references: &[&str]) -> Vec<Result<String, String>> {
    read_with(&op(), references)
}

pub(super) fn read_with(op: &OsString, references: &[&str]) -> Vec<Result<String, String>> {
    if references.is_empty() {
        return Vec::new();
    }
    match inject(op, references) {
        Ok(values) => values.into_iter().map(Ok).collect(),
        // One of them is not there or not let in (1Password names it): each read alone, to tell which. Not when it
        // did not answer or was refused: that would ask the user, or wait, as many times again.
        Err(e) if references.len() > 1 && e.contains("op://") => references.iter().map(|r| run(op, &["read", "--no-newline", r], "")).collect(),
        Err(e) => vec![Err(e); references.len()],
    }
}

/// `op inject`: a template of the references, each after a line of a mark of this call's own, so that a value with
/// line breaks in it is read whole.
fn inject(op: &OsString, references: &[&str]) -> Result<Vec<String>, String> {
    let mark = format!("--ideae-{:x}-{}--", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()), std::process::id());
    let out = run(op, &["inject"], &template(&mark, references))?;
    split(&mark, &out, references.len()).ok_or_else(|| "1Password's answer could not be read".to_string())
}

pub(super) fn template(mark: &str, references: &[&str]) -> String {
    let mut template = String::new();
    for (n, reference) in references.iter().enumerate() {
        template.push_str(&format!("{mark}{n}\n{{{{ {reference} }}}}\n"));
    }
    template.push_str(&format!("{mark}end\n"));
    template
}

/// The values of a template filled in, in order.
pub(super) fn split(mark: &str, out: &str, n: usize) -> Option<Vec<String>> {
    let mut rest = out.strip_prefix(&format!("{mark}0\n"))?;
    let mut values = Vec::with_capacity(n);
    for next in 1..=n {
        let after = if next == n { format!("\n{mark}end") } else { format!("\n{mark}{next}\n") };
        let (value, tail) = rest.split_once(&after)?;
        values.push(value.to_string());
        rest = tail;
    }
    Some(values)
}

/// Runs the CLI with `input` on its standard input, in a session of its own (it asks through its app, never on a
/// terminal ideae was started from), given its time and then ended with what it started: what it printed, or what
/// it said went wrong.
fn run(op: &OsString, args: &[&str], input: &str) -> Result<String, String> {
    let how = crate::hostfs::Running { within: Some(ANSWER), detached: true };
    match crate::hostfs::run_with(&std::env::temp_dir(), &op.to_string_lossy(), args, &[], Some(input.as_bytes()), how) {
        Ok(out) if out.success() => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => {
            let said = out.stderr.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("it failed").to_string();
            Err(format!("1Password: {}", ideae_core::text::ellipsized(said.trim_start_matches("[ERROR] "), 300)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("1Password's CLI (op) is not installed: install it, and in 1Password's settings, Developer, turn on its integration with the CLI".into()),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Err("1Password did not answer in time: was its question answered?".into()),
        Err(e) => Err(format!("1Password's CLI could not run: {e}")),
    }
}
