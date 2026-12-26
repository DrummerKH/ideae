use super::*;

/// Newest first, through a rename and names in any script; other
/// files of the same commits left out of the patch.
#[test]
fn a_file_s_versions_go_through_its_renames() {
    let dir = crate::testing::fresh("versions");
    crate::testing::new_repo(&dir, "printf 'one\\ntwo\\nthree\\nfour\\n' > 'старый файл.txt'; echo x > other.txt; git add .; git commit -qm first
        git mv 'старый файл.txt' 'new [1].txt'; git commit -qm renamed
        printf 'one\\nTWO\\nthree\\nfour\\n' > 'new [1].txt'; echo y > other.txt; git commit -qam second
        echo z > other.txt; git commit -qam 'not of it'
        printf 'one\\nTWO\\nthree\\nFOUR\\n' > 'new [1].txt'; echo new > untracked.txt");
    let root = dir.join("repo");
    let of = |path: &str, limit: usize| file_versions(&root, path, limit).unwrap();
    let versions = of("new [1].txt", 100).list;
    let told: Vec<(&str, &str, &str)> = versions.iter().map(|v| (v.commit.as_ref().map_or("", |c| c.subject.as_str()), v.before.as_str(), v.path.as_str())).collect();
    assert_eq!(told, [
        ("", "new [1].txt", "new [1].txt"),
        ("second", "new [1].txt", "new [1].txt"),
        ("renamed", "старый файл.txt", "new [1].txt"),
        ("first", "старый файл.txt", "старый файл.txt"),
    ]);
    assert!(file_version_patch(&root, &versions[0]).unwrap().contains("+FOUR"));
    let second = file_version_patch(&root, &versions[1]).unwrap();
    assert!(second.contains("+TWO") && !second.contains("other.txt"), "{second}");
    assert_eq!(file_version_patch(&root, &versions[2]).unwrap(), "", "its name alone");
    assert!(file_version_patch(&root, &versions[3]).unwrap().contains("+one"));
    let one = of("new [1].txt", 1);
    assert!(one.list.len() == 2 && one.more, "one commit, and what is not committed");

    let new = of("untracked.txt", 100).list;
    assert!(new.len() == 1 && new[0].commit.is_none());
    assert!(file_version_patch(&root, &new[0]).unwrap().contains("+new"));

    // Renamed, not committed yet: its history is the old name's.
    crate::testing::sh(&root, "git checkout -q -- .; git mv other.txt moved.txt");
    let moved = of("moved.txt", 100).list;
    assert_eq!((moved.len(), moved[0].before.as_str()), (4, "other.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Renamed by a file manager, git not told: still its history and its diff.
#[test]
fn a_plain_rename_keeps_the_history() {
    let dir = crate::testing::fresh("versions-mv");
    crate::testing::new_repo(&dir, "printf 'one\\ntwo\\nthree\\nfour\\n' > a.txt; git add .; git commit -qm first; mv a.txt b.txt; echo five >> b.txt");
    let root = dir.join("repo");
    let list = file_versions(&root, "b.txt", 100).unwrap().list;
    assert_eq!((list.len(), list[0].before.as_str(), list[1].path.as_str()), (2, "a.txt", "a.txt"));
    let patch = file_version_patch(&root, &list[0]).unwrap();
    assert!(patch.contains("+five") && !patch.contains("+one"), "{patch}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A merge that resolved a conflict in the file is a version of it, one that
/// only took a side in is not; a copy's history starts where it was made.
#[test]
fn merges_and_copies_in_a_file_s_history() {
    let dir = crate::testing::fresh("versions-merge");
    crate::testing::new_repo(&dir, "n=0; c() { n=$((n+1)); export GIT_COMMITTER_DATE=\"2026-01-01T00:00:0${n}Z\"; git commit -q \"$@\"; }
        printf '1\\n2\\n3\\n' > f; git add f; c -m first
        git checkout -qb side; printf '1\\n2\\nS\\n' > f; c -am side
        git checkout -q main; printf '1\\n2\\nM\\n' > f; c -am main
        git merge side >/dev/null || true; printf '1\\n2\\nBOTH\\n' > f; c -am resolved
        git checkout -qb later; printf '0\\n1\\n2\\nBOTH\\n' > f; c -am later
        git checkout -q main; echo x > other; git add other; c -m other; git merge -q --no-edit later
        cp f copy; git add copy; c -m copied");
    let root = dir.join("repo");
    let subjects = |list: &[FileVersion]| list.iter().map(|v| v.commit.as_ref().unwrap().subject.clone()).collect::<Vec<_>>();
    let list = file_versions(&root, "f", 100).unwrap().list;
    let mut told = subjects(&list);
    assert_eq!(told[..2], ["later", "resolved"]);
    told[2..].sort();
    assert_eq!(told[2..], ["first", "main", "side"]);
    assert!(file_version_patch(&root, &list[1]).unwrap().contains("+BOTH"));
    // Main's and the side's, one under the other in the list: the diff of the two has not the side's.
    let of = |subject: &str| list.iter().position(|v| v.commit.as_ref().unwrap().subject == subject).unwrap();
    assert_eq!((of("main"), of("side")), (2, 3));
    assert_eq!(span_misses(&root, &list[2..4], &[]), Some(Misses { left_out: 1, ..Default::default() }));
    // From main's to the merge: the side's comes with it, chosen or not.
    assert_eq!(span_misses(&root, &list[1..3], &list[3..]), Some(Misses { beside: 1, ..Default::default() }));
    assert_eq!(span_misses(&root, &list, &[]), Some(Misses::default()));
    let copy = file_versions(&root, "copy", 100).unwrap().list;
    assert_eq!(subjects(&copy), ["copied"]);
    assert!(file_version_patch(&root, &copy[0]).unwrap().contains("+BOTH"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// No git to ask is not a file of no history; a repository of no commits is.
#[test]
fn git_that_does_not_answer_is_told_apart() {
    let dir = crate::testing::fresh("versions-none");
    assert!(file_versions(&dir.join("gone"), "f", 100).is_none());
    crate::testing::sh(&dir, "git init -q new; echo a > new/f");
    let new = file_versions(&dir.join("new"), "f", 100).unwrap().list;
    assert!(new.len() == 1 && new[0].commit.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Several versions together, from before the oldest of them; two against
/// each other; through a rename that kept little of the text, to the worktree.
#[test]
fn several_versions_are_one_diff() {
    let dir = crate::testing::fresh("versions-span");
    crate::testing::new_repo(&dir, "printf 'a\\nb\\nc\\nd\\n' > old; git add .; git commit -qm one
        printf 'A\\nb\\nc\\nd\\n' > old; git commit -qam two
        printf 'A\\nB\\nc\\nd\\n' > old; git commit -qam three; git mv old new; git commit -qm moved
        printf 'A\\nB\\nC\\nd\\n' > new; git commit -qam four; echo e >> new");
    let root = dir.join("repo");
    let list = file_versions(&root, "new", 100).unwrap().list;
    let subjects: Vec<_> = list.iter().map(|v| v.commit.as_ref().map_or("", |c| c.subject.as_str())).collect();
    assert_eq!(subjects, ["", "four", "moved", "three", "two", "one"]);
    let lines = |patch: &str| patch.lines().filter(|l| (l.starts_with('+') || l.starts_with('-')) && !l.starts_with("+++") && !l.starts_with("---")).map(str::to_string).collect::<Vec<_>>();
    assert_eq!(lines(&file_span_patch(&root, &list[4], &list[3], true).unwrap()), ["-a", "-b", "+A", "+B"], "with what the oldest changed");
    assert_eq!(lines(&file_span_patch(&root, &list[4], &list[3], false).unwrap()), ["-b", "+B"], "from the older as it was left");
    let through = file_span_patch(&root, &list[4], &list[1], true).unwrap();
    assert!(lines(&through).len() == 6, "{through}");
    assert_eq!(lines(&file_span_patch(&root, &list[1], &list[0], false).unwrap()), ["+e"], "to the worktree");
    assert_eq!(lines(&file_span_patch(&root, &list[5], &list[4], true).unwrap()), ["+A", "+b", "+c", "+d"], "from before the first commit");

    // Renamed again, git not told.
    crate::testing::sh(&root, "mv new newest");
    let list = file_versions(&root, "newest", 100).unwrap().list;
    assert_eq!(lines(&file_span_patch(&root, &list[1], &list[0], false).unwrap()), ["+e"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Git's own following of a file, where it is led astray: the old name taken
/// by another file, a move that leaves a stub, a merge of a renamed side,
/// merges that have nothing to do with the file.
#[test]
fn a_file_is_followed_where_names_mislead() {
    let dir = crate::testing::fresh("versions-names");
    crate::testing::new_repo(&dir, r#"n=0; c() { n=$((n+1)); GIT_AUTHOR_DATE="2026-01-01T00:00:$(printf %02d $n)Z" GIT_COMMITTER_DATE="2026-01-01T00:00:$(printf %02d $n)Z" git commit -q "$@"; }
        printf '1\n2\n3\n4\n5\n' > foo; git add .; c -m one; printf '1\n2\n3\n4\nfive\n' > foo; c -am two
        mkdir d; git mv foo d/impl; echo stub > foo; git add .; c -m moved
        git checkout -qb side; git mv d/impl d/name; printf '1\n2\nS\n4\nfive\n' > d/name; git add .; c -m side
        git checkout -q main; printf '1\n2\nM\n4\nfive\n' > d/impl; c -am main
        git merge --no-commit side >/dev/null 2>&1 || true; git rm -q --cached d/impl 2>/dev/null || true; rm -f d/impl; printf '1\n2\nBOTH\n4\nfive\n' > d/name; git add -A; c -m resolved
        for i in 1 2 3; do git checkout -qb b$i; echo $i > o$i; git add .; c -m o$i; git checkout -q main
        n=$((n+1)); GIT_COMMITTER_DATE="2026-01-01T00:00:$(printf %02d $n)Z" git merge -q --no-ff --no-edit b$i; done"#);
    let root = dir.join("repo");
    let subjects = |list: &[FileVersion]| list.iter().map(|v| v.commit.as_ref().unwrap().subject.clone()).collect::<Vec<_>>();
    let list = file_versions(&root, "d/name", 100).unwrap().list;
    let told = subjects(&list);
    assert!(told.starts_with(&["resolved".to_string()]) && told.ends_with(&["moved".into(), "two".into(), "one".into()]) && told.contains(&"side".into()), "{told:?}");
    assert!(file_version_patch(&root, &list[0]).unwrap().contains("+BOTH"));
    assert_eq!(subjects(&file_versions(&root, "d/name", 1).unwrap().list).len(), 2, "three later merges take none of the room");
    let moved = list.iter().position(|v| v.commit.as_ref().unwrap().subject == "moved").unwrap();
    assert_eq!(file_version_patch(&root, &list[moved]).unwrap(), "", "moved as it was, whatever took its old name");
    let through = file_span_patch(&root, &list[moved + 1], &list[0], true).unwrap();
    assert!(through.contains("+BOTH") && through.contains("+five") && !through.contains("stub"), "{through}");

    assert_eq!(span_misses(&root, &list[..], &[]), Some(Misses::default()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Not in the index and ignored, yet on the disk; staged before any commit; no git to ask.
#[test]
fn a_version_s_diff_with_what_is_on_the_disk() {
    let dir = crate::testing::fresh("versions-disk");
    crate::testing::new_repo(&dir, "echo a > cfg; git add .; git commit -qm one; git rm -q --cached cfg; echo cfg > .gitignore; git add .gitignore; git commit -qm untracked; echo b >> cfg");
    let root = dir.join("repo");
    let list = file_versions(&root, "cfg", 100).unwrap().list;
    assert!(list.len() == 3 && list[0].commit.is_none());
    let patch = file_span_patch(&root, &list[2], &list[0], false).unwrap();
    assert!(patch.contains("+b") && !patch.contains("-a"), "{patch}");
    crate::testing::sh(&dir, "git init -q new; echo a > new/f; cd new; git add f");
    let new = dir.join("new");
    let list = file_versions(&new, "f", 100).unwrap().list;
    assert!(file_version_patch(&new, &list[0]).unwrap().contains("+a"));
    assert!(file_version_patch(&dir.join("gone"), &list[0]).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every commit of one second: a merge is still listed after what was made
/// on it. A diff of parallel branches tells what it takes back.
#[test]
fn versions_of_one_second_are_in_order() {
    let dir = crate::testing::fresh("versions-second");
    crate::testing::new_repo(&dir, "export GIT_COMMITTER_DATE=2026-01-01T00:00:00Z
        printf '1\\n2\\n3\\n' > f; git add .; git commit -qm first
        git checkout -qb side; printf '1\\n2\\nS\\n' > f; git commit -qam side1; printf '1\\n2\\nSS\\n' > f; git commit -qam side2
        git checkout -q main; printf '1\\n2\\nM\\n' > f; git commit -qam main
        git merge side >/dev/null || true; printf '1\\n2\\nBOTH\\n' > f; git commit -qam resolved
        printf '1\\n2\\nAFTER\\n' > f; git commit -qam after");
    let root = dir.join("repo");
    let list = file_versions(&root, "f", 100).unwrap().list;
    let subjects: Vec<_> = list.iter().map(|v| v.commit.as_ref().unwrap().subject.as_str()).collect();
    assert!(subjects.len() == 6 && subjects[..2] == ["after", "resolved"] && subjects[5] == "first", "{subjects:?}");
    let of = |subject: &str| list[subjects.iter().position(|s| *s == subject).unwrap()].clone();
    assert_eq!(span_misses(&root, &[of("main"), of("side2")], &[of("side1")]), Some(Misses { left_out: 1, beside: 0, undone: 1 }));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where a name is another thing at another time: another file's, a
/// folder's, a submodule's; and a new file git holds that is not UTF-8.
#[test]
fn a_name_that_was_another_thing() {
    let dir = crate::testing::fresh("versions-things");
    crate::testing::new_repo(&dir, "printf 'unrelated\\n' > b; git add .; git commit -qm b
        printf 'x\\ny\\n' > a; git add .; git commit -qm a; git rm -q b; git commit -qm gone; git mv a b; git commit -qm renamed");
    let root = dir.join("repo");
    let list = file_versions(&root, "b", 100).unwrap().list;
    let subject = |v: &FileVersion| v.commit.as_ref().map_or(String::new(), |c| c.subject.clone());
    assert_eq!(list.iter().map(subject).collect::<Vec<_>>()[..2], ["renamed", "a"]);
    let patch = file_span_patch(&root, &list[1], &list[0], true).unwrap();
    assert!(patch.contains("+x") && !patch.contains("unrelated"), "{patch}");

    // A folder, both sides of a merge at work in it, then a file of its name.
    crate::testing::sh(&root, "mkdir lib; printf '1\\n2\\n3\\n' > lib/run; git add .; git commit -qm run
        git checkout -qb side; echo s > lib/s; git add .; git commit -qm s; git checkout -q main; echo m > lib/m; git add .; git commit -qm m
        git merge -q --no-edit side; git mv lib/run run; git rm -qr lib; git commit -qm out; git mv run lib; git commit -qm in");
    let list = file_versions(&root, "lib", 100).unwrap().list;
    assert!(list.iter().all(|v| !v.commit.as_ref().unwrap().merge), "{:?}", list.iter().map(subject).collect::<Vec<_>>());

    // A file where its folder was: gone, not unread.
    crate::testing::sh(&root, "mkdir d; echo in > d/f; git add .; git commit -qm d; rm -r d; echo file > d");
    let list = file_versions(&root, "d/f", 100).unwrap().list;
    assert!(list[0].commit.is_none() && file_version_patch(&root, &list[0]).unwrap().contains("-in"));

    // Staged, in Latin-1.
    crate::testing::sh(&root, "printf 'caf\\351\\n' > latin; git add latin");
    let list = file_versions(&root, "latin", 100).unwrap().list;
    assert!(file_version_patch(&root, &list[0]).unwrap().contains("+caf"));

    // A submodule: which commit it is at.
    crate::testing::sh(&root, "git init -q sub; git -C sub -c user.name=t -c user.email=t@t commit -q --allow-empty -m one; git add sub 2>/dev/null; git commit -qm sub
        git -C sub -c user.name=t -c user.email=t@t commit -q --allow-empty -m two");
    let list = file_versions(&root, "sub", 100).unwrap().list;
    assert_eq!(list.len(), 2);
    for version in &list {
        assert!(file_version_patch(&root, version).unwrap().contains("+Subproject commit"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
