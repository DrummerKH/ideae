#[test]
fn a_restored_task_is_offered_the_branch_it_had() {
    let meta = |title: &str, branch: &str| crate::archive::Meta { title: title.into(), branch: branch.into(), ..Default::default() };
    // Renamed by its agent: that name, not one made again from a title in another language.
    assert_eq!(super::restored_branch(&meta("DEV-26674 Маскирование пароля", "DEV-26674_maskBasicAuthPassword"), crate::naming::DEFAULT_TEMPLATE), "DEV-26674_maskBasicAuthPassword");
    assert_eq!(super::restored_branch(&meta("DEV-1 Fix login", ""), crate::naming::DEFAULT_TEMPLATE), "DEV-1_fixLogin", "none known: from the title");
    assert_eq!(super::restored_branch(&meta("DEV-1 Fix login", "(detached)"), crate::naming::DEFAULT_TEMPLATE), "DEV-1_fixLogin");
}

/// Archived tasks and closed questions in one list: the deferred first,
/// then the rest by when, each found by its own fields; a kind alone, a
/// state alone, and how many rows each switch would show.
#[test]
fn archived_tasks_and_closed_questions_by_when() {
    use super::{ClosedQuestion, Row, Shows, Which, counts_of, found_of, present_of, rows_of};
    use crate::archive::{Archived, Deferred, Meta};
    use crate::found::{Fields, words};
    let task = |title: &str, archived: u64, deferred: bool, reviewing: bool, unpushed: bool, memo: &str| {
        let unpushed = if unpushed { vec![crate::archive::CommitLine::default()] } else { Vec::new() };
        let meta = Meta { title: title.into(), archived, reviewing, unpushed, ..Default::default() };
        let item = Archived { file: title.into(), size: 0, meta: std::sync::Arc::new(meta), deferred: deferred.then(Deferred::default), memo: memo.into() };
        let fields = item.fields("p");
        (item, fields)
    };
    let question = |title: &str, closed: u64, memo: &str| {
        let q = ClosedQuestion { task: "t".into(), project: "p".into(), n: 1, title: title.into(), of: "main".into(), closed, memo: memo.into() };
        (q, Fields::new().with("title", title))
    };
    // As the list has them (`sort_listed`): the deferred first, then the newest.
    let all = [task("later acme", 5, true, false, false, ""), task("new", 30, false, true, false, "look again"), task("old acme", 10, false, false, true, "")];
    let asked = [question("acme asks", 20, ""), question("other", 1, "why")];
    let rows = |w: &str, shows, which| rows_of(&all, &asked, &found_of(&all, &asked, &words(w)), shows, which);
    assert_eq!(rows("", Shows::All, Which::All), [Row::Task(0), Row::Task(1), Row::Question(0), Row::Task(2), Row::Question(1)]);
    assert_eq!(rows("acme", Shows::All, Which::All), [Row::Task(0), Row::Question(0), Row::Task(2)]);
    assert_eq!(rows("acme", Shows::Tasks, Which::All), [Row::Task(0), Row::Task(2)]);
    assert_eq!(rows("acme", Shows::Questions, Which::All), [Row::Question(0)]);
    assert_eq!(rows("deferred", Shows::All, Which::All), [Row::Task(0)]);
    assert_eq!(rows("", Shows::Reviews, Which::All), [Row::Task(1)]);
    assert_eq!(rows("", Shows::Tasks, Which::All), [Row::Task(0), Row::Task(2)], "a review is not among the tasks");
    assert_eq!(rows("", Shows::All, Which::Deferred), [Row::Task(0)]);
    assert_eq!(rows("", Shows::All, Which::Done), [Row::Task(1), Row::Question(0), Row::Task(2), Row::Question(1)]);
    assert_eq!(rows("", Shows::All, Which::NotPushed), [Row::Task(2)]);
    assert_eq!(rows("", Shows::All, Which::Noted), [Row::Task(1), Row::Question(1)]);
    assert_eq!(present_of(&all, &asked), [true, true, true]);
    assert_eq!(present_of(&all[..1], &[]), [true, false, false]);
    // Kinds by the state chosen, states by the kind chosen; with the words.
    let found = found_of(&all, &asked, &words("acme"));
    assert_eq!(counts_of(&all, &asked, &found, Shows::Tasks, Which::All), ([3, 2, 0, 1], [2, 1, 1, 1, 0]));
    assert_eq!(counts_of(&all, &asked, &found, Shows::All, Which::Noted), ([0, 0, 0, 0], [3, 1, 2, 1, 0]));
}
