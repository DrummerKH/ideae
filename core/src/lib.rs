//! What runs where there is no window: the daemon that keeps a machine's
//! terminals and agents, the bridge ssh runs to reach it from a window on
//! another machine, and what the two sides need to agree on. The app links
//! this and re-exports it where it was; `ideae-server` is built from it
//! alone, with no gpui, for a server to run.

pub mod acp;
pub mod awake;
pub mod battery;
pub mod build;
pub mod children;
pub mod clone;
pub mod cut;
#[cfg(unix)]
pub mod daemon;
pub mod download;
pub mod env;
pub mod fsx;
pub mod hook;
pub mod ipc;
pub mod jsonl;
pub mod mcp;
pub mod opencode;
pub mod out;
pub mod own;
pub mod paths;
pub mod plan;
pub mod procs;
pub mod said;
pub mod sessions;
pub mod shell;
pub mod status;
pub mod store;
#[doc(hidden)]
pub mod test_tmp;
pub mod text;
pub mod time;
pub mod transcript;
pub mod watch;

#[cfg(test)]
pub(crate) mod tests {
    #[ctor::ctor(unsafe)]
    fn own_temp_dir() {
        // SAFETY: before main.
        unsafe { crate::test_tmp::own() }
    }

    /// Tests that set IDEAE_STATE run one at a time.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
}
