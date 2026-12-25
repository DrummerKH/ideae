//! Where a connection is shown: everywhere, or in tasks of some spaces or
//! projects alone. A filter of what is listed and no more: a connection
//! hidden is one line away, and a file that runs on it goes on doing so.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};

use super::config::{self, Connection};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Seen {
    #[default]
    Everywhere,
    /// By their ids.
    Spaces(Vec<String>),
    /// By their main checkouts.
    Projects(Vec<PathBuf>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub path: PathBuf,
    pub name: String,
    pub space: Option<String>,
}

/// Where a task is; a chat is of no project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub project: Option<PathBuf>,
    pub space: Option<String>,
}

/// The spaces, projects and tasks there are, as the window tells them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Known {
    /// Id and name.
    pub spaces: Vec<(String, String)>,
    pub projects: Vec<Project>,
    /// By the task's folder.
    pub tasks: HashMap<PathBuf, Place>,
}

static KNOWN: RwLock<Option<Known>> = RwLock::new(None);
/// Counts the changes, for what was listed by them to be listed again.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

pub fn tell(known: Known) {
    let mut there = KNOWN.write().unwrap_or_else(|e| e.into_inner());
    if there.as_ref() != Some(&known) {
        *there = Some(known);
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
}

fn with<T>(read: impl FnOnce(&Known) -> T) -> T {
    read(KNOWN.read().unwrap_or_else(|e| e.into_inner()).as_ref().unwrap_or(&Known::default()))
}

pub fn spaces() -> Vec<(String, String)> {
    with(|k| k.spaces.clone())
}

pub fn projects() -> Vec<Project> {
    with(|k| k.projects.clone())
}

impl Known {
    fn fits(&self, seen: &Seen, place: &Place) -> bool {
        // Chosen for what is gone altogether, it is shown everywhere: hidden from all, it would seem lost.
        match seen {
            Seen::Everywhere => true,
            Seen::Spaces(ids) => place.space.as_ref().is_some_and(|its| ids.contains(its)) || !self.spaces.iter().any(|(id, _)| ids.contains(id)),
            Seen::Projects(paths) => place.project.as_ref().is_some_and(|its| paths.contains(its)) || !self.projects.iter().any(|p| paths.contains(&p.path)),
        }
    }

    fn told(&self, seen: &Seen) -> Option<String> {
        let names: Vec<&str> = match seen {
            Seen::Everywhere => return None,
            Seen::Spaces(ids) => self.spaces.iter().filter(|(id, _)| ids.contains(id)).map(|(_, name)| name.as_str()).collect(),
            Seen::Projects(paths) => self.projects.iter().filter(|p| paths.contains(&p.path)).map(|p| p.name.as_str()).collect(),
        };
        (!names.is_empty()).then(|| names.join(", "))
    }
}

impl Seen {
    /// The names of where it is shown; none is everywhere.
    pub fn told(&self) -> Option<String> {
        with(|k| k.told(self))
    }
}

/// Whether a connection is listed in this task. In a folder the window has not told of, any is.
pub fn fits(connection: &Connection, task: &Path) -> bool {
    with(|k| k.tasks.get(task).is_none_or(|place| k.fits(&connection.seen, place)))
}

/// The connections: those listed in this task, and the others, each in `config::list`'s order.
pub fn parted(task: &Path) -> (Vec<Connection>, Vec<Connection>) {
    config::list().into_iter().partition(|c| fits(c, task))
}

/// "2 more from other projects".
pub fn more(others: usize) -> String {
    format!("{others} more from other projects")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Known {
        let project = |path: &str, space: Option<&str>| Project { path: path.into(), name: path.trim_start_matches('/').into(), space: space.map(String::from) };
        Known { spaces: vec![("w".into(), "Work".into()), ("h".into(), "Home".into())], projects: vec![project("/shop", Some("w")), project("/blog", Some("h")), project("/loose", None)], ..Default::default() }
    }

    fn place(project: Option<&str>, space: Option<&str>) -> Place {
        Place { project: project.map(PathBuf::from), space: space.map(String::from) }
    }

    #[test]
    fn a_connection_is_listed_where_it_was_said_to_be() {
        let known = known();
        let (shop, blog, loose, chat) = (place(Some("/shop"), Some("w")), place(Some("/blog"), Some("h")), place(Some("/loose"), None), place(None, Some("w")));
        let where_shown = |seen: &Seen| [&shop, &blog, &loose, &chat].map(|p| known.fits(seen, p));
        assert_eq!(where_shown(&Seen::Everywhere), [true; 4]);
        assert_eq!(where_shown(&Seen::Spaces(vec!["w".into()])), [true, false, false, true], "a chat is of its space");
        assert_eq!(where_shown(&Seen::Projects(vec!["/blog".into(), "/loose".into()])), [false, true, true, false]);
    }

    #[test]
    fn what_was_chosen_and_is_gone_hides_nothing() {
        let known = known();
        let shop = place(Some("/shop"), Some("w"));
        assert!(known.fits(&Seen::Spaces(vec!["gone".into()]), &shop));
        assert!(known.fits(&Seen::Projects(vec!["/gone".into()]), &shop));
        assert!(!known.fits(&Seen::Projects(vec!["/gone".into(), "/blog".into()]), &shop), "one of them is there still");
        assert_eq!(known.told(&Seen::Projects(vec!["/gone".into(), "/blog".into()])).as_deref(), Some("blog"));
        assert_eq!(known.told(&Seen::Spaces(vec!["gone".into()])), None);
    }

    #[test]
    fn it_is_written_only_when_chosen_and_read_back() {
        let old = r#"{"id":"a","name":"a","host":"h","port":1,"user":"u"}"#;
        let mut connection: Connection = serde_json::from_str(old).unwrap();
        assert_eq!(connection.seen, Seen::Everywhere, "a file of before");
        assert!(!serde_json::to_string(&connection).unwrap().contains("seen"));
        connection.seen = Seen::Projects(vec!["/shop".into()]);
        assert_eq!(serde_json::from_str::<Connection>(&serde_json::to_string(&connection).unwrap()).unwrap(), connection);
    }
}
