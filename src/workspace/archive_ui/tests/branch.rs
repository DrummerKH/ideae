#[test]
fn a_restored_task_is_offered_the_branch_it_had() {
    let meta = |title: &str, branch: &str| crate::archive::Meta { title: title.into(), branch: branch.into(), ..Default::default() };
    // Renamed by its agent: that name, not one made again from a title in another language.
    assert_eq!(super::restored_branch(&meta("DEV-26674 Маскирование пароля", "DEV-26674_maskBasicAuthPassword"), crate::naming::DEFAULT_TEMPLATE), "DEV-26674_maskBasicAuthPassword");
    assert_eq!(super::restored_branch(&meta("DEV-1 Fix login", ""), crate::naming::DEFAULT_TEMPLATE), "DEV-1_fixLogin", "none known: from the title");
    assert_eq!(super::restored_branch(&meta("DEV-1 Fix login", "(detached)"), crate::naming::DEFAULT_TEMPLATE), "DEV-1_fixLogin");
}

/// Archived tasks and closed questions in one list: the deferred first,
/// then the rest by when, each found by its own fields; a kind alone.
#[test]
fn archived_tasks_and_closed_questions_by_when() {
    use super::{ClosedQuestion, Row, Shows, rows_of};
    use crate::archive::{Archived, Deferred, Meta};
    use crate::found::{Fields, words};
    let task = |title: &str, archived: u64, deferred: bool| {
        let meta = Meta { title: title.into(), archived, ..Default::default() };
        let item = Archived { file: title.into(), size: 0, meta: std::sync::Arc::new(meta), deferred: deferred.then(Deferred::default), memo: String::new() };
        let fields = item.fields("p");
        (item, fields)
    };
    let question = |title: &str, closed: u64| {
        let q = ClosedQuestion { task: "t".into(), project: "p".into(), n: 1, title: title.into(), of: "main".into(), closed, memo: String::new() };
        (q, Fields::new().with("title", title))
    };
    // As the list has them (`sort_listed`): the deferred first, then the newest.
    let all = [task("later acme", 5, true), task("new", 30, false), task("old acme", 10, false)];
    let asked = [question("acme asks", 20), question("other", 1)];
    assert_eq!(rows_of(&all, &asked, Shows::All, &[]), [Row::Task(0), Row::Task(1), Row::Question(0), Row::Task(2), Row::Question(1)]);
    assert_eq!(rows_of(&all, &asked, Shows::All, &words("acme")), [Row::Task(0), Row::Question(0), Row::Task(2)]);
    assert_eq!(rows_of(&all, &asked, Shows::Tasks, &words("acme")), [Row::Task(0), Row::Task(2)]);
    assert_eq!(rows_of(&all, &asked, Shows::Questions, &words("acme")), [Row::Question(0)]);
    assert_eq!(rows_of(&all, &asked, Shows::All, &words("deferred")), [Row::Task(0)]);
}
