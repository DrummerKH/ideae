//! What you send a chat's agent: the prompt with what is attached to it, one
//! that waits its turn, one asked again, and the draft kept through a restart.

use super::*;

use crate::acp::thread::Prompt;
use crate::acp::wire::Image as Sent;
use crate::attach::{Attached, Attachment, Source};
use base64::Engine as _;

const BASE64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// What is written and not sent, as it is kept on disk.
#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq)]
#[serde(default)]
pub(super) struct Draft {
    text: String,
    attached: Vec<DraftFile>,
}

#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq)]
#[serde(default)]
struct DraftFile {
    name: String,
    mime: String,
    data: String,
    path: Option<PathBuf>,
}

/// The pictures agents take in a prompt; others go as files.
fn sendable(format: ImageFormat) -> Option<&'static str> {
    Some(match format {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Webp => "image/webp",
        ImageFormat::Gif => "image/gif",
        _ => return None,
    })
}

/// What is attached, parted: pictures for the prompt itself (`images`: its
/// agent takes them) and what it is to read from files. Not for the UI thread.
fn parted(files: Attached, images: bool) -> (Vec<Sent>, Attached) {
    let (mut sent, mut rest) = (Vec::new(), Vec::new());
    for file in files {
        let picture = match &file.source {
            _ if !images => None,
            Source::Image(image) => sendable(image.format).map(|mime| (mime, BASE64.encode(&image.bytes))),
            Source::File(path) if file.is_picture() => {
                std::fs::read(path).ok().and_then(|bytes| Some((sendable(crate::attach::picture_format(&bytes)?)?, BASE64.encode(&bytes))))
            }
            _ => None,
        };
        match picture {
            Some((mime, data)) => sent.push(Sent { mime: mime.into(), data, path: None }),
            None => rest.push(file),
        }
    }
    (sent, rest)
}

impl ChatView {
    /// What is written, sent: to the agent, to wait its turn when it works,
    /// or to one started again for it when it has ended.
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim_end().to_string();
        if text.trim().is_empty() && self.tray.is_empty() {
            return;
        }
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        let attached = self.tray.take();
        self.keep_draft(cx);
        cx.emit(ChatEvent::Typed(text.clone()));
        let files = self.mentioned(&text, cx);
        if attached.is_empty() {
            return self.dispatch(ToHost::Prompt { text, files, images: Vec::new() }, cx);
        }
        let (root, takes) = (self.spec.cwd.clone(), self.thread.images);
        cx.spawn_in(window, async move |this, cx| {
            let (images, paths, failed) = cx
                .background_spawn(async move {
                    let (images, rest) = parted(attached, takes);
                    let (paths, failed) = if rest.is_empty() { Default::default() } else { crate::attach::write(&root, &rest) };
                    (images, paths, failed)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !failed.is_empty() {
                    window.push_notification(Notification::error(failed.join("\n")).title("Not attached"), cx);
                }
                let text = crate::attach::told(&text, &paths);
                if !text.is_empty() || !images.is_empty() {
                    this.dispatch(ToHost::Prompt { text, files, images }, cx);
                }
            });
        })
        .detach();
    }

    /// To the host, one started again first when it has ended; the
    /// conversation shown from its end, where the answer comes.
    pub(super) fn dispatch(&mut self, msg: ToHost, cx: &mut Context<Self>) {
        self.wake(cx);
        if !self.thread.status.live() {
            self.restart(cx);
        }
        self.send(msg);
        self.to_end(cx);
    }

    /// The last prompt, when its turn failed and nothing came after it.
    pub(super) fn to_retry(&self) -> Option<usize> {
        if matches!(self.thread.status, Status::Working | Status::Asking | Status::Starting | Status::SignIn) {
            return None;
        }
        let (&ix, turn) = self.thread.turns.last_key_value()?;
        (turn.failed && self.prompts.last().is_some_and(|(last, _)| *last == ix)).then_some(ix)
    }

    /// Prompt `ix` sent once more, with what went with it.
    pub(super) fn again(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(Entry::User { text }) = self.thread.entries.get(ix) else { return };
        let turn = self.thread.turns.get(&ix).cloned().unwrap_or_default();
        let msg = ToHost::Prompt { text: text.clone(), files: turn.files, images: turn.images.iter().map(Sent::kept).collect() };
        self.dispatch(msg, cx);
    }

    /// Prompt back into the input to be changed, its pictures with it. What
    /// is being written there stays, before it.
    pub(super) fn take_up(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        self.put(prompt.text, false, window, cx);
        if prompt.images.is_empty() {
            return;
        }
        let root = self.spec.cwd.clone();
        cx.spawn(async move |this, cx| {
            let attached: Attached = cx
                .background_spawn(async move {
                    prompt.images.iter().filter_map(|p| Attachment::of_bytes(crate::hostfs::read(&crate::hostfs::rekey(&root, PathBuf::from(&p.path))).ok()?)).collect()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.tray.put(attached);
                this.keep_draft(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------- the queue

    /// The prompts waiting their turn, over the input: each sent now, taken
    /// back to change, or dropped.
    pub(super) fn render_queued(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.thread.queued.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (muted, held) = (theme.muted_foreground, self.thread.held);
        let working = matches!(self.thread.status, Status::Working | Status::Asking);
        let n = self.thread.queued.len();
        let going = self.thread.going;
        let said = match going {
            _ if !held => "Sent when the agent is done".to_string(),
            0 => "Not sent: waiting for you".to_string(),
            _ if going >= n => "Sent when the agent is ready".to_string(),
            1 => "The first is sent when the agent is ready, the rest wait for you".to_string(),
            _ => format!("The first {going} are sent when the agent is ready, the rest wait for you"),
        };
        let head = h_flex()
            .gap_2()
            .child(div().flex_1().text_color(if held { theme.warning } else { muted }).child(said))
            .when(held && n > 1 && !working, |d| {
                d.child(Button::new("chat-queue-go").xsmall().ghost().label("Send all").tooltip("One by one, each when the one before is done").on_click(cx.listener(|this, _, _, cx| this.dispatch(ToHost::Unhold, cx))))
            })
            .when(n > 1, |d| d.child(Button::new("chat-queue-drop").xsmall().ghost().label("Drop all").on_click(cx.listener(|this, _, _, _| this.send(ToHost::Unqueue)))));
        let rows = self.thread.queued.iter().enumerate().map(|(at, prompt)| {
            let first = ideae_core::text::ellipsized(prompt.text.trim().lines().next().unwrap_or_default(), 200).into_owned();
            let pictures = match prompt.images.len() {
                0 => None,
                1 => Some("1 image".to_string()),
                n => Some(format!("{n} images")),
            };
            let whole = SharedString::from(prompt.text.clone());
            h_flex()
                .id(("chat-queued", at))
                .gap_2()
                .child(div().id(("chat-queued-text", at)).flex_1().min_w_0().truncate().child(first).tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)))
                .children(pictures.map(|p| div().flex_none().text_color(muted).child(p)))
                .child(
                    Button::new(("chat-queued-now", at))
                        .xsmall()
                        .ghost()
                        .label(if working { "Send now" } else { "Send" })
                        .when(working, |b| b.tooltip("Stops the turn at work, then sends this"))
                        .on_click(cx.listener(move |this, _, _, cx| this.dispatch(ToHost::SendNow { at }, cx))),
                )
                .child(Button::new(("chat-queued-change", at)).xsmall().ghost().label("Change").tooltip("Back into the input").on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(prompt) = this.thread.queued.get(at).cloned() {
                        this.send(ToHost::Take { at });
                        this.take_up(prompt, window, cx);
                    }
                })))
                .child(Button::new(("chat-queued-drop", at)).xsmall().ghost().label("✕").tooltip("Drop it").on_click(cx.listener(move |this, _, _, _| this.send(ToHost::Take { at }))))
        });
        Some(
            v_flex()
                .flex_none()
                .py_1()
                .text_xs()
                .border_t_1()
                .border_color(theme.border)
                .child(column(head))
                .child(div().id("chat-queue").w_full().max_h(px(150.)).overflow_y_scroll().child(column(v_flex().children(rows))))
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------- the draft

    /// Beside the app's state on this machine, a remote task's too.
    fn draft_file(&self) -> Option<PathBuf> {
        if cfg!(test) && self.link.is_none() {
            return None;
        }
        crate::acp::draft_of(self.spec.journal.as_deref()?)
    }

    fn draft(&self, cx: &App) -> Draft {
        let attached = self.tray.each(|a| match &a.source {
            Source::Image(image) => Some(DraftFile { name: a.name.clone(), mime: image.format.mime_type().into(), data: BASE64.encode(&image.bytes), path: None }),
            Source::File(path) => Some(DraftFile { name: a.name.clone(), path: Some(path.clone()), ..Default::default() }),
            Source::Text(_) => None,
        });
        Draft { text: self.input.read(cx).value().to_string(), attached: attached.into_iter().flatten().collect() }
    }

    /// What is written now, to disk in the background: at a pause in typing.
    pub(super) fn keep_draft(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.draft_file().filter(|_| self.draft_read) else { return };
        self.draft_saving = true;
        self._drafting = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAFT_PAUSE).await;
            let Ok(draft) = this.update(cx, |this, cx| {
                this.draft_saving = false;
                this.draft(cx)
            }) else {
                return;
            };
            // Not dropped with this task: a write begun is finished.
            cx.background_spawn(async move { write_draft(&file, &draft) }).detach();
        });
    }

    /// The same at once, before the view goes: what the pause had not come for.
    pub(super) fn keep_draft_now(&mut self, cx: &App) {
        if std::mem::take(&mut self.draft_saving) {
            self._drafting = Task::ready(());
            if let Some(file) = self.draft_file() {
                write_draft(&file, &self.draft(cx));
            }
        }
    }

    /// What was written in a run before, back in the input; not over what
    /// was put there meanwhile.
    pub(super) fn read_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.draft_file() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let (text, attached) = cx
                .background_spawn(async move {
                    let draft: Draft = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
                    let attached: Attached = draft
                        .attached
                        .into_iter()
                        .filter_map(|f| match f.path {
                            Some(path) => path.exists().then(|| Attachment::file(path)).flatten(),
                            None => Attachment::of_bytes(BASE64.decode(&f.data).ok()?),
                        })
                        .collect();
                    (draft.text, attached)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.draft_read = true;
                if !text.is_empty() && this.input.read(cx).text().len() == 0 {
                    this.input.update(cx, |i, cx| i.set_value(text, window, cx));
                }
                this.tray.put(attached);
                cx.notify();
            });
        })
        .detach();
    }
}

fn write_draft(file: &std::path::Path, draft: &Draft) {
    // One write after another, the last one last.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if *draft == Draft::default() {
        let _ = std::fs::remove_file(file);
        return;
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(bytes) = serde_json::to_vec(draft) {
        let _ = ideae_core::fsx::write_atomic_as(file, &bytes, ideae_core::fsx::Mode::Private);
    }
}
