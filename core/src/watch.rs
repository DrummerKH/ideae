//! Watching a task's folders: each on its own (the folders of its files)
//! and some with all that is in them (git's refs). The window does it for
//! a task here, a daemon for a window elsewhere.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use notify::{RecursiveMode, Watcher as _};

/// macOS restarts its FSEvents stream, with every path again, at each
/// directory added or removed, and loses what happens meanwhile: a project
/// of a thousand directories came to see its changes only at the poll ten
/// seconds later. There one stream watches the few trees that hold them all,
/// and the events of the directories not asked for are dropped here.
/// `IDEAE_WHOLE_TREES=1` does it elsewhere too, to try it.
pub fn whole_trees() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| cfg!(target_os = "macos") || std::env::var_os("IDEAE_WHOLE_TREES").is_some());
    *ON
}

#[derive(Default)]
pub struct Filter {
    flat: Arc<BTreeSet<PathBuf>>,
    deep: Vec<PathBuf>,
    /// A tree's path as FSEvents tells it (symlinks resolved, as /private/tmp
    /// for /tmp) and as it is known here.
    aliases: Vec<(PathBuf, PathBuf)>,
}

impl Filter {
    /// A path of the directories watched each on its own (or one of them),
    /// or of the trees watched with all that is in them.
    pub fn lets_through(&self, path: &Path) -> bool {
        let known = self.aliases.iter().find_map(|(real, known)| {
            let rest = path.strip_prefix(real).ok()?;
            Some(if rest.as_os_str().is_empty() { known.clone() } else { known.join(rest) })
        });
        let path = known.as_deref().unwrap_or(path);
        self.flat.contains(path) || path.parent().is_some_and(|dir| self.flat.contains(dir)) || self.deep.iter().any(|d| path.starts_with(d))
    }
}

/// The fewest directories whose trees hold all of `dirs`.
pub fn covering_trees<'a>(dirs: impl Iterator<Item = &'a PathBuf>) -> Vec<PathBuf> {
    let mut dirs: Vec<&PathBuf> = dirs.collect();
    dirs.sort();
    let mut trees: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        // Sorted, a tree's directories follow it.
        if !trees.last().is_some_and(|tree| dir.starts_with(tree)) {
            trees.push(dir.clone());
        }
    }
    trees
}

/// Every task's folders on one watcher of the process. Linux gives a user
/// 128 inotify instances in all, the user's other programs counted: one a
/// task, and tasks past a few dozen were left to polling. A folder two tasks
/// watch is watched once, counted.
mod shared {
    use std::collections::{BTreeSet, HashMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, OnceLock, RwLock};

    use notify::{RecursiveMode, Watcher as _};

    pub type OnChange = Arc<dyn Fn() + Send + Sync>;

    /// A folder as the system knows it: two paths of one folder (a link)
    /// are one watch, and the watcher tells its events under this one.
    fn real(dir: &Path) -> PathBuf {
        #[cfg(unix)]
        if let Ok(real) = dir.canonicalize() {
            return real;
        }
        dir.to_path_buf()
    }

    #[derive(Default)]
    struct Sub {
        /// As asked for, and as the system knows each.
        flat: HashMap<PathBuf, PathBuf>,
        deep: HashMap<PathBuf, PathBuf>,
        real_flat: BTreeSet<PathBuf>,
        real_deep: Vec<PathBuf>,
        on_change: Option<OnChange>,
    }

    impl Sub {
        fn wants(&self, path: &Path) -> bool {
            self.real_flat.contains(path) || path.parent().is_some_and(|dir| self.real_flat.contains(dir)) || self.real_deep.iter().any(|d| path.starts_with(d))
        }
    }

    #[derive(Default)]
    struct Counts {
        flat: HashMap<PathBuf, usize>,
        deep: HashMap<PathBuf, usize>,
        /// Counted and not watched: gone when asked for, or refused (too
        /// many for the system). Tried again when asked for again.
        unwatched: HashSet<PathBuf>,
    }

    pub struct Hub {
        /// Apart from the watcher: its thread tells events while `watch` waits on that thread.
        subs: Arc<RwLock<HashMap<u64, Sub>>>,
        watcher: Mutex<(Option<notify::RecommendedWatcher>, Counts)>,
        next: std::sync::atomic::AtomicU64,
    }

    pub fn hub() -> &'static Hub {
        static HUB: OnceLock<Hub> = OnceLock::new();
        HUB.get_or_init(|| {
            let subs: Arc<RwLock<HashMap<u64, Sub>>> = Arc::default();
            let told = subs.clone();
            let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let Ok(event) = event else { return };
                if matches!(event.kind, notify::EventKind::Access(_)) {
                    return;
                }
                let calls: Vec<OnChange> = {
                    let subs = told.read().unwrap_or_else(std::sync::PoisonError::into_inner);
                    subs.values().filter(|sub| event.paths.is_empty() || event.paths.iter().any(|p| sub.wants(p))).filter_map(|sub| sub.on_change.clone()).collect()
                };
                for call in calls {
                    call();
                }
            })
            .inspect_err(|e| eprintln!("file watcher off, polling only: {e}"))
            .ok();
            Hub { subs, watcher: Mutex::new((watcher, Counts::default())), next: 1.into() }
        })
    }

    impl Hub {
        pub fn works(&self) -> bool {
            self.watcher.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0.is_some()
        }

        pub fn add(&self, on_change: OnChange) -> u64 {
            let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.subs.write().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id, Sub { on_change: Some(on_change), ..Sub::default() });
            id
        }

        /// What `id` watches now; false when a folder of it could not be.
        pub fn sync(&self, id: u64, flat: &BTreeSet<PathBuf>, deep: &[PathBuf]) -> bool {
            // Each folder's real path: found once, kept while it is asked for.
            let (old_flat, old_deep) = {
                let subs = self.subs.read().unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(sub) = subs.get(&id) else { return false };
                (sub.flat.clone(), sub.deep.clone())
            };
            let resolve = |dirs: &mut dyn Iterator<Item = &PathBuf>, known: &HashMap<PathBuf, PathBuf>| -> HashMap<PathBuf, PathBuf> {
                dirs.map(|d| (d.clone(), known.get(d).cloned().unwrap_or_else(|| real(d)))).collect()
            };
            let new_flat = resolve(&mut flat.iter(), &old_flat);
            let new_deep = resolve(&mut deep.iter(), &old_deep);
            let real_set = |m: &HashMap<PathBuf, PathBuf>| -> BTreeSet<PathBuf> { m.values().cloned().collect() };
            let (was_flat, was_deep, now_flat, now_deep) = (real_set(&old_flat), real_set(&old_deep), real_set(&new_flat), real_set(&new_deep));
            {
                let mut subs = self.subs.write().unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(sub) = subs.get_mut(&id) else { return false };
                sub.real_flat = now_flat.clone();
                sub.real_deep = now_deep.iter().cloned().collect();
                sub.flat = new_flat;
                sub.deep = new_deep;
            }
            let mut guard = self.watcher.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (watcher, counts) = &mut *guard;
            let Some(watcher) = watcher.as_mut() else { return false };
            for dir in was_flat.difference(&now_flat) {
                release(watcher, &mut counts.flat, &mut counts.unwatched, dir);
            }
            for dir in was_deep.difference(&now_deep) {
                release(watcher, &mut counts.deep, &mut counts.unwatched, dir);
            }
            for dir in now_flat.difference(&was_flat) {
                take(watcher, &mut counts.flat, &mut counts.unwatched, dir, RecursiveMode::NonRecursive);
            }
            for dir in now_deep.difference(&was_deep) {
                take(watcher, &mut counts.deep, &mut counts.unwatched, dir, RecursiveMode::Recursive);
            }
            // A folder not watched that is there: refused, so polling it is.
            !now_flat.iter().chain(&now_deep).any(|d| counts.unwatched.contains(d) && d.is_dir())
        }

        /// No more of its events at once; its folders let go of on a thread
        /// of their own: each waits on the watcher's thread.
        pub fn remove(&'static self, id: u64) {
            let gone = self.subs.write().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
            let Some(gone) = gone else { return };
            if gone.real_flat.is_empty() && gone.real_deep.is_empty() {
                return;
            }
            let _ = std::thread::Builder::new().name("unwatch".into()).spawn(move || {
                let mut guard = self.watcher.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let (watcher, counts) = &mut *guard;
                let Some(watcher) = watcher.as_mut() else { return };
                for dir in &gone.real_flat {
                    release(watcher, &mut counts.flat, &mut counts.unwatched, dir);
                }
                for dir in &gone.real_deep {
                    release(watcher, &mut counts.deep, &mut counts.unwatched, dir);
                }
            });
        }

        #[cfg(test)]
        pub fn watched(&self, dir: &Path) -> usize {
            let dir = real(dir);
            let guard = self.watcher.lock().unwrap();
            guard.1.flat.get(&dir).copied().unwrap_or(0) + guard.1.deep.get(&dir).copied().unwrap_or(0)
        }
    }

    /// Watched by one more: by the system the first time, or once it lets it.
    fn take(watcher: &mut notify::RecommendedWatcher, counts: &mut HashMap<PathBuf, usize>, unwatched: &mut HashSet<PathBuf>, dir: &Path, mode: RecursiveMode) {
        let n = counts.entry(dir.to_path_buf()).or_default();
        *n += 1;
        if *n > 1 && !unwatched.contains(dir) {
            return;
        }
        if watcher.watch(dir, mode).is_ok() {
            unwatched.remove(dir);
        } else {
            unwatched.insert(dir.to_path_buf());
        }
    }

    fn release(watcher: &mut notify::RecommendedWatcher, counts: &mut HashMap<PathBuf, usize>, unwatched: &mut HashSet<PathBuf>, dir: &Path) {
        let Some(n) = counts.get_mut(dir) else { return };
        *n -= 1;
        if *n == 0 {
            counts.remove(dir);
            if !unwatched.remove(dir) {
                let _ = watcher.unwatch(dir);
            }
        }
    }
}

/// A watcher and what it watches now.
pub struct Watch {
    how: How,
    /// Everything asked for is watched: no watcher, or a folder it refused
    /// (too many for the system), and only polling sees what changed.
    whole: Arc<std::sync::atomic::AtomicBool>,
}

enum How {
    /// Its folders on the process's one watcher, and what it asked for last.
    Shared(u64, (Arc<BTreeSet<PathBuf>>, Vec<PathBuf>)),
    /// A watcher of its own over whole trees (macOS).
    Trees {
        watcher: Option<notify::RecommendedWatcher>,
        watched: (Arc<BTreeSet<PathBuf>>, Vec<PathBuf>),
        trees: Vec<PathBuf>,
        filter: Arc<RwLock<Filter>>,
    },
}

impl Watch {
    /// `on_change` is told, from the watcher's thread, of any change in
    /// what is watched (nothing of what was only read).
    pub fn new(on_change: impl Fn() + Send + Sync + 'static) -> Self {
        if !whole_trees() {
            let hub = shared::hub();
            let whole = Arc::new(std::sync::atomic::AtomicBool::new(hub.works()));
            return Watch { how: How::Shared(hub.add(Arc::new(on_change)), Default::default()), whole };
        }
        let filter: Arc<RwLock<Filter>> = Arc::default();
        let events = filter.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event {
                let wanted = event.paths.is_empty() || {
                    let filter = events.read().unwrap_or_else(std::sync::PoisonError::into_inner);
                    event.paths.iter().any(|path| filter.lets_through(path))
                };
                if wanted && !matches!(event.kind, notify::EventKind::Access(_)) {
                    on_change();
                }
            }
        })
        .inspect_err(|e| eprintln!("file watcher off, polling only: {e}"))
        .ok();
        let whole = Arc::new(std::sync::atomic::AtomicBool::new(watcher.is_some()));
        Watch { how: How::Trees { watcher, watched: Default::default(), trees: Vec::new(), filter }, whole }
    }

    /// Whether every folder asked for is watched, as it is now.
    pub fn whole(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.whole.clone()
    }

    /// Watches `flat` each on its own and `deep` with all in them, and no longer what else it did.
    pub fn sync(&mut self, flat: Arc<BTreeSet<PathBuf>>, deep: Vec<PathBuf>) {
        match &mut self.how {
            How::Shared(id, watched) => {
                if (Arc::ptr_eq(&flat, &watched.0) || flat == watched.0) && deep == watched.1 {
                    return;
                }
                let whole = shared::hub().sync(*id, &flat, &deep);
                self.whole.store(whole && shared::hub().works(), std::sync::atomic::Ordering::Relaxed);
                *watched = (flat, deep);
            }
            How::Trees { watcher, watched, trees, filter } => {
                if (Arc::ptr_eq(&flat, &watched.0) || flat == watched.0) && deep == watched.1 {
                    return;
                }
                let Some(watcher) = watcher.as_mut() else { return };
                let now = covering_trees(flat.iter().chain(&deep));
                if now != *trees {
                    for tree in trees.iter().filter(|t| !now.contains(t)) {
                        let _ = watcher.unwatch(tree);
                    }
                    for tree in now.iter().filter(|t| !trees.contains(t)) {
                        if watcher.watch(tree, RecursiveMode::Recursive).is_err() {
                            self.whole.store(false, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    *trees = now;
                }
                let aliases = trees.iter().filter_map(|t| t.canonicalize().ok().filter(|real| real != t).map(|real| (real, t.clone()))).collect();
                *filter.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Filter { flat: flat.clone(), deep: deep.clone(), aliases };
                *watched = (flat, deep);
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let How::Shared(id, _) = self.how {
            shared::hub().remove(id);
        }
    }
}

#[cfg(test)]
mod watch_tests {
    use super::{Filter, Watch, covering_trees, shared};
    use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

    #[test]
    fn whole_trees_and_what_they_let_through() {
        let p = PathBuf::from;
        let flat: BTreeSet<PathBuf> = ["/w", "/w/src", "/w/src/a", "/repo/.git/worktrees/w"].map(p).into();
        let deep = vec![p("/repo/.git/refs")];
        assert_eq!(covering_trees(flat.iter().chain(&deep)), [p("/repo/.git/refs"), p("/repo/.git/worktrees/w"), p("/w")]);
        let filter = Filter { flat: Arc::new(flat), deep, aliases: vec![(p("/private/w"), p("/w"))] };
        for yes in ["/w/Cargo.toml", "/w/src/main.rs", "/w/src/a", "/repo/.git/refs/heads/main", "/repo/.git/worktrees/w/HEAD", "/private/w/src/a/b.rs", "/private/w"] {
            assert!(filter.lets_through(&p(yes)), "{yes}");
        }
        for no in ["/w/target/debug/x", "/w/src/a/deep/c.rs", "/repo/.git/objects/ab/cd", "/private/w/target/x"] {
            assert!(!filter.lets_through(&p(no)), "{no}");
        }
    }

    #[test]
    fn tasks_share_one_watcher_and_each_hears_its_own() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        if super::whole_trees() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("ideae-shared-watch-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let (heard_a, heard_b) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (ta, tb) = (heard_a.clone(), heard_b.clone());
        let mut wa = Watch::new(move || {
            ta.fetch_add(1, Ordering::Relaxed);
        });
        let mut wb = Watch::new(move || {
            tb.fetch_add(1, Ordering::Relaxed);
        });
        wa.sync(Arc::new([a.clone(), dir.clone()].into()), Vec::new());
        wb.sync(Arc::new([b.clone(), dir.clone()].into()), Vec::new());
        assert_eq!(shared::hub().watched(&dir), 2, "one folder, watched once for two");
        let wait = |heard: &AtomicUsize| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while heard.load(Ordering::Relaxed) == 0 && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            heard.load(Ordering::Relaxed)
        };
        std::fs::write(a.join("x"), "1").unwrap();
        assert!(wait(&heard_a) > 0);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(heard_b.load(Ordering::Relaxed), 0, "b does not hear a's folder");
        drop(wa);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while shared::hub().watched(&a) > 0 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(shared::hub().watched(&dir), 1);
        assert_eq!(shared::hub().watched(&a), 0);
        std::fs::write(dir.join("y"), "1").unwrap();
        assert!(wait(&heard_b) > 0, "the folder they shared is still watched for b");
        assert!(wb.whole().load(Ordering::Relaxed));

        // One folder by two paths: watched once, heard by both, kept for the one left.
        #[cfg(unix)]
        {
            let link = dir.join("link-to-b");
            std::os::unix::fs::symlink(&b, &link).unwrap();
            let heard_c = Arc::new(AtomicUsize::new(0));
            let tc = heard_c.clone();
            let mut wc = Watch::new(move || {
                tc.fetch_add(1, Ordering::Relaxed);
            });
            wc.sync(Arc::new([link.clone()].into()), Vec::new());
            assert_eq!(shared::hub().watched(&b), 2);
            std::fs::write(b.join("z"), "1").unwrap();
            assert!(wait(&heard_c) > 0, "heard by the one that asked by the link");
            drop(wb);
            std::thread::sleep(std::time::Duration::from_millis(300));
            heard_c.store(0, Ordering::Relaxed);
            std::fs::write(b.join("w"), "1").unwrap();
            assert!(wait(&heard_c) > 0, "still watched for the one left");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
