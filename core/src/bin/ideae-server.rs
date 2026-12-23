//! What a server runs for windows on other machines: the daemon that keeps
//! its terminals and agents, and the bridge ssh starts to reach it. No
//! window, no gpui: it builds for any Linux or macOS.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        #[cfg(unix)]
        ["--daemon", "--stdio"] => ideae_core::daemon::bridge::run(),
        #[cfg(unix)]
        ["--daemon"] => ideae_core::daemon::server::run(false),
        #[cfg(unix)]
        ["--daemon", "--adopt"] => ideae_core::daemon::server::run(true),
        #[cfg(unix)]
        ["--acp-host"] => ideae_core::acp::host::run_process(),
        ["--mcp"] => ideae_core::mcp::run_server(),
        // A task's worktree here as a git tree, for its window elsewhere (its plan's steps).
        ["--checkpoint", thread] => match std::env::current_dir().ok().and_then(|dir| ideae_core::acp::checkpoint::take(&dir, thread)) {
            Some(tree) => println!("{tree}"),
            None => std::process::exit(1),
        },
        // Build folders cloned into a task's new worktree here (the current
        // folder), for its window elsewhere: what became of each, as JSON.
        ["--clone", folders @ ..] => {
            let folders: Vec<String> = folders.iter().map(|f| f.to_string()).collect();
            let told = std::env::current_dir().map(|dir| ideae_core::clone::clone_into(&dir, &folders, &ideae_core::clone::Here)).unwrap_or_default();
            println!("{}", serde_json::to_string(&told).unwrap_or_default());
        }
        ["--hook", ..] => {
            let _ = ideae_core::hook::run(&args[1..].iter().map(|a| a.to_string()).collect::<Vec<_>>(), None);
        }
        // OpenCode for a task here, as its version takes it.
        ["--opencode", ..] => std::process::exit(ideae_core::opencode::run(&args[1..].iter().map(|a| a.to_string()).collect::<Vec<_>>())),
        // One question to a model, for ideae's own agent.
        ["--own-ask", ..] => std::process::exit(ideae_core::own::ask::run(&args[1..].iter().map(|a| a.to_string()).collect::<Vec<_>>())),
        ["--version"] => println!("ideae-server {} (protocol {})", ideae_core::build::version(), protocol()),
        _ => {
            eprintln!("usage: ideae-server --daemon [--stdio] | --version");
            std::process::exit(2);
        }
    }
}

fn protocol() -> u32 {
    #[cfg(unix)]
    return ideae_core::daemon::proto::PROTOCOL;
    #[cfg(not(unix))]
    0
}
