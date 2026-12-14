use std::sync::atomic::AtomicBool;

use super::{find, follow, icons, parent_names};

/// Kin found by name, without a language server, in a project of `files`
/// (name and text), for the file `of`.
fn kin_of(files: &[(&str, &str)], of: &str) -> std::collections::HashMap<u32, super::Kin> {
    // A folder of each call's own: the tests run at once.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ideae-kin-{}-{call}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let names: Vec<String> = files.iter().map(|(name, _)| name.to_string()).collect();
    let text = files.iter().find(|(name, _)| *name == of).unwrap().1;
    let found = find(&dir, &dir.join(of), text, None, &names, &AtomicBool::new(false), None);
    let _ = std::fs::remove_dir_all(&dir);
    found.kin.expect("read: no shape was known")
}

const BASE: &str = "<?php\nabstract class Base\n{\n    public function __construct() {}\n    public function run(): void {}\n    private function own(): void {}\n    abstract public function size(): int;\n}\n";
const NAMED: &str = "<?php\ninterface Named\n{\n    public function name(): string;\n}\n";
const MIDDLE: &str = "<?php\nclass Middle extends Base implements Named\n{\n    public function __construct() {}\n    public function run(): void {}\n    public function name(): string { return ''; }\n    public function own(): void {}\n    public function size(): int { return 0; }\n}\n";
const LEAF: &str = "<?php\nfinal class Leaf extends Middle\n{\n    public function name(): string { return 'leaf'; }\n}\n";
const LABEL: &str = "<?php\nclass Label implements Named\n{\n    public function name(): string { return 'label'; }\n}\n";

fn project() -> [(&'static str, &'static str); 5] {
    [("Base.php", BASE), ("Named.php", NAMED), ("Middle.php", MIDDLE), ("Leaf.php", LEAF), ("Label.php", LABEL)]
}

/// A class's parents and children, and its methods' like-named ones there,
/// found by name without a language server; a private method and a
/// constructor are no kin.
#[test]
fn a_class_s_kin_and_its_methods_are_found() {
    crate::grammars::register();
    let found = kin_of(&project(), "Middle.php");
    let class = found.get(&1).expect("the class");
    assert_eq!((class.up.len(), class.down.len()), (2, 1), "Base and Named above, Leaf below");
    let run = found.get(&4).expect("run()");
    assert_eq!((run.up.iter().map(|h| h.path.as_str()).collect::<Vec<_>>(), run.down.len()), (vec!["Base.php"], 0), "overrides Base's");
    let name = found.get(&5).expect("name()");
    assert_eq!((name.up.iter().map(|h| h.path.as_str()).collect::<Vec<_>>(), name.down.iter().map(|h| h.line).collect::<Vec<_>>()), (vec!["Named.php"], vec![4]), "implements Named's, Leaf overrides it");
    assert!(!found.contains_key(&6), "Base's own() is private: not overridden");
    assert!(!found.contains_key(&3), "a constructor is each class's own");
}

/// Implementing told from overriding, and each line's icons: an interface's
/// side or an abstract member's is an I, a class's (an abstract one too) a
/// circle; the arrow down has a light theme's icon, the red one up is the same
/// in both.
#[test]
fn implementing_is_told_from_overriding() {
    crate::grammars::register();
    let shown = |found: &std::collections::HashMap<u32, super::Kin>, line: u32, dark: bool| -> String {
        let (on_dark, on_light) = icons(&found[&line]);
        (if dark { on_dark } else { on_light }).to_string().trim_start_matches("side-icons/hierarchy-").trim_end_matches(".svg").to_string()
    };
    let middle = kin_of(&project(), "Middle.php");
    assert!(!middle[&1].implements && !middle[&1].implemented, "a class extends Base, an abstract class extended all the same");
    assert!(!middle[&4].implements && middle[&5].implements && middle[&7].implements, "run() overrides; name() and size() implement");
    assert_eq!([shown(&middle, 1, true), shown(&middle, 4, true), shown(&middle, 5, true), shown(&middle, 7, true)], ["o-both", "o-up", "i-both", "i-up"]);
    assert_eq!([shown(&middle, 1, false), shown(&middle, 7, false)], ["o-both-light", "i-up"]);
    let named = kin_of(&project(), "Named.php");
    assert_eq!([shown(&named, 1, true), shown(&named, 3, true), shown(&named, 3, false)], ["i-down", "i-down", "i-down-light"], "an interface and its method are implemented");
    let base = kin_of(&project(), "Base.php");
    assert_eq!([shown(&base, 1, true), shown(&base, 4, true), shown(&base, 6, true)], ["o-down", "o-down", "i-down"], "extended; run() overridden; size() implemented");
    let label = kin_of(&project(), "Label.php");
    assert_eq!([shown(&label, 1, true), shown(&label, 3, true)], ["i-up", "i-up"], "a class that implements an interface alone");
}

/// A struct or an enum is extended by nothing: its `impl` blocks, or an `impl
/// From<Point> for Other`, are no kin below it.
#[test]
fn a_struct_has_nothing_below() {
    crate::grammars::register();
    let point = "pub struct Point {\n    x: i32,\n}\n\nimpl Point {\n    pub fn new() -> Self { Point { x: 0 } }\n}\n";
    let other = "pub struct Other;\n\nimpl From<Point> for Other {\n    fn from(_: Point) -> Self { Other }\n}\n";
    let found = kin_of(&[("point.rs", point), ("other.rs", other)], "point.rs");
    assert!(found.is_empty(), "{:?}", found.keys());
}

/// A read given up (a newer one took its place) finds no more; one of
/// declarations shaped as at the last read reads nothing, one with another
/// member reads again.
#[test]
fn a_read_given_up_or_of_the_same_shape_finds_nothing() {
    crate::grammars::register();
    let dir = std::env::temp_dir().join(format!("ideae-kin-stopped-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in project() {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let names: Vec<String> = project().iter().map(|(name, _)| name.to_string()).collect();
    let read = |text: &str, stop: bool, known: Option<u64>| find(&dir, &dir.join("Middle.php"), text, None, &names, &AtomicBool::new(stop), known);
    assert!(read(MIDDLE, true, None).kin.is_some_and(|kin| kin.is_empty()), "given up");
    let shape = read(MIDDLE, false, None).shape;
    assert!(read(&MIDDLE.replacen("<?php\n", "<?php\n\n", 1), false, Some(shape)).kin.is_none(), "a line above, the same declarations");
    assert!(read(&MIDDLE.replace("public function size", "abstract public function size"), false, Some(shape)).kin.is_some(), "a member made abstract");
    assert!(read(&MIDDLE.replace("own()", "mine()"), false, Some(shape)).kin.is_some(), "a member renamed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Rust trait's methods are its signatures: implemented in an `impl` of it.
#[test]
fn a_trait_s_signatures_are_implemented() {
    crate::grammars::register();
    let shape = "pub trait Shape {\n    fn area(&self) -> f64;\n}\n";
    let circle = "pub struct Circle;\n\nimpl Shape for Circle {\n    fn area(&self) -> f64 { 1.0 }\n}\n";
    let found = kin_of(&[("shape.rs", shape), ("circle.rs", circle)], "shape.rs");
    assert_eq!(found.get(&0).map(|k| k.down.len()), Some(1), "the trait: the impl below");
    assert!(found.get(&1).is_some_and(|k| k.implemented && k.down.len() == 1), "area(): implemented");
}

/// A subclass nested in its parent is below it; a method named `init` is
/// overridden as any other.
#[test]
fn a_nested_subclass_and_init() {
    crate::grammars::register();
    let outer = "class Outer {\n    void init() {}\n    static class Inner extends Outer {\n        void init() {}\n    }\n}\n";
    let found = kin_of(&[("Outer.java", outer)], "Outer.java");
    assert_eq!(found.get(&0).map(|k| k.down.len()), Some(1), "Inner, inside Outer's lines, is below it");
    assert!(found.get(&1).is_some_and(|k| k.down.len() == 1), "Outer's init() overridden in Inner");
}

/// A parent of its own name (a framework's) is not the class itself, found
/// by its file's name.
#[test]
fn a_parent_of_the_same_name_is_not_itself() {
    crate::grammars::register();
    let request = "<?php\nnamespace App;\n\nclass Request extends \\Framework\\Http\\Request\n{\n    public function rules(): array { return []; }\n}\n";
    assert!(kin_of(&[("Request.php", request)], "Request.php").is_empty());
}

/// Python's dunders and `_hooks` are what a subclass overrides most.
#[test]
fn python_s_dunders_are_overridden() {
    crate::grammars::register();
    let base = "class Base:\n    def __str__(self):\n        return ''\n\n    def _hook(self):\n        pass\n";
    let leaf = "from base import Base\n\n\nclass Leaf(Base):\n    def __str__(self):\n        return 'leaf'\n\n    def _hook(self):\n        pass\n";
    let found = kin_of(&[("base.py", base), ("leaf.py", leaf)], "leaf.py");
    assert!(found.get(&4).is_some_and(|k| k.up.len() == 1) && found.get(&7).is_some_and(|k| k.up.len() == 1), "{:?}", found.keys());
}

/// A parent found by its file's name is that file's type of its name, not
/// the first one there.
#[test]
fn a_parent_s_file_s_type_of_its_name() {
    crate::grammars::register();
    let base = "export interface BaseProps {\n  a: number;\n}\n\nexport class Base {\n  run(): void {}\n}\n";
    let leaf = "import { Base } from './Base';\n\nexport class Leaf extends Base {\n  run(): void {}\n}\n";
    let found = kin_of(&[("Base.ts", base), ("Leaf.ts", leaf)], "Leaf.ts");
    assert_eq!(found.get(&2).map(|k| k.up.iter().map(|h| h.line).collect::<Vec<_>>()), Some(vec![5]), "class Base, line 5");
    assert!(found.get(&3).is_some_and(|k| k.up.len() == 1), "run() overrides Base's");
}

#[test]
fn a_head_s_parents_are_read_with_where_they_are() {
    let names = |lines: &[&str], from: (u32, u32), python: bool| -> Vec<(String, u32, u32)> { parent_names(lines, from, lines.len() as u32, python, true) };
    let php = ["final class Leaf extends \\App\\Middle implements Named,", "    \\Countable {"];
    assert_eq!(names(&php, (0, 16), false), [("\\App\\Middle".into(), 0, 30), ("Named".into(), 0, 48), ("\\Countable".into(), 1, 5)]);
    let java = ["class Box<T extends Comparable<T>> extends Base<T> implements java.util.List<T> {"];
    assert_eq!(names(&java, (0, 9), false), [("Base".into(), 0, 43), ("java.util.List".into(), 0, 72)]);
    let kotlin = ["class Leaf(val x: Int) : Middle(x), Named where T : Any {"];
    assert_eq!(names(&kotlin, (0, 10), false), [("Middle".into(), 0, 25), ("Named".into(), 0, 36)]);
    let python = ["class Leaf(Middle, abc.ABC, metaclass=Meta):"];
    assert_eq!(names(&python, (0, 10), true), [("Middle".into(), 0, 11), ("abc.ABC".into(), 0, 23)]);
    assert!(names(&["class Plain {"], (0, 11), false).is_empty());
    // C++'s access words are passed by; a Rust trait's bounds are each a parent.
    let cpp = ["class Leaf : public Base, protected virtual Other {"];
    assert_eq!(names(&cpp, (0, 10), false), [("Base".into(), 0, 20), ("Other".into(), 0, 44)]);
    let rust = ["pub trait Shape: Area + Debug {"];
    assert_eq!(names(&rust, (0, 15), false), [("Area".into(), 0, 17), ("Debug".into(), 0, 24)]);
    // An enum's `:` gives its values' type: only `implements` names a parent.
    let backed = ["enum Suit: string implements HasLabel {"];
    assert_eq!(parent_names(&backed, (0, 9), 0, false, false), [("HasLabel".into(), 0, 29)]);
    // A declaration with no body ends at its own last line: the next one's words are not its parents.
    let bodiless = ["class NotFound(m: String) : RuntimeException(m)", "fun handle(): Response {"];
    assert_eq!(parent_names(&bodiless, (0, 14), 0, false, true), [("RuntimeException".into(), 0, 28)]);
    // A function type's `->` closes nothing; `::` is a part of a name.
    let arrow = ["class Adapter(private val onClick: (Item) -> Unit) : ListAdapter<Item>() {"];
    assert_eq!(names(&arrow, (0, 13), false), [("ListAdapter".into(), 0, 53)]);
    let qualified = ["class Case : public testing::Test {"];
    assert_eq!(names(&qualified, (0, 10), false), [("testing::Test".into(), 0, 29)]);
    let rust = ["pub trait Shown: std::fmt::Debug {"];
    assert_eq!(names(&rust, (0, 15), false), [("std::fmt::Debug".into(), 0, 27)]);
}

/// What says a member is abstract is the syntax tree's: a keyword before its
/// name, C++'s `= 0`, Python's decorator; not a word of a comment, a
/// parameter or a string on its line.
#[test]
fn abstract_is_the_syntax_s_not_a_word_of_the_line() {
    crate::grammars::register();
    let abstract_of = |file: &str, text: &str| -> Vec<(String, bool)> {
        super::super::outline::outline(std::path::Path::new(file), text).into_iter().filter(|i| super::is_member(&i.kind)).map(|i| (i.name, i.is_abstract)).collect()
    };
    let php = "<?php\nabstract class Base\n{\n    abstract public function size(): int;\n    public function bind($abstract, $concrete = null) {}\n    public function run(): void {} // abstract once\n    #[Note('abstract')]\n    public function noted(): void {}\n}\n";
    assert_eq!(abstract_of("Base.php", php), [("size".into(), true), ("bind".into(), false), ("run".into(), false), ("noted".into(), false)]);
    let java = "abstract class Shape {\n    abstract double area();\n    /* abstract */ double scale(double abstractness) { return 1; }\n}\n";
    assert_eq!(abstract_of("Shape.java", java), [("area".into(), true), ("scale".into(), false)]);
    let kotlin = "abstract class Shape {\n    abstract fun area(): Double\n    open fun name(): String = \"abstract\"\n}\n";
    assert_eq!(abstract_of("Shape.kt", kotlin), [("area".into(), true), ("name".into(), false)]);
    let ts = "abstract class Shape {\n  abstract area(): number;\n  name(): string { return 'abstract'; }\n}\n";
    assert_eq!(abstract_of("shape.ts", ts), [("area".into(), true), ("name".into(), false)]);
    let cpp = "class Shape {\npublic:\n    virtual double area() const = 0;\n    virtual double scale(int abstract_ = 0) const;\n};\n";
    assert_eq!(abstract_of("shape.hpp", cpp), [("area".into(), true), ("scale".into(), false)]);
    let python = "import abc\n\nclass Shape(abc.ABC):\n    @abc.abstractmethod\n    def area(self):\n        ...\n\n    # abstractmethod no more\n    def name(self):\n        return 'abstract'\n";
    assert_eq!(abstract_of("shape.py", python), [("area".into(), true), ("name".into(), false)]);
}

/// Without a language server, a file's types are looked for in one search:
/// each finds its own, a line of both is both's.
#[test]
fn a_file_s_types_are_found_in_one_search() {
    crate::grammars::register();
    let shapes = "<?php\ninterface Round\n{\n    public function radius(): float;\n}\n\ninterface Square\n{\n    public function side(): float;\n}\n";
    let circle = "<?php\nclass Circle implements Round\n{\n    public function radius(): float { return 1; }\n}\n";
    let both = "<?php\nclass Odd implements Round, Square\n{\n    public function radius(): float { return 1; }\n    public function side(): float { return 1; }\n}\n";
    let found = kin_of(&[("shapes.php", shapes), ("Circle.php", circle), ("Odd.php", both)], "shapes.php");
    let below = |line: u32| -> Vec<String> {
        let mut paths: Vec<String> = found.get(&line).map(|k| k.down.iter().map(|h| h.path.clone()).collect()).unwrap_or_default();
        paths.sort();
        paths
    };
    assert_eq!((below(1), below(3)), (vec!["Circle.php".to_string(), "Odd.php".to_string()], vec!["Circle.php".to_string(), "Odd.php".to_string()]), "Round and its radius()");
    assert_eq!((below(6), below(8)), (vec!["Odd.php".to_string()], vec!["Odd.php".to_string()]), "Square and its side()");
}

/// A file whose kin are in the file itself is read once for a shape: a line
/// typed above its declarations reads nothing, and its places and marks
/// follow them there.
#[test]
fn kin_in_the_file_itself_follow_its_declarations() {
    crate::grammars::register();
    let dir = std::env::temp_dir().join(format!("ideae-kin-own-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text = "class Base:\n    def run(self):\n        pass\n\n\nclass Leaf(Base):\n    def run(self):\n        pass\n";
    std::fs::write(dir.join("shapes.py"), text).unwrap();
    let names = vec!["shapes.py".to_string()];
    let read = |text: &str, known: Option<u64>| find(&dir, &dir.join("shapes.py"), text, None, &names, &AtomicBool::new(false), known);
    let first = read(text, None);
    let kin = first.kin.expect("read whole");
    assert_eq!(kin[&5].up.iter().map(|h| h.line).collect::<Vec<_>>(), [1], "Leaf extends Base, line 1");
    let moved = format!("import os\n\n{text}");
    let again = read(&moved, Some(first.shape));
    assert!(again.kin.is_none(), "the same declarations: nothing read");
    let kin = follow(kin, "shapes.py", &first.declarations, &again.declarations);
    let mut lines: Vec<u32> = kin.keys().copied().collect();
    lines.sort();
    assert_eq!(lines, [2, 3, 7, 8], "Base, its run(), Leaf, its run(): two lines down");
    assert_eq!((kin[&7].up[0].line, kin[&2].down[0].line, kin[&8].up[0].line), (3, 8, 4), "their places two lines down as well");
    let _ = std::fs::remove_dir_all(&dir);
}
