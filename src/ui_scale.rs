//! The size of the interface (Settings → Interface text): every window drawn larger or smaller as a whole, as a
//! browser zooms a page. The window's platform is wrapped so that each window tells gpui it is `z` times smaller and
//! `z` times denser than it is: gpui lays out fewer logical pixels and draws each with more of the screen's, so
//! text, icons, lines and pictures grow alike and text stays sharp (it is rasterized at the new size). Positions the
//! system gives (the pointer, a drop) are divided by `z` on their way in, those given to it (the input method's
//! place, the window's menu) multiplied on their way out. The window's place and size on the screen do not change.
//! Most of the interface is laid out in pixels, not in rems, so the text's size alone could not carry the rest.

use gpui_kit::*;
use std::cell::Cell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// The interface text's size at 100%: gpui's `text_sm`, what most of the interface is written in.
pub const BASE_TEXT: f32 = 14.;
pub const LEAST_TEXT: f32 = 10.;
pub const MOST_TEXT: f32 = 28.;

static FACTOR: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0
/// The interface text as the system's text is scaled, once read (`read_system_text`): 14 until then and where the
/// system says nothing.
static SYSTEM_TEXT: AtomicU32 = AtomicU32::new(0x4160_0000); // 14.0

/// How many times larger than at 100% the interface is drawn.
pub fn factor() -> f32 {
    f32::from_bits(FACTOR.load(Ordering::Relaxed))
}

/// The factor for an interface text of `size` points.
pub fn factor_for(size: f32) -> f32 {
    size.clamp(LEAST_TEXT, MOST_TEXT) / BASE_TEXT
}

/// The interface text Settings asks for, or the system's text scaled as the system scales it.
pub fn interface_text(settings: &crate::state::Settings) -> f32 {
    settings.interface_text.unwrap_or_else(system_text)
}

/// The interface text the system's own text scale makes of 14 points.
pub fn system_text() -> f32 {
    f32::from_bits(SYSTEM_TEXT.load(Ordering::Relaxed))
}

/// Reads how the system scales its text, off the UI thread, and draws the windows to it where Settings leaves the
/// interface text to the system. GNOME's text scaling factor, Windows' text size; macOS has none of its own.
pub fn read_system_text(cx: &mut App) {
    // Under X11 GNOME puts its text scale in Xft.dpi, which gpui takes for the screen's scale: twice, else.
    if cx.compositor_name() == "X11" || (cfg!(target_os = "linux") && cx.compositor_name() != "Wayland" && std::env::var_os("WAYLAND_DISPLAY").is_none()) {
        return;
    }
    let read = cx.background_spawn(async { system_text_scale() });
    cx.spawn(async move |cx| {
        let Some(scale) = read.await.filter(|scale| scale.is_finite() && *scale > 0. && *scale != 1.) else { return };
        let _ = cx.update(|cx| {
            SYSTEM_TEXT.store((BASE_TEXT * scale).clamp(LEAST_TEXT, MOST_TEXT).to_bits(), Ordering::Relaxed);
            if crate::state::settings().interface_text.is_none() {
                set(system_text(), cx);
            }
        });
    })
    .detach();
}

#[cfg(target_os = "linux")]
fn system_text_scale() -> Option<f32> {
    let out = crate::procs::command("gsettings").args(["get", "org.gnome.desktop.interface", "text-scaling-factor"]).output().ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

#[cfg(windows)]
fn system_text_scale() -> Option<f32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (key, name) = (wide("Software\\Microsoft\\Accessibility"), wide("TextScaleFactor"));
    let (mut percent, mut size) = (0u32, std::mem::size_of::<u32>() as u32);
    // SAFETY: both names end in a nul; the value is a DWORD written into `percent`, `size` its room.
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&raw mut percent).cast(), &mut size)
    };
    (status == 0).then(|| percent as f32 / 100.)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn system_text_scale() -> Option<f32> {
    None
}

/// One step of the interface text: larger, smaller, or back to the system's. A step that reaches or passes the
/// system's size (17.5 at GNOME's 1.25) stops there, and follows the system again.
pub fn step(settings: &mut crate::state::Settings, by: Option<f32>) {
    let system = system_text();
    settings.interface_text = by.and_then(|by| {
        let now = interface_text(settings);
        let next = (now + by).round().clamp(LEAST_TEXT, MOST_TEXT);
        let passes = (now - system) * (next - system) <= 0. && now != system;
        (!passes && !as_system(next)).then_some(next)
    });
}

/// `size` is the system's interface text, as near as a whole point comes to it.
pub fn as_system(size: f32) -> bool {
    (size - system_text()).abs() < 0.5
}

/// Before the first window opens: no window to tell.
pub fn set_at_start(size: f32) {
    store(factor_for(size));
}

/// Here and in the platform's own windows, where the input method is told places the wrapper does not see.
fn store(factor: f32) {
    FACTOR.store(factor.to_bits(), Ordering::Relaxed);
    #[cfg(target_os = "macos")]
    gpui_macos::INTERFACE_SCALE.store(factor.to_bits(), Ordering::Relaxed);
    #[cfg(target_os = "linux")]
    gpui_linux::INTERFACE_SCALE.store(factor.to_bits(), Ordering::Relaxed);
}

/// Draws every window with an interface text of `size` points, from the next frame.
pub fn set(size: f32, cx: &mut App) {
    let factor = factor_for(size);
    if factor == self::factor() {
        return;
    }
    store(factor);
    for window in cx.windows() {
        // As a move to a screen of another density: gpui reads the size and the scale again and draws anew.
        let _ = window.update(cx, |_, window, cx| window.bounds_changed(cx));
    }
}

/// The system's platform, its windows wrapped.
pub struct Scaled(pub Rc<dyn Platform>);

/// From the system's window to gpui's: a length, a place or a size divided by the factor.
trait Scale: Copy {
    fn times(self, by: f32) -> Self;
}

impl Scale for Pixels {
    fn times(self, by: f32) -> Self {
        px(f32::from(self) * by)
    }
}

impl Scale for Point<Pixels> {
    fn times(self, by: f32) -> Self {
        point(self.x.times(by), self.y.times(by))
    }
}

impl Scale for Size<Pixels> {
    fn times(self, by: f32) -> Self {
        size(self.width.times(by), self.height.times(by))
    }
}

impl Scale for Bounds<Pixels> {
    fn times(self, by: f32) -> Self {
        Bounds { origin: self.origin.times(by), size: self.size.times(by) }
    }
}

fn smaller<T: Scale>(value: T) -> T {
    let z = factor();
    if z == 1. { value } else { value.times(1. / z) }
}

fn larger<T: Scale>(value: T) -> T {
    let z = factor();
    if z == 1. { value } else { value.times(z) }
}

/// An event as the window's content sees it: its positions in the smaller window.
pub(crate) fn scaled_input(input: PlatformInput) -> PlatformInput {
    if factor() == 1. {
        return input;
    }
    use PlatformInput as I;
    match input {
        I::MouseDown(mut e) => {
            e.position = smaller(e.position);
            I::MouseDown(e)
        }
        I::MouseUp(mut e) => {
            e.position = smaller(e.position);
            I::MouseUp(e)
        }
        I::MousePressure(mut e) => {
            e.position = smaller(e.position);
            I::MousePressure(e)
        }
        I::MouseMove(mut e) => {
            e.position = smaller(e.position);
            I::MouseMove(e)
        }
        I::MouseExited(mut e) => {
            e.position = smaller(e.position);
            I::MouseExited(e)
        }
        I::Scroll(mut e) => {
            e.position = smaller(e.position);
            if let ScrollDelta::Pixels(delta) = e.delta {
                e.delta = ScrollDelta::Pixels(smaller(delta));
            }
            I::Scroll(e)
        }
        I::Pinch(mut e) => {
            e.position = smaller(e.position);
            I::Pinch(e)
        }
        I::LongPress(mut e) => {
            (e.start_position, e.position) = (smaller(e.start_position), smaller(e.position));
            I::LongPress(e)
        }
        I::TouchDrag(mut e) => {
            (e.start_position, e.position) = (smaller(e.start_position), smaller(e.position));
            I::TouchDrag(e)
        }
        I::BackGesture(mut e) => {
            e.start_position = smaller(e.start_position);
            I::BackGesture(e)
        }
        I::FileDrop(e) => I::FileDrop(match e {
            FileDropEvent::Entered { position, paths } => FileDropEvent::Entered { position: smaller(position), paths },
            FileDropEvent::Pending { position } => FileDropEvent::Pending { position: smaller(position) },
            FileDropEvent::Submit { position } => FileDropEvent::Submit { position: smaller(position) },
            other => other,
        }),
        I::Touch(mut e) => {
            e.position = smaller(e.position);
            e.predicted_position = e.predicted_position.map(smaller);
            I::Touch(e)
        }
        other @ (I::KeyDown(_) | I::KeyUp(_) | I::ModifiersChanged(_)) => other,
    }
}

impl Platform for Scaled {
    fn platform_info(&self) -> PlatformInfo {
        self.0.platform_info()
    }
    fn background_executor(&self) -> BackgroundExecutor {
        self.0.background_executor()
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.0.foreground_executor()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.0.text_system()
    }
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        self.0.run(on_finish_launching)
    }
    fn quit(&self) {
        self.0.quit()
    }
    fn set_initial_windowing(&self, request: WindowingRequest) {
        self.0.set_initial_windowing(request)
    }
    fn request_windowing(&self, request: WindowingRequest) -> Task<anyhow::Result<()>> {
        self.0.request_windowing(request)
    }
    fn restart(&self, binary_path: Option<PathBuf>, arguments: Vec<OsString>) {
        self.0.restart(binary_path, arguments)
    }
    fn activate(&self, ignoring_other_apps: bool) {
        self.0.activate(ignoring_other_apps)
    }
    fn set_activation_policy(&self, policy: ActivationPolicy) {
        self.0.set_activation_policy(policy)
    }
    fn hide(&self) {
        self.0.hide()
    }
    fn hide_other_apps(&self) {
        self.0.hide_other_apps()
    }
    fn unhide_other_apps(&self) {
        self.0.unhide_other_apps()
    }
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        self.0.displays()
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.0.primary_display()
    }
    fn on_displays_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.on_displays_changed(callback)
    }
    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.0.active_window()
    }
    fn window_stack(&self) -> Option<Vec<AnyWindowHandle>> {
        self.0.window_stack()
    }
    fn is_screen_capture_supported(&self) -> bool {
        self.0.is_screen_capture_supported()
    }
    fn screen_capture_sources(&self) -> futures::channel::oneshot::Receiver<anyhow::Result<Vec<Rc<dyn ScreenCaptureSource>>>> {
        self.0.screen_capture_sources()
    }
    fn open_window(&self, handle: AnyWindowHandle, options: WindowParams) -> anyhow::Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(ScaledWindow { window: self.0.open_window(handle, options)?, a11y_root: Cell::new(None) }))
    }
    fn window_appearance(&self) -> WindowAppearance {
        self.0.window_appearance()
    }
    fn set_window_appearance(&self, appearance: Option<WindowAppearance>) {
        self.0.set_window_appearance(appearance)
    }
    fn button_layout(&self) -> Option<WindowButtonLayout> {
        self.0.button_layout()
    }
    fn open_url(&self, url: &str) {
        self.0.open_url(url)
    }
    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        self.0.on_open_urls(callback)
    }
    fn register_url_scheme(&self, url: &str) -> Task<anyhow::Result<()>> {
        self.0.register_url_scheme(url)
    }
    fn prompt_for_paths(&self, options: PathPromptOptions) -> futures::channel::oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>> {
        self.0.prompt_for_paths(options)
    }
    fn prompt_for_new_path(&self, directory: &Path, suggested_name: Option<&str>) -> futures::channel::oneshot::Receiver<anyhow::Result<Option<PathBuf>>> {
        self.0.prompt_for_new_path(directory, suggested_name)
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        self.0.can_select_mixed_files_and_dirs()
    }
    fn reveal_path(&self, path: &Path) {
        self.0.reveal_path(path)
    }
    fn open_with_system(&self, path: &Path) {
        self.0.open_with_system(path)
    }
    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.on_quit(callback)
    }
    fn on_reopen(&self, callback: Box<dyn FnMut()>) {
        self.0.on_reopen(callback)
    }
    fn on_system_sleep(&self, callback: Box<dyn FnMut()>) {
        self.0.on_system_sleep(callback)
    }
    fn on_system_wake(&self, callback: Box<dyn FnMut()>) {
        self.0.on_system_wake(callback)
    }
    fn on_app_lifecycle(&self, callback: Box<dyn FnMut(AppLifecyclePhase)>) {
        self.0.on_app_lifecycle(callback)
    }
    fn on_memory_warning(&self, callback: Box<dyn FnMut()>) {
        self.0.on_memory_warning(callback)
    }
    fn gestures(&self) -> Option<Rc<dyn PlatformGestures>> {
        self.0.gestures()
    }
    fn set_menus(&self, menus: Vec<Menu>, keymap: &Keymap) {
        self.0.set_menus(menus, keymap)
    }
    fn get_menus(&self) -> Option<Vec<OwnedMenu>> {
        self.0.get_menus()
    }
    fn set_dock_menu(&self, menu: Vec<MenuItem>, keymap: &Keymap) {
        self.0.set_dock_menu(menu, keymap)
    }
    fn perform_dock_menu_action(&self, action: usize) {
        self.0.perform_dock_menu_action(action)
    }
    fn add_recent_document(&self, path: &Path) {
        self.0.add_recent_document(path)
    }
    fn update_jump_list(&self, menus: Vec<MenuItem>, entries: Vec<smallvec::SmallVec<[PathBuf; 2]>>) -> Task<Vec<smallvec::SmallVec<[PathBuf; 2]>>> {
        self.0.update_jump_list(menus, entries)
    }
    fn on_app_menu_action(&self, callback: Box<dyn FnMut(&dyn Action)>) {
        self.0.on_app_menu_action(callback)
    }
    fn on_will_open_app_menu(&self, callback: Box<dyn FnMut()>) {
        self.0.on_will_open_app_menu(callback)
    }
    fn on_validate_app_menu_command(&self, callback: Box<dyn FnMut(&dyn Action) -> bool>) {
        self.0.on_validate_app_menu_command(callback)
    }
    fn thermal_state(&self) -> ThermalState {
        self.0.thermal_state()
    }
    fn on_thermal_state_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_thermal_state_change(callback)
    }
    fn prevent_idle_sleep(&self, reason: &str) -> Task<anyhow::Result<ActivityGuard>> {
        self.0.prevent_idle_sleep(reason)
    }
    fn set_app_identity(&self, identifier: &str, name: &str) {
        self.0.set_app_identity(identifier, name)
    }
    fn show_system_notification(&self, notification: SystemNotification) {
        self.0.show_system_notification(notification)
    }
    fn dismiss_system_notification(&self, tag: &str) {
        self.0.dismiss_system_notification(tag)
    }
    fn on_system_notification_response(&self, callback: Box<dyn FnMut(SystemNotificationResponse)>) {
        self.0.on_system_notification_response(callback)
    }
    fn compositor_name(&self) -> &'static str {
        self.0.compositor_name()
    }
    fn graphical_environment(&self) -> Option<GraphicalEnvironment> {
        self.0.graphical_environment()
    }
    fn app_path(&self) -> anyhow::Result<PathBuf> {
        self.0.app_path()
    }
    fn path_for_auxiliary_executable(&self, name: &str) -> anyhow::Result<PathBuf> {
        self.0.path_for_auxiliary_executable(name)
    }
    fn set_cursor_style(&self, style: CursorStyle) {
        self.0.set_cursor_style(style)
    }
    fn hide_cursor_until_mouse_moves(&self) {
        self.0.hide_cursor_until_mouse_moves()
    }
    fn is_cursor_visible(&self) -> bool {
        self.0.is_cursor_visible()
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        self.0.should_auto_hide_scrollbars()
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.0.read_from_clipboard()
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        self.0.write_to_clipboard(item)
    }
    fn read_from_clipboard_async(&self) -> Task<Result<Option<ClipboardItem>, ClipboardReadError>> {
        self.0.read_from_clipboard_async()
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        self.0.read_from_primary()
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, item: ClipboardItem) {
        self.0.write_to_primary(item)
    }
    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        self.0.read_from_find_pasteboard()
    }
    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, item: ClipboardItem) {
        self.0.write_to_find_pasteboard(item)
    }
    fn write_credentials(&self, url: &str, username: &str, password: &[u8]) -> Task<anyhow::Result<()>> {
        self.0.write_credentials(url, username, password)
    }
    #[cfg(target_os = "macos")]
    fn write_credentials_if_not_exists(&self, url: &str, username: &str, password: &[u8]) -> Task<anyhow::Result<bool>> {
        self.0.write_credentials_if_not_exists(url, username, password)
    }
    fn read_credentials(&self, url: &str) -> Task<anyhow::Result<Option<(String, Vec<u8>)>>> {
        self.0.read_credentials(url)
    }
    fn delete_credentials(&self, url: &str) -> Task<anyhow::Result<()>> {
        self.0.delete_credentials(url)
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        self.0.keyboard_layout()
    }
    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        self.0.keyboard_mapper()
    }
    fn on_keyboard_layout_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_keyboard_layout_change(callback)
    }
}

/// A window of the system's, as gpui is to see it: smaller by the factor and denser by as much.
struct ScaledWindow {
    window: Box<dyn PlatformWindow>,
    /// The root of what it tells a screen reader, once told.
    a11y_root: Cell<Option<accesskit::NodeId>>,
}

impl raw_window_handle::HasWindowHandle for ScaledWindow {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        self.window.window_handle()
    }
}

impl raw_window_handle::HasDisplayHandle for ScaledWindow {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        self.window.display_handle()
    }
}

impl PlatformWindow for ScaledWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.window.bounds()
    }
    fn is_maximized(&self) -> bool {
        self.window.is_maximized()
    }
    fn window_bounds(&self) -> WindowBounds {
        self.window.window_bounds()
    }
    fn content_size(&self) -> Size<Pixels> {
        smaller(self.window.content_size())
    }
    fn visual_viewport_bounds(&self) -> Bounds<Pixels> {
        smaller(self.window.visual_viewport_bounds())
    }
    fn on_visual_viewport_changed(&self, callback: Box<dyn FnMut()>) {
        self.window.on_visual_viewport_changed(callback)
    }
    fn prepare_frame(&self) -> bool {
        self.window.prepare_frame()
    }
    fn resize(&mut self, size: Size<Pixels>) {
        self.window.resize(larger(size))
    }
    fn scale_factor(&self) -> f32 {
        self.window.scale_factor() * factor()
    }
    fn appearance(&self) -> WindowAppearance {
        self.window.appearance()
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.window.display()
    }
    fn mouse_position(&self) -> Point<Pixels> {
        smaller(self.window.mouse_position())
    }
    fn modifiers(&self) -> Modifiers {
        self.window.modifiers()
    }
    fn capslock(&self) -> Capslock {
        self.window.capslock()
    }
    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.window.set_input_handler(input_handler)
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.window.take_input_handler()
    }
    fn set_text_input_configuration(&mut self, configuration: TextInputConfiguration) {
        self.window.set_text_input_configuration(configuration)
    }
    fn prompt(&self, level: PromptLevel, msg: &str, detail: Option<&str>, answers: &[PromptButton]) -> Option<futures::channel::oneshot::Receiver<usize>> {
        self.window.prompt(level, msg, detail, answers)
    }
    fn activate(&self) {
        self.window.activate()
    }
    fn request_attention(&self) {
        self.window.request_attention()
    }
    fn is_active(&self) -> bool {
        self.window.is_active()
    }
    fn visibility(&self) -> WindowVisibility {
        self.window.visibility()
    }
    fn is_hovered(&self) -> bool {
        self.window.is_hovered()
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.window.background_appearance()
    }
    fn set_title(&mut self, title: &str) {
        self.window.set_title(title)
    }
    fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        self.window.set_background_appearance(background_appearance)
    }
    fn minimize(&self) {
        self.window.minimize()
    }
    fn zoom(&self) {
        self.window.zoom()
    }
    fn toggle_fullscreen(&self) {
        self.window.toggle_fullscreen()
    }
    fn is_fullscreen(&self) -> bool {
        self.window.is_fullscreen()
    }
    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        self.window.frame_waker()
    }
    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.window.on_request_frame(callback)
    }
    fn on_input(&self, mut callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.window.on_input(Box::new(move |input| callback(scaled_input(input))))
    }
    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.window.on_active_status_change(callback)
    }
    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.window.on_visibility_change(callback)
    }
    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.window.on_hover_status_change(callback)
    }
    fn on_resize(&self, mut callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.window.on_resize(Box::new(move |size, scale| callback(smaller(size), scale * factor())))
    }
    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.window.on_moved(callback)
    }
    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.window.on_display_changed(callback)
    }
    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.window.on_should_close(callback)
    }
    fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
        self.window.on_hit_test_window_control(callback)
    }
    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.window.on_close(callback)
    }
    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.window.on_appearance_changed(callback)
    }
    fn on_button_layout_changed(&self, callback: Box<dyn FnMut()>) {
        self.window.on_button_layout_changed(callback)
    }
    fn draw(&self, scene: &Scene) {
        self.window.draw(scene)
    }
    fn draw_composed(&self, scene: ComposedScene<'_>) {
        self.window.draw_composed(scene)
    }
    fn enable_window_composition(&self) -> anyhow::Result<()> {
        self.window.enable_window_composition()
    }
    fn create_native_surface(&self) -> anyhow::Result<Rc<dyn PlatformSurfaceAttachment>> {
        self.window.create_native_surface()
    }
    fn set_composition_order(&self, fast_surfaces: &[PlatformCompositionSurface]) -> anyhow::Result<()> {
        self.window.set_composition_order(fast_surfaces)
    }
    fn schedule_frame(&self) {
        self.window.schedule_frame()
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.window.sprite_atlas()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        self.window.is_subpixel_rendering_supported()
    }
    fn get_title(&self) -> String {
        self.window.get_title()
    }
    fn tabbed_windows(&self) -> Option<Vec<SystemWindowTab>> {
        self.window.tabbed_windows()
    }
    fn tab_bar_visible(&self) -> bool {
        self.window.tab_bar_visible()
    }
    fn set_edited(&mut self, edited: bool) {
        self.window.set_edited(edited)
    }
    fn set_document_path(&self, path: Option<&Path>) {
        self.window.set_document_path(path)
    }
    fn toggle_simple_fullscreen(&self) {
        self.window.toggle_simple_fullscreen()
    }
    fn is_simple_fullscreen(&self) -> bool {
        self.window.is_simple_fullscreen()
    }
    #[cfg(target_os = "macos")]
    fn set_traffic_light_position(&self, position: Point<Pixels>) {
        self.window.set_traffic_light_position(larger(position))
    }
    fn show_character_palette(&self) {
        self.window.show_character_palette()
    }
    fn titlebar_double_click(&self, is_resizable: bool, is_minimizable: bool) {
        self.window.titlebar_double_click(is_resizable, is_minimizable)
    }
    fn on_move_tab_to_new_window(&self, callback: Box<dyn FnMut()>) {
        self.window.on_move_tab_to_new_window(callback)
    }
    fn on_merge_all_windows(&self, callback: Box<dyn FnMut()>) {
        self.window.on_merge_all_windows(callback)
    }
    fn on_select_previous_tab(&self, callback: Box<dyn FnMut()>) {
        self.window.on_select_previous_tab(callback)
    }
    fn on_select_next_tab(&self, callback: Box<dyn FnMut()>) {
        self.window.on_select_next_tab(callback)
    }
    fn on_toggle_tab_bar(&self, callback: Box<dyn FnMut()>) {
        self.window.on_toggle_tab_bar(callback)
    }
    fn merge_all_windows(&self) {
        self.window.merge_all_windows()
    }
    fn move_tab_to_new_window(&self) {
        self.window.move_tab_to_new_window()
    }
    fn toggle_window_tab_overview(&self) {
        self.window.toggle_window_tab_overview()
    }
    fn set_tabbing_identifier(&self, identifier: Option<String>) {
        self.window.set_tabbing_identifier(identifier)
    }
    fn native_window_state(&self) -> Option<Vec<u8>> {
        self.window.native_window_state()
    }
    fn restore_native_window_state(&self, state: &[u8]) {
        self.window.restore_native_window_state(state)
    }
    #[cfg(target_os = "windows")]
    fn get_raw_handle(&self) -> windows::Win32::Foundation::HWND {
        self.window.get_raw_handle()
    }
    fn inner_window_bounds(&self) -> WindowBounds {
        self.window.inner_window_bounds()
    }
    fn request_decorations(&self, decorations: WindowDecorations) {
        self.window.request_decorations(decorations)
    }
    fn show_window_menu(&self, position: Point<Pixels>) {
        self.window.show_window_menu(larger(position))
    }
    fn start_window_move(&self) {
        self.window.start_window_move()
    }
    fn can_start_external_drag(&self) -> bool {
        self.window.can_start_external_drag()
    }
    fn start_external_drag(&self, payload: &ExternalDragPayload) -> bool {
        self.window.start_external_drag(payload)
    }
    fn start_window_resize(&self, edge: ResizeEdge) {
        self.window.start_window_resize(edge)
    }
    fn set_exclusive_zone(&self, zone: Pixels) {
        self.window.set_exclusive_zone(larger(zone))
    }
    fn set_input_region(&self, region: Option<&[Bounds<Pixels>]>) {
        let region: Option<Vec<Bounds<Pixels>>> = region.map(|r| r.iter().copied().map(larger).collect());
        self.window.set_input_region(region.as_deref())
    }
    fn window_decorations(&self) -> Decorations {
        self.window.window_decorations()
    }
    fn set_app_id(&mut self, app_id: &str) {
        self.window.set_app_id(app_id)
    }
    fn map_window(&mut self) -> anyhow::Result<()> {
        self.window.map_window()
    }
    fn window_controls(&self) -> WindowControls {
        self.window.window_controls()
    }
    fn set_client_inset(&self, inset: Pixels) {
        self.window.set_client_inset(larger(inset))
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.window.gpu_specs()
    }
    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        self.window.update_ime_position(larger(bounds))
    }
    // A phone's safe area and keyboard: none on a desktop.
    fn insets(&self) -> WindowInsets {
        self.window.insets()
    }
    fn on_insets_changed(&self, callback: Box<dyn FnMut(WindowInsets)>) {
        self.window.on_insets_changed(callback)
    }
    fn set_back_handler(&self, callback: Box<dyn FnMut()>) {
        self.window.set_back_handler(callback)
    }
    fn set_back_enabled(&self, enabled: bool) {
        self.window.set_back_enabled(enabled)
    }
    fn show_soft_keyboard(&self) {
        self.window.show_soft_keyboard()
    }
    fn hide_soft_keyboard(&self) {
        self.window.hide_soft_keyboard()
    }
    fn text_input_state_changed(&self, change: TextInputStateChange) {
        self.window.text_input_state_changed(change)
    }
    fn play_system_bell(&self) {
        self.window.play_system_bell()
    }
    fn a11y_init(&self, callbacks: A11yCallbacks) {
        self.window.a11y_init(callbacks)
    }
    fn a11y_tree_update(&self, tree_update: accesskit::TreeUpdate) {
        self.window.a11y_tree_update(scaled_tree(tree_update, &self.a11y_root))
    }
    fn a11y_update_window_bounds(&self) {
        self.window.a11y_update_window_bounds()
    }
}

/// What a screen reader is told of the window, its places in the window as it is on the screen: its root drawn
/// larger by the factor, which every node under it follows.
fn scaled_tree(mut update: accesskit::TreeUpdate, root: &Cell<Option<accesskit::NodeId>>) -> accesskit::TreeUpdate {
    if let Some(tree) = &update.tree {
        root.set(Some(tree.root));
    }
    let z = factor() as f64;
    if z == 1. {
        return update;
    }
    let root = root.get();
    for (id, node) in &mut update.nodes {
        if Some(*id) == root {
            let transform = node.transform().copied().unwrap_or_default();
            node.set_transform(accesskit::Affine::scale(z) * transform);
        }
    }
    update
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 150% a click at 300×150 of the system's window lands at 200×100 of gpui's, a scroll of 30 pixels is one of
    /// 20, keys pass as they are; what goes out to the system is as much larger. Back at 100% nothing is touched.
    #[::core::prelude::v1::test]
    fn the_window_s_positions_follow_the_interface_text() {
        set_at_start(21.);
        assert_eq!(factor(), 1.5);
        let click = PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(300.), px(150.)),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        });
        let PlatformInput::MouseDown(click) = scaled_input(click) else { panic!() };
        assert_eq!(click.position, point(px(200.), px(100.)));
        let scroll = PlatformInput::Scroll(ScrollEvent {
            position: point(px(30.), px(30.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(30.))),
            ..Default::default()
        });
        let PlatformInput::Scroll(scroll) = scaled_input(scroll) else { panic!() };
        assert_eq!(scroll.position, point(px(20.), px(20.)));
        assert!(matches!(scroll.delta, ScrollDelta::Pixels(delta) if delta == point(px(0.), px(20.))));
        let drop = scaled_input(PlatformInput::FileDrop(FileDropEvent::Pending { position: point(px(60.), px(90.)) }));
        assert!(matches!(drop, PlatformInput::FileDrop(FileDropEvent::Pending { position }) if position == point(px(40.), px(60.))));
        assert_eq!(larger(Bounds { origin: point(px(10.), px(20.)), size: size(px(4.), px(8.)) }), Bounds { origin: point(px(15.), px(30.)), size: size(px(6.), px(12.)) });
        assert_eq!(factor_for(100.), MOST_TEXT / BASE_TEXT, "as large as it goes");

        let mut settings = crate::state::Settings::default();
        step(&mut settings, Some(1.));
        assert_eq!(settings.interface_text, Some(15.), "a point larger than the system's");
        step(&mut settings, Some(-1.));
        assert_eq!(settings.interface_text, None, "back at the system's, it follows the system again");
        settings.interface_text = Some(MOST_TEXT);
        step(&mut settings, Some(1.));
        assert_eq!(settings.interface_text, Some(MOST_TEXT), "no larger than the most");
        step(&mut settings, None);
        assert_eq!(settings.interface_text, None);
        // GNOME's 1.25: 17.5 points, which whole steps never land on.
        SYSTEM_TEXT.store(17.5f32.to_bits(), Ordering::Relaxed);
        step(&mut settings, Some(1.));
        assert_eq!(settings.interface_text, Some(19.));
        step(&mut settings, Some(-1.));
        assert_eq!(settings.interface_text, Some(18.));
        step(&mut settings, Some(-1.));
        assert_eq!(settings.interface_text, None, "a step past the system's size stops at it");
        SYSTEM_TEXT.store(BASE_TEXT.to_bits(), Ordering::Relaxed);

        set_at_start(BASE_TEXT);
        let click = PlatformInput::MouseMove(MouseMoveEvent { position: point(px(300.), px(150.)), pressed_button: None, modifiers: Modifiers::default() });
        let PlatformInput::MouseMove(click) = scaled_input(click) else { panic!() };
        assert_eq!(click.position, point(px(300.), px(150.)));
    }
}
