// Modified by Longbridge for gpui-fast.
#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod fast;

// ideae patch: the app's interface scale (ideae's src/ui_scale.rs), which wraps this platform: its windows tell gpui
// they are smaller by it. What gpui gives the input method in its own places is turned into the screen's here, where
// the wrapper does not reach.
pub static INTERFACE_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

pub(crate) fn interface_scale() -> f32 {
    f32::from_bits(INTERFACE_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}
mod linux;

pub use linux::{GtkDbus, current_platform, linux_platform, set_gtk_dbus};
