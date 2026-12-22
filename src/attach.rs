//! Files given to an agent with a prompt, a new task's or a question's: an
//! image pasted from the clipboard, files dropped from a file manager or
//! chosen on disk, the pictures of the ticket its title names. Kept by the dialog until the agent's folder is there, then
//! written into its `.ideae/in/` (out of git as `.ideae/` is, kept in the
//! archive) and named in the prompt by their paths: every agent reads a file.

use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use gpui_kit::component::attachment::{Attachment as Card, AttachmentContent, AttachmentMedia, AttachmentTitle};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::*;

pub use ideae_core::out::IN;

/// A file larger than this is not attached.
const MOST: u64 = 64 << 20;

#[derive(Clone)]
pub enum Source {
    /// An image from the clipboard: in memory alone.
    Image(Arc<Image>),
    /// A file of this machine, read when it is written.
    File(PathBuf),
    /// Text made here.
    Text(String),
}

#[derive(Clone)]
pub struct Attachment {
    pub name: String,
    pub source: Source,
    /// The ticket it came from: gone when the title names another.
    ticket: Option<String>,
}

pub type Attached = Vec<Attachment>;

impl Attachment {
    fn image(image: Image) -> Self {
        Self { name: format!("image.{}", image.format.extension()), source: Source::Image(Arc::new(image)), ticket: None }
    }

    /// A picture by what its bytes are; none when they are no picture.
    pub fn of_bytes(bytes: Vec<u8>) -> Option<Self> {
        Some(Self::image(Image::from_bytes(picture_format(&bytes)?, bytes)))
    }

    pub fn file(path: PathBuf) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().into_owned();
        Some(Self { name, source: Source::File(path), ticket: None })
    }

    pub fn text(name: String, text: String) -> Self {
        Self { name, source: Source::Text(text), ticket: None }
    }

    /// A ticket's picture, by what its bytes are; none when they are no picture.
    pub fn of_ticket(key: &str, name: &str, bytes: Vec<u8>) -> Option<Self> {
        let format = picture_format(&bytes)?;
        let ext = format.extension();
        let named = Path::new(name).extension().is_some_and(|e| is_picture(&format!("x.{}", e.to_string_lossy())));
        let name = if named { name.to_string() } else { format!("{name}.{ext}") };
        Some(Self { name, source: Source::Image(Arc::new(Image::from_bytes(format, bytes))), ticket: Some(key.to_string()) })
    }

    pub fn is_picture(&self) -> bool {
        matches!(self.source, Source::Image(_)) || is_picture(&self.name)
    }

    /// Drawn as a picture rather than a name.
    fn picture(&self) -> Option<ImageSource> {
        match &self.source {
            Source::Image(image) => Some(ImageSource::Image(image.clone())),
            Source::File(path) => is_picture(&self.name).then(|| ImageSource::from(path.clone())),
            Source::Text(_) => None,
        }
    }
}

pub fn picture_format(bytes: &[u8]) -> Option<ImageFormat> {
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [0xff, 0xd8, 0xff, ..] => ImageFormat::Jpeg,
        [b'G', b'I', b'F', b'8', ..] => ImageFormat::Gif,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ImageFormat::Webp,
        [b'B', b'M', ..] => ImageFormat::Bmp,
        _ => return None,
    })
}

fn is_picture(name: &str) -> bool {
    let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg")
}

/// Written into `root`'s `.ideae/in/`, here or on its host, a name taken
/// there not written over: their paths from `root`, with `/`; then what
/// could not be, in words.
pub fn write(root: &Path, files: &[Attachment]) -> (Vec<String>, Vec<String>) {
    let (mut written, mut failed) = (Vec::new(), Vec::new());
    let dir = root.join(IN);
    if let Err(e) = crate::hostfs::create_dir_all(&dir) {
        failed.push(format!("{IN}: {e}"));
        return (written, failed);
    }
    if crate::hosts::is_remote(root) {
        // There, as `ensure_excluded` does here: no agent's hook may have run yet.
        let _ = crate::hostfs::run(root, "sh", &["-c", EXCLUDE_THERE], &[], None);
    } else {
        ideae_core::out::ensure_excluded(root);
    }
    let mut taken = HashSet::new();
    for file in files {
        let read_here;
        let bytes: &[u8] = match &file.source {
            Source::Image(image) => &image.bytes,
            Source::Text(text) => text.as_bytes(),
            Source::File(path) => match read(path) {
                Ok(bytes) => {
                    read_here = bytes;
                    &read_here
                }
                Err(e) => {
                    failed.push(format!("{}: {e}", file.name));
                    continue;
                }
            },
        };
        let name = free_name(&own_name(&file.name), |n| taken.contains(n) || crate::hostfs::stat(&dir.join(n)).is_ok());
        match crate::hostfs::write(&dir.join(&name), bytes) {
            Ok(()) => written.push(format!("{IN}/{name}")),
            Err(e) => failed.push(format!("{}: {e}", file.name)),
        }
        taken.insert(name);
    }
    (written, failed)
}

/// `.ideae/` kept out of git in a repository on another machine, once.
const EXCLUDE_THERE: &str = r##"d=$(git rev-parse --git-common-dir 2>/dev/null) || exit 0
f="$d/info/exclude"
grep -qxE '/?\.ideae/?' "$f" 2>/dev/null && exit 0
mkdir -p "$d/info"
if [ -s "$f" ] && [ -n "$(tail -c1 "$f")" ]; then echo >> "$f"; fi
printf '%s\n' "# ideae: a task's results" '/.ideae/' >> "$f""##;

/// A name of a file in the folder and nowhere else: a ticket's (its tracker's,
/// anyone's who edits it) may hold `/` or `..`.
fn own_name(name: &str) -> String {
    match name.rsplit(['/', '\\']).next().map(str::trim) {
        Some(last) if !last.is_empty() && last != "." && last != ".." => last.to_string(),
        _ => "attached".to_string(),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        return Err("a folder, not a file".into());
    }
    if meta.len() > MOST {
        return Err(format!("over {} MB", MOST >> 20));
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// `name`, or `name-2`, `name-3`… before its extension, the first not taken.
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let path = Path::new(name);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.to_string());
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| format!("{stem}-{n}{ext}")).find(|n| !taken(n)).expect("a free name")
}

/// The prompt with the files written: what was typed, then where they are.
pub fn told(text: &str, paths: &[String]) -> String {
    let text = text.trim();
    if paths.is_empty() {
        return text.to_string();
    }
    let list = paths.join("\n");
    match (text.is_empty(), paths.len()) {
        (true, 1) => format!("Look at the attached file: {list}"),
        (true, _) => format!("Look at the attached files:\n{list}"),
        (false, 1) => format!("{text}\n\nAttached: {list}"),
        (false, _) => format!("{text}\n\nAttached:\n{list}"),
    }
}

/// Files a file manager copied, as text: `file://` links a line each
/// (GNOME's `copy` or `cut` before them).
fn copied_files(text: &str) -> Option<Vec<PathBuf>> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && *l != "copy" && *l != "cut").collect();
    if lines.is_empty() || !lines.iter().all(|l| l.starts_with("file://")) {
        return None;
    }
    lines.into_iter().map(crate::deep_link::file_url_path).collect()
}

/// A dialog's files to attach, until it is sent.
#[derive(Clone, Default)]
pub struct Tray(Rc<RefCell<Attached>>);

impl Tray {
    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn take(&self) -> Attached {
        std::mem::take(&mut self.0.borrow_mut())
    }

    pub fn put(&self, files: Attached) {
        self.0.borrow_mut().extend(files);
    }

    pub fn each<T>(&self, of: impl FnMut(&Attachment) -> T) -> Vec<T> {
        self.0.borrow().iter().map(of).collect()
    }

    /// The pictures of the ticket `key` (by the key the title names, a ticket
    /// moved since answering with another) in the place of any other's.
    pub fn set_ticket(&self, key: &str, pictures: &[Attachment]) {
        let mut files = self.0.borrow_mut();
        files.retain(|a| a.ticket.is_none());
        files.extend(pictures.iter().map(|p| Attachment { ticket: Some(key.to_string()), ..p.clone() }));
    }

    /// Those of a ticket other than `key` gone; whether any was.
    pub fn keep_ticket(&self, key: Option<&str>) -> bool {
        let mut files = self.0.borrow_mut();
        let before = files.len();
        files.retain(|a| a.ticket.is_none() || a.ticket.as_deref() == key);
        files.len() != before
    }

    fn add(&self, paths: &[PathBuf]) {
        let mut files = self.0.borrow_mut();
        for path in paths {
            let known = files.iter().any(|a| matches!(&a.source, Source::File(p) if p == path));
            if let Some(file) = Attachment::file(path.clone()).filter(|_| !known) {
                files.push(file);
            }
        }
    }

    /// An image in the clipboard, or files a file manager copied: attached.
    /// Text is the input's to paste.
    fn paste(&self, cx: &App) -> bool {
        let Some(item) = cx.read_from_clipboard() else { return false };
        let image = item.entries().iter().find_map(|e| match e {
            ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        });
        if let Some(image) = image {
            self.0.borrow_mut().push(Attachment::image(image));
            return true;
        }
        match item.text().as_deref().and_then(copied_files) {
            Some(paths) => {
                self.add(&paths);
                true
            }
            None => false,
        }
    }

    /// Files chosen on disk.
    pub fn choose(&self, window: &mut Window, cx: &mut App) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) });
        let tray = self.clone();
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(paths))) = picked.await else { return };
                tray.add(&paths);
                let _ = cx.update(|window, _| window.refresh());
            })
            .detach();
    }

    /// `form` takes files: an image pasted into any of its inputs, files
    /// dropped on it from a file manager.
    pub fn target(&self, form: Div, cx: &App) -> Div {
        let (pasted, dropped) = (self.clone(), self.clone());
        let over = cx.theme().drop_target;
        form.capture_action(move |_: &gpui_kit::component::input::Paste, window, cx| {
            // A listener of the capture phase lets it go on unless it says not to.
            if pasted.paste(cx) {
                cx.stop_propagation();
                window.refresh();
            }
        })
        .on_drop(move |paths: &ExternalPaths, window, _| {
            dropped.add(paths.paths());
            window.refresh();
        })
        .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(over).rounded_md())
    }

    /// The button that chooses them, small and quiet.
    pub fn button(&self, id: &'static str) -> Button {
        let tray = self.clone();
        Button::new(id)
            .ghost()
            .small()
            .icon(Icon::empty().path("side-icons/paperclip.svg"))
            .tooltip(format!("Attach files: or paste a screenshot ({}), or drop files here", crate::keys::label("Ctrl+V")))
            .on_click(move |_, window, cx| tray.choose(window, cx))
    }

    /// What is attached, a picture as its own small tile, another file by
    /// its name; none: nothing.
    pub fn row(&self, id: &'static str, cx: &App) -> Option<AnyElement> {
        let files = self.0.borrow();
        if files.is_empty() {
            return None;
        }
        let cards = files.iter().enumerate().map(|(n, file)| {
            let tray = self.clone();
            let card = Card::new().id((id, n)).xsmall().tooltip(file.name.clone()).on_remove(move |_, window, _| {
                let mut files = tray.0.borrow_mut();
                if n < files.len() {
                    files.remove(n);
                }
                window.refresh();
            });
            match file.picture() {
                Some(source) => card.axis(Axis::Vertical).media(AttachmentMedia::new().src(source)),
                None => card
                    .media(AttachmentMedia::new().child(crate::file_icons::icon(crate::file_icons::file(&file.name), cx)))
                    .content(AttachmentContent::new().title(AttachmentTitle::new(file.name.clone()))),
            }
        });
        Some(h_flex().flex_wrap().gap_2().pt_1().children(cards).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Attachment, IN, copied_files, free_name, own_name, told, write};
    use gpui_kit::{Image, ImageFormat};
    use std::path::PathBuf;

    #[test]
    fn a_name_taken_gets_a_number_before_its_extension() {
        let taken = ["image.png", "image-2.png", "notes"];
        let free = |n: &str| free_name(n, |c| taken.contains(&c));
        assert_eq!(free("shot.png"), "shot.png");
        assert_eq!(free("image.png"), "image-3.png");
        assert_eq!(free("notes"), "notes-2");
        assert_eq!(free_name("снимок экрана.png", |c| c == "снимок экрана.png"), "снимок экрана-2.png");
    }

    #[test]
    fn a_ticket_s_picture_is_named_by_what_it_is() {
        let gif = Attachment::of_ticket("DEV-5", "picture-2", b"GIF89a".to_vec()).unwrap();
        assert_eq!(gif.name, "picture-2.gif", "no extension: its format's");
        assert_eq!(Attachment::of_ticket("DEV-5", "screen.PNG", b"\x89PNG\r\n".to_vec()).unwrap().name, "screen.PNG");
        assert_eq!(Attachment::of_ticket("DEV-5", "notes.txt", b"\x89PNG\r\n".to_vec()).unwrap().name, "notes.txt.png");
        assert!(Attachment::of_ticket("DEV-5", "page.png", b"<html>".to_vec()).is_none(), "a login page, not a picture");
    }

    /// What keeps `.ideae/` out of git on another machine, run here in a
    /// worktree: into the repository's own exclude, once, after a line with no end.
    #[cfg(unix)]
    #[test]
    fn a_remote_worktree_s_folder_is_kept_out_of_git() {
        let dir = crate::testing::fresh("attach-exclude");
        crate::testing::new_repo(&dir, "echo one > f; git add f; git commit -qm base; printf '*.swp' > .git/info/exclude; git worktree add -q ../t -b t");
        let tree = dir.join("t");
        for _ in 0..2 {
            assert!(std::process::Command::new("sh").args(["-c", super::EXCLUDE_THERE]).current_dir(&tree).status().unwrap().success());
        }
        assert_eq!(std::fs::read_to_string(dir.join("repo/.git/info/exclude")).unwrap(), "*.swp\n# ideae: a task's results\n/.ideae/\n");
        std::fs::create_dir_all(tree.join(IN)).unwrap();
        std::fs::write(tree.join(IN).join("a.png"), "x").unwrap();
        let status = std::process::Command::new("git").args(["status", "--porcelain"]).current_dir(&tree).output().unwrap();
        assert!(status.stdout.is_empty(), "{}", String::from_utf8_lossy(&status.stdout));
    }

    #[test]
    fn a_name_stays_in_the_folder() {
        assert_eq!(own_name("../../../../home/u/.config/autostart/x.desktop.gif"), "x.desktop.gif");
        assert_eq!(own_name("/etc/passwd"), "passwd");
        assert_eq!(own_name("..\\..\\evil.png"), "evil.png");
        assert_eq!(own_name(".."), "attached");
        assert_eq!(own_name("a/"), "attached");
        assert_eq!(own_name("снимок экрана.png"), "снимок экрана.png");
    }

    #[test]
    fn the_prompt_tells_where_they_are() {
        let one = vec![".ideae/in/image.png".to_string()];
        let two = vec![".ideae/in/a.png".to_string(), ".ideae/in/b.log".to_string()];
        assert_eq!(told("Fix it", &[]), "Fix it");
        assert_eq!(told("", &one), "Look at the attached file: .ideae/in/image.png");
        assert_eq!(told("  ", &two), "Look at the attached files:\n.ideae/in/a.png\n.ideae/in/b.log");
        assert_eq!(told("Why does it fail?\n", &one), "Why does it fail?\n\nAttached: .ideae/in/image.png");
        assert_eq!(told("Why?", &two), "Why?\n\nAttached:\n.ideae/in/a.png\n.ideae/in/b.log");
    }

    #[test]
    fn files_a_file_manager_copied_are_files_and_other_text_is_text() {
        assert_eq!(copied_files("copy\nfile:///home/u/%D1%81%D0%BD%D0%B8%D0%BC%D0%BE%D0%BA.png\nfile:///tmp/a.log\n"), Some(vec![PathBuf::from("/home/u/снимок.png"), PathBuf::from("/tmp/a.log")]));
        assert_eq!(copied_files("file:///tmp/a.log"), Some(vec![PathBuf::from("/tmp/a.log")]));
        assert_eq!(copied_files("see file:///tmp/a.log"), None);
        assert_eq!(copied_files("/tmp/a.log"), None);
        assert_eq!(copied_files(""), None);
    }

    #[test]
    fn they_are_written_into_the_folder_out_of_git_a_name_not_written_over() {
        let root = crate::testing::fresh("attach-write");
        let source = root.join("away");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("log.txt"), "boom").unwrap();
        let task = root.join("task");
        std::fs::create_dir_all(task.join(IN)).unwrap();
        std::fs::write(task.join(IN).join("image.png"), "before").unwrap();
        let image = Image { format: ImageFormat::Png, bytes: b"\x89PNG".to_vec(), id: 1 };
        let files = vec![
            Attachment::image(image.clone()),
            Attachment::image(image),
            Attachment::file(source.join("log.txt")).unwrap(),
            Attachment::file(source.clone()).unwrap(),
            Attachment::file(source.join("gone.txt")).unwrap(),
        ];
        let (written, failed) = write(&task, &files);
        assert_eq!(written, [".ideae/in/image-2.png", ".ideae/in/image-3.png", ".ideae/in/log.txt"]);
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert!(failed[0].starts_with("away: a folder"), "{failed:?}");
        assert_eq!(std::fs::read(task.join(IN).join("image.png")).unwrap(), b"before");
        assert_eq!(std::fs::read(task.join(IN).join("image-2.png")).unwrap(), b"\x89PNG");
        assert_eq!(std::fs::read_to_string(task.join(IN).join("log.txt")).unwrap(), "boom");
    }
}
