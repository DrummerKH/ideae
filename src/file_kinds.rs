//! Which files are tests': by the built-in rules (a folder of tests, a name
//! as tests have it in its language) and by a project's own globs (`tests`
//! of its layers, `[project] tests` in a team's .ideae.toml). Asked when a
//! list's data changes, never while drawing.

//! Which files are tests' and which are translations': by the built-in
//! rules (a folder of tests, a name as tests have it in its language; a
//! folder of translations, a format only they are in, a file named by its
//! language) and by a project's own globs (`tests` and `translations` of its
//! layers, `[project] tests` in a team's .ideae.toml). Asked when a list's
//! data changes, never while drawing.

use std::sync::Arc;

/// What a file is to a list that puts some apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, PartialOrd, Ord)]
pub enum Kind {
    #[default]
    Code,
    Test,
    Translation,
}

/// A layer's globs, those that parse.
#[derive(Default)]
struct Globs {
    globs: Vec<String>,
    set: Option<globset::GlobSet>,
}

impl Globs {
    fn new(globs: &[String]) -> Self {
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

    fn matches(&self, path: &str) -> bool {
        self.set.as_ref().is_some_and(|set| set.is_match(path.replace('\\', "/")))
    }
}

/// A project's rules: the built-in ones and its own globs, from its root.
#[derive(Default)]
pub struct FileKinds {
    tests: Globs,
    translations: Globs,
}

impl FileKinds {
    /// Globs that do not parse are left out.
    pub fn new(tests: &[String], translations: &[String]) -> Self {
        Self { tests: Globs::new(tests), translations: Globs::new(translations) }
    }

    /// Whether `path` (from the project's root, `/` or `\` between its parts) is a test's.
    pub fn is_test(&self, path: &str) -> bool {
        is_test_path(path) || self.tests.matches(path)
    }

    /// What `path` is; a test's translations (`src/test/resources/messages_de.properties`) are the test's.
    pub fn kind(&self, path: &str) -> Kind {
        if self.is_test(path) {
            Kind::Test
        } else if is_translation_path(path) || self.translations.matches(path) {
            Kind::Translation
        } else {
            Kind::Code
        }
    }
}

impl PartialEq for FileKinds {
    fn eq(&self, other: &Self) -> bool {
        (&self.tests.globs, &self.translations.globs) == (&other.tests.globs, &other.translations.globs)
    }
}

impl std::fmt::Debug for FileKinds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileKinds").field("tests", &self.tests.globs).field("translations", &self.translations.globs).finish()
    }
}

/// The rules of the project at `root`, as its layers resolved them.
pub fn of_root(root: &std::path::Path) -> Arc<FileKinds> {
    crate::layers::of_root(root).kinds.clone()
}

/// Whether a file is a test's by the built-in rules: in a folder of tests,
/// or named as tests are.
pub fn is_test_path(path: &str) -> bool {
    // .maestro: Maestro's flows, a mobile app's UI tests in YAML.
    const FOLDERS: [&str; 11] = ["tests", "test", "__tests__", "testdata", "e2e", "cypress", "__mocks__", "__snapshots__", "testfixtures", "test-fixtures", ".maestro"];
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

/// Whether a file is a translation's by the built-in rules: in a folder of
/// translations (`l10n/`, `locales/`, `lang/de/`, `de.lproj/`), in a format
/// only translations are in (gettext, XLIFF, ARB, Apple's strings), an
/// Android or Compose `values*/strings.xml`, or one of a set named by its
/// language (`messages_de.properties`, `Strings.de.resx`, `pt-BR.json`).
pub fn is_translation_path(path: &str) -> bool {
    const FOLDERS: [&str; 11] = ["l10n", "i18n", "locale", "locales", "_locales", "translations", "localization", "localizations", "localisation", "localisations", "LC_MESSAGES"];
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let Some((&name, dirs)) = parts.split_last() else { return false };
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let ext = ext.to_ascii_lowercase();
    if matches!(ext.as_str(), "po" | "pot" | "mo" | "xliff" | "xlf" | "arb" | "strings" | "stringsdict" | "xcstrings" | "resw" | "qm") {
        return true;
    }
    // Code in a folder of translations is what loads them (src/i18n/mod.rs), unless named by its language (locales/de.ts).
    let source = matches!(
        ext.as_str(),
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "kt" | "kts" | "java" | "swift" | "go" | "py" | "rb" | "dart" | "cs" | "scala" | "c" | "cc" | "cpp" | "h" | "hpp" | "m" | "mm" | "vue" | "svelte" | "ex" | "exs"
    );
    let data = !source || is_locale(stem) || dirs.last().is_some_and(|dir| is_locale(dir));
    for (ix, dir) in dirs.iter().enumerate() {
        if data && FOLDERS.iter().any(|folder| dir.eq_ignore_ascii_case(folder)) {
            return true;
        }
        // lang/ alone is often a language's code (a compiler's, a grammar's): a translation's when what is in it is named by a language.
        if ["lang", "langs", "languages"].iter().any(|folder| dir.eq_ignore_ascii_case(folder)) && is_locale(dirs.get(ix + 1).copied().unwrap_or(stem)) {
            return true;
        }
        // Base.lproj holds the storyboards themselves.
        if dir.strip_suffix(".lproj").is_some_and(is_locale) {
            return true;
        }
    }
    if ext == "xml" && dirs.last().is_some_and(|dir| *dir == "values" || dir.starts_with("values-")) && (stem.starts_with("strings") || stem.starts_with("plurals")) {
        return true;
    }
    match ext.as_str() {
        // messages_de.properties, messages_pt_BR.properties: a ResourceBundle's; application_it.properties is Spring's profile.
        "properties" => {
            let mut parts = stem.split('_');
            let base = parts.next().unwrap_or_default();
            !["application", "bootstrap"].iter().any(|spring| base.eq_ignore_ascii_case(spring))
                && parts.next().is_some_and(|lang| is_language(lang) && parts.all(|rest| is_region(rest) || is_script(rest)))
        }
        "resx" => stem.rsplit_once('.').is_some_and(|(_, culture)| is_locale(culture)),
        // en.json alone is too often something else (es.yml, ml.yaml, ha.json): with its country, or in messages/ (next-intl).
        "json" | "yml" | "yaml" | "toml" => is_locale(stem) && (stem.contains(['-', '_']) || dirs.last().is_some_and(|dir| dir.eq_ignore_ascii_case("messages"))),
        _ => false,
    }
}

/// A language's code (ISO 639-1, and the old ones Java and Android still
/// write), maybe with its script and country: `de`, `pt-BR`, `pt_BR`,
/// `zh-Hans`, `sr-Latn-RS`, `es-419`, Android's `pt-rBR`.
fn is_locale(text: &str) -> bool {
    let mut parts = text.split(['-', '_']);
    parts.next().is_some_and(is_language) && parts.all(|part| is_region(part) || is_script(part) || part.strip_prefix('r').is_some_and(is_region))
}

fn is_language(code: &str) -> bool {
    const CODES: &str = "aa ab ae af ak am an ar as av ay az ba be bg bh bi bm bn bo br bs ca ce ch co cr cs cu cv cy da de dv dz ee el en eo es et eu fa ff fi fj fo fr fy ga gd gl gn gu gv ha he hi ho hr ht hu hy hz ia id ie ig ii ik in io is it iu iw ja ji jv ka kg ki kj kk kl km kn ko kr ks ku kv kw ky la lb lg li ln lo lt lu lv mg mh mi mk ml mn mr ms mt my na nb nd ne ng nl nn no nr nv ny oc oj om or os pa pi pl ps pt qu rm rn ro ru rw sa sc sd se sg si sk sl sm sn so sq sr ss st su sv sw ta te tg th ti tk tl tn to tr ts tt tw ty ug uk ur uz ve vi vo wa wo xh yi yo za zh zu fil yue ckb haw";
    (2..=3).contains(&code.len()) && CODES.split(' ').any(|known| known == code)
}

fn is_region(code: &str) -> bool {
    (code.len() == 2 && code.chars().all(|c| c.is_ascii_uppercase())) || (code.len() == 3 && code.chars().all(|c| c.is_ascii_digit()))
}

fn is_script(code: &str) -> bool {
    let mut chars = code.chars();
    code.len() == 4 && chars.next().is_some_and(|c| c.is_ascii_uppercase()) && chars.all(|c| c.is_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{FileKinds, Kind, is_test_path, is_translation_path};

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
            "app_standalone/.maestro/player/subtitles_cea608.yaml",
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
        let rules = FileKinds::new(&["qa/**".into(), "**/*.t".into(), "[".into()], &[]);
        for path in ["qa/smoke/run.sh", "lib/a/b.t", "b.t", "tests/a.rs", "qa\\x.py"] {
            assert!(rules.is_test(path), "{path}");
        }
        for path in ["src/qa/a.rs", "lib/a.pm", "lib/a.tt"] {
            assert!(!rules.is_test(path), "{path}");
        }
        assert!(!FileKinds::default().is_test("qa/a.sh"));
    }

    /// A translation's file is told by its path: a folder of them, a format only they are in, a name of a language among others.
    #[test]
    fn a_translation_is_told_by_its_path() {
        for path in [
            "app/src/main/res/values-b+zh+Hant/strings.xml",
            "app/src/main/res/values-pt-rBR/strings.xml",
            "app/src/main/res/values/strings.xml",
            "app/src/main/res/values-de/plurals.xml",
            "composeApp/src/commonMain/composeResources/values-fr/strings.xml",
            "lib/l10n/app_en.arb",
            "src/i18n/de.json",
            "public/locales/en/translation.json",
            "config/locales/de.yml",
            "ext/_locales/de/messages.json",
            "translations/messages.fr.yaml",
            "lang/de/auth.php",
            "resources/lang/pt_BR.json",
            "app/locale/de/LC_MESSAGES/django.po",
            "po/ru.po",
            "messages.pot",
            "src/locale/messages.de.xlf",
            "App/de.lproj/Main.storyboard",
            "App/Base.lproj/Localizable.strings",
            "App/Localizable.xcstrings",
            "src/main/resources/messages_de.properties",
            "src/main/resources/Messages_pt_BR.properties",
            "Resources/Strings.de-DE.resx",
            "web/messages/de.json",
            "web/i18n\\fr.json",
            "data/pt-BR.json",
            "web/src/locales/de.ts",
            "web/src/i18n/de/index.ts",
        ] {
            assert!(is_translation_path(path), "{path}");
        }
        for path in [
            "app/src/main/res/values/colors.xml",
            "app/src/main/res/values-night/themes.xml",
            "app/src/main/res/layout/strings.xml",
            "src/lang/parser.rs",
            "compiler/lang/ast/Node.kt",
            "App/Base.lproj/Main.storyboard",
            "src/main/resources/application.properties",
            "src/main/resources/application_dev.properties",
            "Resources/Form1.resx",
            "deploy/es.yml",
            "ml.yaml",
            "src/messages/Inbox.tsx",
            "src/i18n/mod.rs",
            "web/src/locale/index.ts",
            "app/l10n/Loader.kt",
            "src/main/resources/application_it.properties",
            "src/main/resources/bootstrap_de.properties",
            "web/cart.ts",
            "src/Language.php",
        ] {
            assert!(!is_translation_path(path), "{path}");
        }
    }

    /// A project's own globs add translations; a test's file stays a test's.
    #[test]
    fn a_project_s_translations_add_to_them() {
        let rules = FileKinds::new(&[], &["content/*/text.md".into()]);
        assert_eq!(rules.kind("content/de/text.md"), Kind::Translation);
        assert_eq!(rules.kind("src/test/resources/messages_de.properties"), Kind::Test);
        assert_eq!(rules.kind("src/main/kotlin/App.kt"), Kind::Code);
        assert_eq!(FileKinds::default().kind("content/de/text.md"), Kind::Code);
    }
}
