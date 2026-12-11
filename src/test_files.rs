//! Which files are tests': by the built-in rules (a folder of tests, a name
//! as tests have it in its language) and by a project's own globs (`tests`
//! of its layers, `[project] tests` in a team's .ideae.toml). Asked when a
//! list's data changes, never while drawing.

use std::sync::Arc;

/// A project's rules: the built-in ones and its own globs, from its root.
#[derive(Default)]
pub struct TestFiles {
    globs: Vec<String>,
    set: Option<globset::GlobSet>,
}

impl TestFiles {
    /// Globs that do not parse are left out.
    pub fn new(globs: &[String]) -> Self {
        let globs: Vec<String> = globs.iter().map(|g| g.trim().trim_start_matches("./").to_string()).filter(|g| !g.is_empty()).collect();
        let mut set = globset::GlobSetBuilder::new();
        for glob in &globs {
            if let Ok(glob) = globset::GlobBuilder::new(glob).literal_separator(true).build() {
                set.add(glob);
            }
        }
        let set = if globs.is_empty() { None } else { set.build().ok() };
        Self { globs, set }
    }

    /// Whether `path` (from the project's root, `/` or `\` between its parts) is a test's.
    pub fn is_test(&self, path: &str) -> bool {
        is_test_path(path) || self.set.as_ref().is_some_and(|set| set.is_match(path.replace('\\', "/")))
    }
}

impl PartialEq for TestFiles {
    fn eq(&self, other: &Self) -> bool {
        self.globs == other.globs
    }
}

impl std::fmt::Debug for TestFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("TestFiles").field(&self.globs).finish()
    }
}

/// The rules of the project at `root`, as its layers resolved them.
pub fn of_root(root: &std::path::Path) -> Arc<TestFiles> {
    crate::layers::of_root(root).tests.clone()
}

/// Whether a file is a test's by the built-in rules: in a folder of tests,
/// or named as tests are.
pub fn is_test_path(path: &str) -> bool {
    const FOLDERS: [&str; 10] = ["tests", "test", "__tests__", "testdata", "e2e", "cypress", "__mocks__", "__snapshots__", "testfixtures", "test-fixtures"];
    // As git names it, or as a language server or the file system does on Windows.
    let mut parts = path.split(['/', '\\']).rev();
    let name = parts.next().unwrap_or_default();
    let ext = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or_default();
    // Elsewhere spec/ often holds an API's specification (api/spec/openapi.yaml).
    let specs = matches!(ext, "rb" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs");
    if parts.any(|dir| {
        FOLDERS.iter().any(|folder| dir.eq_ignore_ascii_case(folder)) || (specs && (dir.eq_ignore_ascii_case("spec") || dir.eq_ignore_ascii_case("specs"))) || test_source_set(dir)
    }) {
        return true;
    }
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    match ext {
        "feature" => true,
        "go" => stem.ends_with("_test"),
        "rs" => stem == "tests" || stem.ends_with("_tests") || stem.ends_with("_test"),
        "py" => stem.starts_with("test_") || stem.ends_with("_test") || stem == "tests" || stem == "conftest",
        "rb" => stem.ends_with("_spec") || stem.ends_with("_test"),
        "php" | "cs" | "swift" => stem.ends_with("Test") || stem.ends_with("Tests"),
        "java" | "kt" | "scala" => stem.ends_with("Test") || stem.ends_with("Tests") || stem.ends_with("IT") || stem.ends_with("Spec"),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => [".test", ".spec", "-spec", ".cy"].iter().any(|end| stem.ends_with(end)),
        _ => false,
    }
}

/// A JVM source set named as tests are (Gradle, Android): `androidTest`,
/// `integrationTest`, `unitTests`. Named in camelCase, from a lowercase
/// letter: a folder in PascalCase (`SpeedTest`, `AbTest`) is a feature's.
fn test_source_set(dir: &str) -> bool {
    let stem = dir.strip_suffix("Tests").or_else(|| dir.strip_suffix("Test"));
    dir.chars().next().is_some_and(|c| c.is_lowercase()) && stem.and_then(|s| s.chars().next_back()).is_some_and(|c| c.is_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{TestFiles, is_test_path};

    /// A test's file is told by its path: a folder of tests, or a name as tests have it in its language.
    #[test]
    fn a_test_is_told_by_its_path() {
        for path in [
            "tests/Unit/CartTest.php",
            "src/Cart/CartTest.php",
            "app/__tests__/cart.js",
            "spec/cart_spec.rb",
            "spec/models/cart.rb",
            "web/specs/cart.ts",
            "pkg/cart_test.go",
            "test_cart.py",
            "web/cart.test.tsx",
            "web/cart.spec.ts",
            "features/cart.feature",
            "Tests/Cart.php",
            "core/src/x/tests/a.rs",
            "src/task/unicode_tests.rs",
            "app/tests.py",
            "conftest.py",
            "web/app.e2e-spec.ts",
            "web/cart.cy.ts",
            "src/CartIT.java",
            "src\\Tests\\Cart.php",
            "app/src/androidTest/java/a/CartScreen.kt",
            "src/integrationTest/kotlin/Api.kt",
            "src/testFixtures/java/Carts.java",
        ] {
            assert!(is_test_path(path), "{path}");
        }
        for path in [
            "src/Cart.php",
            "src/Testing.php",
            "src/contest.rs",
            "web/cart.ts",
            "latest/a.py",
            "src/TestCase.php",
            "attest.go",
            "api/spec/openapi.yaml",
            "docs/specs/design.md",
            "src/main/kotlin/Latest.kt",
            "src/Contest/a.kt",
            "src/Domain/SpeedTest/Service.php",
            "src/Feature/AbTests/Variant.cs",
        ] {
            assert!(!is_test_path(path), "{path}");
        }
    }

    /// A project's own globs add to the built-in rules.
    #[test]
    fn a_project_s_own_rules_add_to_them() {
        let rules = TestFiles::new(&["qa/**".into(), "**/*.t".into(), "[".into()]);
        for path in ["qa/smoke/run.sh", "lib/a/b.t", "b.t", "tests/a.rs", "qa\\x.py"] {
            assert!(rules.is_test(path), "{path}");
        }
        for path in ["src/qa/a.rs", "lib/a.pm", "lib/a.tt"] {
            assert!(!rules.is_test(path), "{path}");
        }
        assert!(!TestFiles::default().is_test("qa/a.sh"));
    }
}
