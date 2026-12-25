# CLAUDE.md

Context for AI coding agents working on ideae. Human docs: [README.md](README.md) and [docs/](docs).

## Layout

One Rust binary on GPUI (`gpui-kit`), Linux first, Windows too.

```
src/main.rs        CLI, key bindings, title bar, window
src/workspace.rs   the window's projects and tasks: the struct, its lookups (find, entry, project_at, in_view); its parts each in a file of workspace/:
  start.rs         made at the start: globals, what it listens to (`pump`), the window's observers, the 3-second tick as a table, the tasks of the last run
  model.rs         TaskEntry (its saved fields, TaskLive what only this run has) and Project
  persist.rs       the state written (snapshot, save, save_later) and read back
  hooks.rs         agents' reports: on_hook, the session learned; the parts of a feature in its file (children, steps_ui, side, tickets_ui)
  new_task.rs      the new task's dialog and create_task, what is in its way
  pending.rs       a task being made (or its host connected) in view at once: its stage, a draft for its agent with the keyboard; made, in view only if still looked at, at a pause in typing
  tasks.rs projects.rs   a task opened, switched to, closed, renamed; projects added, removed, their worktrees followed
  quit.rs          the window's ×, Exit, a restart; debug_aids.rs the IDEAE_* variables read at the start
  settings.rs usage_ui.rs machine_ui.rs desktop_ui.rs updates_ui.rs asleep.rs   settings applied, agents' usage, awake and battery, the dash, updates, language servers asleep
src/workspace/variants.rs  several tries at one task as a group: create, compare, keep one
src/workspace/overlaps.rs  tasks of a project that changed the same files: which, which would conflict (merged in trees, in the background), the tooltip's folders summed up
src/workspace/spaces.rs    spaces: projects sorted into sets, one in the window at a time; `Workspace::shows` is the one test of what is seen; found by id, a rename changes nothing
src/workspace/layered.rs   each project's layers resolved into an `Arc<Resolved>` when one changes, the team's read from the main checkout (not a task's worktree)
src/workspace/notes.rs     a note of your own on a task, a question, an archived task: its dialog, shown and archived with it; what a search finds a task or question by
src/workspace/links_ui.rs  a task's links: its ticket opened, a link added, an integration offered for a tracker not set up, a request's changes told
src/workspace/tickets_ui.rs  tickets read with your token: a new task named from its ticket, its mark checked, still open at a merge
src/workspace/side.rs      worktrees an agent made for itself: told apart, folded under their task, no agent of their own
src/workspace/automation.rs  a project's setup, teardown and check, the trust its .ideae.toml needs, hints, Project settings…
src/workspace/agents_ui.rs choosing agents: the picker, a project's agent, Continue with another agent
src/workspace/db_ui.rs     an agent's database tools through the MCP server: the connections open to agents, a query checked and handed to its task, the user told
src/workspace/crew.rs      agents a task's agent starts through the MCP server: a subagent beside it in its worktree on its model (a linked project's question beside that one's main thread), a task the user allows (asked over its agent's tab too); waiting for what they say
src/workspace/linked.rs    projects linked for their agents (by name both ways, or all of a space): asked of the user when an agent first asks (`projects`) or names one, kept in each project's layer; another project's tasks under their asker
src/workspace/children.rs  subagents of a task's agents (Claude Code's `Agent` tool): heard by their hooks, read from their files, a row under their agent while they work or until its next prompt; an agent's turn that ends with some in the background is not over
src/workspace/questions.rs questions asked aside: an agent of their own beside the main thread's (`Who::Question`), their rows, closing and asking again
src/workspace/insights.rs  Insights read in the background (on the tab's opening, new ones counted hourly), their actions, events noted
src/workspace/archive_ui.rs Archive (a task's everyday end), the archived list, Restore, an agent's worktree removed
src/workspace/present.rs   presenting: only the tasks chosen stay in the window, the rest out of the list and the notifications
src/workspace/steps_ui.rs  a task's reviewer asked (task/reviewer.rs): a question of the project's reviewer agent beside its agent, the review before a push
src/sidebar/       left sidebar (inbox, projects, tasks, drag and drop): mod.rs the list and its state (Sidebar), rows.rs, rail.rs (the narrow rail), menus.rs
src/task/          one task, a module: what is private to it is seen by all of its files (`use super::*`)
  mod.rs           the task itself: its state, the refresh loop, tabs and panes
  agent_tab.rs     the task's agents (its own and its questions', `Who`, `AgentState`): what is sent to them, their restart, queued prompts
  activity.rs      the status of an agent that reports little, guessed from its terminal
  open.rs          opening a file and giving it its language server
  http.rs          a `.http` file that sends its requests: Run and the environment over its text, the answer under it; the HTTP panel
  sql.rs           a `.sql` or `.redis` file that runs, and a table's own tab: its state, where a result is read from (Origin); its parts in sql/:
  sql/run.rs       a statement on its way: its connection, production asked first, parameters, transactions, what the server says back
  sql/results.rs   results: pages, the WHERE line, count, order, search, export, one row; Output. sql/cells.rs cells changed and saved, a CSV in; sql/bar.rs the line over the text
  sql/names.rs     the table or alias at the cursor; sql/scratches.rs scratch files and History
  sql_grid.rs      a result's typed rows for the table
  sql_schema.rs    the editor's completions from its database's schema, the statement that reads a table
  sql_dialog.rs    a connection's form (a URL fills it), a copy of one, removing one, the list to choose from; import from DataGrip
  sql_guard.rs     the question before anything writes to production, its statements shown
  db_panel.rs      the Database panel: its keys, search, a table's tab, DDL, import; db_panel/tree.rs what is read and the lines it makes, db_panel/draw.rs a line drawn, db_panel/keys.rs Redis's keys read in portions, folded by their colons, searched on the server
  key_tab.rs       a Redis key's tab: its type, time to live, size and value, changed there
  db_ask.rs        a query the task's agent asks to have run: a question over that agent's tab, Run or Decline, its rows told; production unlocked for its agent queries alone, a bar with Lock
  over_tab.rs      over a tab's content: its bars under its head, all at once in the order they came (`bar` their look); a question that holds that tab alone (`TabAsk`: dimmed, a card, its keys), the rest of the window free
  preview.rs       a file drawn beside or instead of its text: Markdown, SVG, CSV/TSV; HTML in a Web tab
  refresh.rs       the files watched, git read in the background (`refresh_loop`), what it read applied: diffs (Diffs), files, the branch
  tabs.rs          tab kinds, which is in front, closing (one, many, a pane's) and reopening, dragging
  structure.rs     the Structure panel: the file's outline, sorted or not, the cursor's item followed; over an agent's tab its plan, a chat's prompts to go to
  git_ui.rs        the commit box, the changed files, stashes, single changes, git actions
  branch_bar.rs    the branch line above the tabs
  branches.rs      the branches of the repository: open, compare, delete
  panels.rs        the tab bar and the side panels
  panes.rs         where tabs are: two columns of an upper pane and, when a tab is put there, a lower one
  strip.rs         the side: the strip of the panels' marks, a panel in each half, one come over the task from its mark
  side_tabs.rs     tabs in the side: the Tabs panel listing them by pane, a pane's label in place of its row of tabs
  nav.rs           back and forward
  lookups.rs       outline, usages and places, installing a language server
  hierarchy.rs     a declaration's kin: what it overrides or implements, what overrides or implements it (the language server, else a search), its icon by the line numbers
  resources.rs     the Processes tab: the load readout's all, every process the app started, followed while drawn, text selected across rows
  file.rs          an open file: editor, save and reload, blame, the language server's bridge
  minimap.rs       a map of the whole file beside its text: strokes read after a pause in typing, a click or drag to go
  changes.rs       the Changes tab: the diff, review notes, single changes, review by keys (J/K, N/P, V, S, R, C)
  by_commit.rs     Changes By commit: the branch's own commits since its base, one at a time, kept by hash; viewed by commit
  versions.rs      File history: a file's versions through its renames, what is not committed first, each with its diff of that file alone, several together (Shift) or two compared (Cmd); Show commit
  change_popup.rs  a change of an open file, from its mark in the gutter: what was there, Revert, Stage
  term.rs          a terminal tab, made with its environment (make_terminal, terminal_env)
  chat.rs          an ACP agent's tab: the conversation, permission answers, the agent's choices, the prompt; read only, a subagent's transcript
  chat/send.rs     what is sent to it: the prompt and what is attached, the prompts that wait, Retry, the draft kept through a restart
  chat/turns.rs    a turn as it is shown: the line of its steps, those shown under it, a step's line and what is behind it, the files it changed
  chat/text.rs     what is said as it is drawn: markdown, files it names as links, a code block's Copy and Run, your prompts with their pictures
  chat/find.rs     Ctrl+F in it: the entries with the words, out of what they are folded in, marked
  chat/allow.rs    the answers under a question and why it is asked, "Always" kept here by project, its list; tells the hosts
  chat/write.rs    the prompt's helpers: commands after `/`, files after `@`, ↑ through those of before, letters typed elsewhere
  child.rs         a subagent's tab: its transcript read as it grows into a read-only chat, what it is, how long it ran
  tell.rs          what a task tells its agent through ideae's MCP server, and its language servers' answers to it
  session.rs       session save/restore, language servers asleep
  services.rs      the Run panel
  auto.rs          the project's setup (a terminal) and check (background) in this task, CI failure to the agent
  pr.rs            pull request feedback; its open review threads on their lines in Changes and the editor, Reply and Resolve
  annotate.rs      git blame by every line, in the gutter
  link_menu.rs     a right click on a link (a terminal's, a chat's, a Markdown page's): a menu of where to open it, here or outside
  bookmarks.rs     bookmarked lines: toggle, next/previous, the task's list
  kept.rs          tabs shown in the sidebar under their task (a file, a page): opened again from there, how a file's last run went, gone files
  change_tree.rs   the changed files as a tree
  file_tree.rs     the Files panel: names colored by git status, ignored folders read when opened
  unicode_tests.rs  everything that cuts text, run at every position of text in many scripts
  diff_list.rs     patches parsed for the panels, the changed files' list beside a diff, a change's marks and colors
  places.rs        symbol search, a search's places, definition providers; editing.rs comments and syntax selection; helpers.rs small shared things
  steps.rs         its agent's plan followed (from hooks, ideae's update_plan tool, Codex's rollout, a chat): a snapshot of each step done, Changes By step, the Plan panel, commit by step
  reviewer.rs      a reviewer of its own at each step, turn's end or push: what it is told, its verdict and findings, rounds back to the agent, what it cost
  insights.rs      the project's Insights tab: what agents lost, cards (problem and cost, cause, the fix as applied, evidence folded), charts
  outline.rs       a file's structure: a query per language (`queries/outline/`, each with its case in `cases.txt`), regions, a `.sql` file's statements
src/file_kinds.rs  which files are tests' and translations': built-in rules (folders, names by language; l10n folders, gettext/XLIFF/ARB/strings, values*/strings.xml, files named by a locale) and a project's globs (layers' `tests`, `translations`)
src/attach.rs      files given an agent with a prompt (New task, a question): pasted, dropped, chosen; written into the worktree's `.ideae/in/`, named in the prompt
src/found.rs       a search by words, field by field: found when each word is in a field; where one the row does not show was, the text around it
src/copying.rs     text taken out of the app: selectable text, Copy items of menus, an error shown whole
src/dialogs.rs     a question before an act (`confirm`, `Ask`): its words, its button, whether what it does is gone for good
src/command_dialog.rs  the palette's, Search everywhere's and the finder's list over the window: opened, its list, its row of kinds
src/menu.rs        the macOS menu bar, kept short: tasks, git and the window, not the editor's commands
src/global_menu.rs Linux: the same menus on the session bus as GTK exports an app's (org.gtk.Menus, org.gtk.Actions), for GNOME Shell's global menu; where they are, told with each window by gpui-fast-linux (gtk_shell1 on Wayland, _GTK_* on X11)
src/commands.rs    the commands on a task, its project, its variants, its git: names and what allows them, for the menu bar, the sidebar and the palette
src/everywhere.rs  Search everywhere (Shift twice): classes, files, other declarations, tables of the databases and the palette's commands in one list, each kind under its heading; Tab narrows to a kind, and to the files' text
src/file_icons.rs  file and folder icons (assets/file-icons, JetBrains' new UI), by name
src/state.rs       state.json; APP_ID (ideae vs ideae-dev); Settings declared with their defaults (`with_defaults!`), a task's saved fields (`TaskRecord`)
src/ui_scale.rs    the interface text (Settings, Ctrl+Alt+=/-/0, at first the system's text scale): gpui's platform wrapped, each window told it is
                   smaller and denser by the factor, places on their way in divided, out multiplied (scripts/ui-scale-traits.py: none of the traits' methods left out)
src/style.rs       the window's style as what it draws (`look().plates`, `.cards`, `.tab_heads`…): Classic's values and Air's; views ask it, not which style it is
src/layers.rs      settings in layers: Global (Settings) → a space's → the team's (.ideae.toml [project], [integrations.<id>]) → a project's own; `resolve`, lists by id, a project's fields of before layers read and written back
src/layers_ui.rs   Settings over a layer (its switch): a space's or a project's page, where each value comes from, ↺; integrations listed and added (docs/integrations.md)
src/integrations/  trackers and code hosts, set up as layered entries: `Tracker` (links and keys, no I/O), `CodeHost` (requests, review, CI, merged branches; blocking)
  mod.rs           kinds, an entry made an integration, which code host a remote is, IntError
  tickets.rs       tickets in text: links of known trackers, keys owned by prefix, a task's links
  github.rs gitlab.rs   through gh and glab, signed in here; a stand-in glab in the tests
  repos.rs         repositories to clone: the code hosts to list them of, their lists through gh and glab, the clone with its progress
  http.rs read.rs  a tracker's API with your token (ureq, a stand-in server in the tests); a ticket read: Jira Cloud/DC, Linear, YouTrack
  secret_store.rs  tokens by host and account in the keyring, asked on first use; sealed here where there is none
src/insights/      Insights, no UI: tokens by day and model read from transcripts (tokens.rs, prices), ideae's own events log and the findings
                   it gives (events.rs: checks, CI steps, permission waits, conflicts, the judge; each with its cost), Allow's settings.json change
src/archive.rs     an archived task's .tar.gz (task.json, sessions, unpushed bundle, patch): write, list, restore, clean up
src/acp/           agents that speak ACP, shown as a chat (docs/agents.md); their host is ideae-core's (core/src/acp), re-exported here
  link.rs          the window's end of a host (in the daemon, here or on a remote task's host, or a thread), paths keyed each way for a remote one
  spend.rs         what agents cost today, against a profile's daily limit
  fake.rs          a stand-in agent for the tests: the test binary run again
core/src/acp/      the host process (`ideae --acp-host`, `ideae-server --acp-host` on another machine): speaks ACP with the agent, keeps the
                   thread and its journal (carried over from a name of before), answers its file reads and writes; wire.rs the messages
                   with the window, thread.rs the conversation, checkpoint.rs the files before a prompt as a git tree, policy.rs who answers
                   its permission questions (the rules, what is always asked, what an "always" is), host/judge.rs Auto's judge: the agent's
                   model asked in a hidden session about what the rules do not know, terminal.rs commands it runs through the app (`terminal/*`)
core/src/own/      ideae's own agent, no program: a thread in the host that speaks ACP's agent side over channels (docs/agents.md)
  agent.rs         its sessions and the loop: a turn, its calls and their permission, words told in the midst of it (`_ideae/steer`), going back (`_ideae/back`), compaction, retries, a call repeated
  api.rs           a request and its streamed answer on three wires (OpenAI's chat and responses, Anthropic's messages); `Without`: fields one refused, left out from then on
  providers.rs     whom it asks: presets, how each is told to think, its models listed, what a server of yours holds; catalogue.rs models.dev's list (catalogue.json comes with the app, made by its ignored test)
  history.rs       what the model was sent, word for word, appended beside the journal; prompt.rs what it is told first; tools.rs read, edit, write, shell; http.rs ureq, stopped at once
  ask.rs           one question with no session (`ideae --own-ask`: commit messages, titles; the variants' judge, which may read its folders); fake.rs a stand-in API, the app's tests' too
src/own_ui.rs      connecting a model to it: provider, address, key, Check, model; src/agents/own.rs its profile (the connection in its variables) and adapter
src/mcp.rs         the window's side of ideae's MCP server (the server an agent runs is ideae-core's mcp.rs: `ideae --mcp`, `ideae-server --mcp`
                   on another machine, its socket reached there by ssh): tokens, the socket, the answers, a remote task's paths keyed each way.
                   core/src/mcp/http.rs: the same over loopback HTTP in this machine's daemon, for the Claude Code agents it runs (no process each)
src/db/            databases, no UI: connections (connections.json), passwords in the system's keyring, bastions shared by connections, a tunnel by the system's ssh, a session on its own thread (docs/databases.md)
  backend.rs       what a session asks of a server; mysql_backend.rs postgres_backend.rs redis_backend.rs
  secret_ref.rs    a connection's password read from a store of the user's by a reference, none kept: `op://` 1Password (its CLI, reads at once in one call), `kdbx://` a KeePass file (its master password asked once a file, held a while: unlocked.rs); password.rs reads them, one question at a time, none in the background
  for_agents.rs    an agent's query (MCP `databases`, `run_sql`): only on connections open to agents (one, or several tenants), one statement that reads, run read-only on a connection of its own once the user said Run (task/db_ask.rs, workspace/db_ui.rs)
  mask.rs          personal data out of what an agent is told: a person's columns by name or source, emails, IBANs, cards anywhere, JSON keys; keyed tokens
  guard.rs         production: what reads runs, in a session its server keeps read-only; what writes only while that connection is unlocked
  url.rs table_tab.rs   a connection's URL taken apart; the file behind a table's or a key's tab
  seen.rs          where a connection is listed: everywhere, some spaces or projects (told by workspace/spaces.rs)
  redis_keys.rs    Redis's keys: portions of a SCAN, a key's value in pages, its changes under WATCH, names that are no text
  statement.rs value.rs schema.rs schema_cache.rs export.rs csv.rs format.rs history.rs import.rs scratch.rs tls.rs   statements and parameters, typed cells, completions, what a schema held, writers, CSV, layout, what ran, DataGrip's sources, files of no project, what an encrypted connection trusts
  fake.rs fake_redis.rs live.rs  stand-in servers and ssh for the check; real servers behind a real bastion, by hand
src/machine.rs     this machine's store, kept by the daemon for its windows (by the window where there is none): at the start
                   its projects and tasks are the store's (made of state.json the first time, again when an older build wrote
                   it since), the window's own from state.json; at each save what the window changed since it last took the
                   store in goes to it; state.json written whole as before, with the store's rev (IDEAE_NO_STORE=1: state.json
                   alone). workspace/elsewhere.rs: what another window changed, taken into the model field by field
src/secrets.rs     agents' keys out of the state: sealed for this machine in secrets.json, no keyring
src/keyring.rs     the system's keyring: a kind of item (a connection's password, a token) read, written, deleted on each system, named as earlier builds did
src/local_url.rs   an address of this machine (localhost, its names), a port's place in it
src/testing.rs     the tests' setup: a folder of their own, a shell script, a throwaway repository
src/meter.rs       Claude Code's status line (`ideae --statusline`): the window, cost and plan limits it tells, kept by session; the user's own line run in its place
src/agent.rs       agents' reports bridge: Claude Code hooks, Codex notify, OpenCode plugin (unix socket, `ideae --hook`)
src/agents/        agent profiles and adapters (docs/agents.md): how each kind starts, resumes, reports, is asked once
  mod.rs           profiles, resolution (task > project > default), the Adapter trait, Launch
  claude.rs codex.rs opencode.rs kimi.rs antigravity.rs glm.rs generic.rs   one adapter each (glm.rs: Claude Code on Z.ai, apart from claude.rs on purpose); Codex follows its source, Kimi and Antigravity their docs, not tried live; opencode_plugin.js what ideae adds to OpenCode, 1.x and 2.x in one
  own_config.rs    ideae's hooks put in an agent's own file when the user says so (Kimi's config.toml, Antigravity's hooks.json), and taken out
  commit_message.rs  a commit message written by the agent for quick questions
  registry.rs      the ACP registry: how its agents would run here, a download checked and unpacked
src/mac_notify.rs  macOS: notifications as the app's own (a click comes back), where the binary is in its bundle; else AppleScript's
src/image_diff.rs  a changed image in a diff: its two versions as pictures, read from git or the worktree
src/local_time.rs  the machine's calendar: weekdays and hours for Defer
src/crash.rs       what a panic leaves: crashes.log next to the state, told at the next start
core/src/opencode.rs  OpenCode started for a task (`ideae --opencode`, `ideae-server --opencode`): its version asked where it runs, a 1.x's command put as 2.x takes it
core/src/plan.rs   an agent's plan as steps, from each agent's form of it (a todo list, update_plan, a plan's Markdown)
core/src/test_tmp.rs  a test run's temporary files in a folder of its own, gone when it ends
core/src/fsx.rs    files written whole (a part of their own beside them, renamed), private or a script; jsonl.rs files of a value a line: read, appended, rewritten, capped, one followed as it grows (Followed)
core/src/transcript.rs  Claude Code's answers: their usage, counted once (ByMessage), the last answer (LastAnswer); time.rs days of the calendar and transcripts' times; text.rs text cut to be shown (`ellipsized`)
core/src/shell.rs  words quoted for sh or PowerShell, a line split into its words; ipc.rs a local endpoint (a unix socket, a loopback port and its token)
core/src/download.rs  curl under one policy: HTTPS only, a connect timeout, an end to a stall, a whole time and size where set
core/src/procs/table.rs  the process table: a process's stat, every pid, descendants, a tree ended, the TCP table, who listens on a port
core/src/paths.rs  the app's folders and state, a stable hash for names found again (a state's own sockets: per_state)
core/src/children/  subagents, no gpui: a transcript read as it grows into a chat's ops (mod.rs Reader), with the files its edits changed and what it spent; claude.rs their meta files listed,
                   codex.rs spawned threads' rollouts, opencode.rs what ideae's plugin writes of a child session, acp.rs a chat agent's child session as its host writes it
core/src/sessions/  agents' past sessions for Insights: every transcript (claude.rs, codex.rs, acp.rs: a chat's journal) read into one
                   stream of events, a digest per session in an index read on as files grow (<state>/insights/<project>.idx, bounded);
                   rules.rs the findings: a problem with its cost, its cause, a fix ready to apply, thresholds against the project's own baseline
src/session_files.rs  where a project's sessions are (its folders', its tasks' and questions', archived ones'), its skills; once, their prompts to prompts.rs
core/src/awake.rs  the machine kept up while agents work: by the window for its own, by the daemon for every agent it runs
                   (a laptop's too, its own window closed), as its Machine layer says; core/src/battery.rs how full the
                   battery is and whether it is in use
src/stalls.rs      debug aid: tells when the UI thread was held (debug builds, `IDEAE_DEBUG`): stderr and stalls.log
src/git/           git: run.rs (Git, one runner through hostfs: no prompt, no stdin, a session of its own, a deadline), head.rs, patch.rs,
                   status.rs (a task's refresh), stash.rs, history.rs, commit.rs (stage, commit, push, a pull request), touched.rs,
                   blame.rs, review.rs, merge.rs (rebases, conflicts foreseen), branches.rs, worktree.rs (tasks' worktrees)
src/lsp.rs         language server client
src/lsp_columns.rs the editor's columns (characters) and those of a server that counts UTF-16, translated at the client's edge
src/lsp_install.rs language servers installed on request, ~/.local/share/ideae/lsp
src/lsp_share.rs   one server for the tasks of a project: a worktree is a folder of it, held by a Lease; a task's servers (TaskServers), found and started off the UI thread
src/trash.rs       files to the system's trash and back (Undo of Delete in the Files panel)
src/browser.rs     Web tabs: a headless Chrome per task (its profile kept, IDEAE_BROWSER_CDP), CDP screencast, pages it opens as tabs;
                   the user's own Chrome (`Owner::User`, one per space, `user_mark` of a project) with no port at all, its tabs in tasks
  pipe.rs          that Chrome over --remote-debugging-pipe: one connection, replies by id, events by session, the browser's to every channel
  seed.rs          a new task's Chrome signed in to the project's stands only: hosts served from this machine (noted by tabs), resolving here, named; cookies (SQLite) and local storage (LevelDB) filtered
  favicon.rs       a page's icon for its tab: loaded by its Chrome (Network.loadNetworkResource), made small, kept in memory and in favicons/ beside the state
src/procs.rs       starting helper programs (no console on Windows), ending child sessions on quit
src/daemon/        the window's side of daemons (`ideae --daemon`, unix): this machine's (client.rs) and other machines' over ssh (remote.rs: link, pings,
                   dialled again; install.rs: ideae-server put there, its hooks' files); Exit/Ctrl+Q ends them, the window's × leaves them
core/              ideae-core, no gpui: the daemon itself (daemon/: server, pipes, bridge for `--daemon --stdio`, calls: a program run, a file read or written
                   for a window elsewhere), hook reports (`--hook`), what an agent said, paths. `ideae-server` is built from it alone for servers
                   (scripts/server.sh: static Linux x86_64/aarch64, macOS); a window of another build makes the daemon hand its ptys to a new one (SCM_RIGHTS)
core/src/store/     a machine's store, kept by the daemon (host.rs; by the window where there is none, src/machine.rs): its
                   projects, tasks and their work, changed by ops that give
                   what must be one machine-wide (ids, ports' slots, variants, questions, crew, archive keys) and
                   refuse what breaks it (a path taken, a task another window holds); machine.json beside the state,
                   its lock; records.rs the records the window's state shares; migrate.rs from a state.json of before
src/hosts.rs       projects on another machine: their key `ssh:/<host>/<path there>` (`hub>mac` for one reached through another), never a
                   path here; ssh_for (IDEAE_SSH); what ssh said, told in words (explain_ssh)
src/askpass.rs     what ssh asks (a password, a passphrase, a host not met), asked in the window: ideae run as ssh's SSH_ASKPASS
src/hostfs.rs      a task's programs and files there or here by its path: git, reads and writes of a remote task go through it; run_with a deadline, a session of its own
src/workspace/clone_ui.rs  Add project → Clone a repository…: a code host's list of yours (integrations', github.com, gitlab.com), one typed, the folder; cloned, added, opened
src/workspace/hosts_ui.rs  a remote project: added (checked there), its host connected before its tasks open, a task's worktree made there
src/deep_link.rs   `ideae ticket KEY` and `ideae://ticket/KEY`: handed to the running window (a socket per state), or taken at start
src/desktop.rs     launcher entry, dash pin, restart, `--install` / `--uninstall` (run by scripts/install.sh, install.ps1)
src/predict/       edit prediction: llama-server and a model downloaded on consent, run for the app, ghost text at the cursor;
                   tests and UI checks use local files: IDEAE_PREDICT_SERVER, IDEAE_PREDICT_MODEL (IDEAE_DEBUG_PREDICT logs misses; IDEAE_PREDICT_GHOST="text" shows that as the suggestion, for screenshots)
src/naming.rs      branch names from task titles
src/http_client.rs `.http` files (JetBrains' open format): requests parsed, env files and variables, a request run with its scripts, sent with ureq; no gpui
src/http_script.rs their JavaScript (`< {% %}`, `> {% %}`) in QuickJS (rquickjs), time and memory bounded: client, request, response, crypto; no files, no network
src/http_port.rs   requests in and out: a curl command or a Postman collection as `.http` text, a file as a Postman collection
src/digest.rs      what of a long output (a check's, a CI log) an agent reads: the errors, each once, and the end
src/services.rs    `.ideae.toml` services (Run ▾): per-task port slots, IDEAE_PORT_<NAME>
src/project_config.rs  `.ideae.toml` [task] (setup, teardown, check, copy, clone), your own over the file, suggestions, runs
core/src/clone/    build folders cloned copy-on-write into a new worktree (APFS clonefile, FICLONE, ReFS), from the checkout at its commit built last;
                   cargo.rs: target/'s profile, sources given the source's times, build scripts that watched the source's paths run again
vendor/            patched gpui-component, gpui-base, gpui-cn, gpui-fast-linux, gpui-fast-macos, xkbcommon (libxkbcommon-x11 loaded, not linked); changes marked `ideae patch`;
                   cn-pty: gpui-cn's pty, shell setup and process table without a window (gpui-cn re-exports it), for the daemon
assets/side-icons/ the marks of the side's strip (Lucide's drawings) and the gutter's of a declaration's kin (`hierarchy-*`, in their own colors), served by `task::Assets` over the kit's
assets/icon/       the app icon: ideae.svg, and the .icns and .ico made from it by scripts/icons.py
scripts/           Xvfb driver for UI checks, ui-scale-traits.py (in check.sh), wayland.sh (the same in a headless GNOME Shell), check.sh (the tests to run before a push), sweep-target.py (cargo's builds of before out of target/), prune-target.py and vendor-times.py (what CI's cache keeps, vendor/'s builds taken from it), remote-live.sh (projects on another machine against real sshd, in Docker), icons.py, macos-app.sh (a .app around a binary)
```

## Build and test

- Zig 0.17.x must be on PATH (libghostty-vt). System -dev libraries: see docs/building.md.
- `cargo build`, `cargo test`. LSP tests are `#[ignore]` and need gopls / rust-analyzer.
- Variants have an end-to-end test on a real repository with real terminals, `#[ignore]` too: `cargo test -- --ignored two_variants` after changing them.
- So do agent profiles (two agents, session ids, guessed status, carrying a task on): `cargo test -- --ignored two_agents` after changing agents/ or how an agent is started.
- And OpenCode 2.x in a terminal (a stand-in that loads the plugin; needs node and `cargo build`): `cargo test -- --ignored an_opencode_2_task` after changing its launcher, plugin or adapter. With the real one, by hand: `IDEAE_LIVE_OPENCODE="opencode -m provider/model" cargo test -- --ignored a_real_opencode`.
- And questions asked aside (their agent, its reports apart from the task's, the main thread's session kept): `cargo test -- --ignored a_question_beside` after changing questions or how a task's agents are told apart.
- And agents started by agents (a question, a task the user allows, waiting for their answers): `cargo test -- --ignored agents_start_agents` after changing crew.rs or the MCP server's tools; `agents_work_across_projects` after changing linked.rs or what an agent reaches of another project (projects asked for and linked, a task and a question there, a name refused).
- And subagents (their rows, their tab, an agent waiting for those in the background): `cargo test -- --ignored agents_start_subagents` after changing children.rs, child.rs or the hooks of subagents.
- And a task being made: `cargo test -- --ignored a_task_being_made` after changing pending.rs or how a task is made (in view at once, its draft, a pause in typing, not taken from the task you went to).
- And a task made from a ticket's key alone, named after its agent's first turn (its title, not its branch): `cargo test -- --ignored a_ticket_task_is_named` after changing how a new task's title comes about.
- Saving a file and following it on disk have one too: `cargo test -- --ignored an_open_file` after changing how an open file is written, reloaded or refreshed.
- So has the start: `cargo test -- --ignored the_tasks_of_the_last_run` after changing how the tasks of the last run are restored.
- So has archiving and restoring: `cargo test -- --ignored an_archived_task` after changing either.
- And chat agents (ACP): `cargo build && cargo test -- --ignored an_acp_agent` after changing the host, its rules or judge, the chat's link or the daemon's pipes (a stand-in agent, the real daemon, an upgrade of it).
- And ideae's own agent: `cargo test -p ideae-core own::` after changing core/src/own (a stand-in API); `an_acp_agent` above has the app's binary as its host. Beside OpenCode on a real model, by hand and paid: `COMPARE_KEY=… scripts/compare-agents.py --base … --model …`.
- And the daemon's terminals: `cargo test -- --ignored a_window_that_does_not_read` after changing how output goes from a session to a window (it floods one that reads nothing); `a_window_that_quits_leaves` after changing what Exit or a prune ends (two windows on one daemon); `two_windows_share_the_store` after changing the store's calls or how a window's changes are counted (core/src/store/sync.rs).
- And projects on another machine: `cargo build && cargo test -- --ignored a_remote_daemon a_remote_project` after changing the bridge, the remote link, calls, hostfs or hosts_ui (a stand-in ssh to this machine, ideae-server from target/debug). Against real sshd: `scripts/remote-live.sh` (Docker: two throwaway containers, each reached directly and one through the other, a password asked once; `IDEAE_LIVE_PLATFORM=linux/amd64` for the other architecture) after changing the remote link, ssh's master connections, forwards or the install. Against a host of your own: `scripts/server.sh && IDEAE_LIVE_REMOTE="ssh -i key -p 2222 me@host" cargo test -- --ignored a_real_server`.
- And a project's setup, check and teardown: `cargo test -- --ignored a_task_is_set_up_checked_and_torn_down` after changing them.
- And build folders cloned into a new task (`clone = ["target"]`): `cargo test -- --ignored a_new_task_s_build_is_cloned` after changing core/src/clone or where a worktree is made; `cargo test -p ideae-core clone` builds real cargo projects and fails loudly when cargo lays out its fingerprints otherwise.
- And Web tabs (needs Chrome): `cargo test -- --ignored a_page_tells_the_tab a_task_s_browser_wakes_when_called a_user_browser_has_no_port a_new_task_is_signed_in_to_its_stands_only a_page_opened_by_a_user_tab_goes_to_its_task devtools_without_a_port` after changing browser.rs: a page's dialog, select, pickers, cursor, errors, title, user agent, DevTools and the pages it opens; a task's Chrome started again by a call at its port; the user's Chrome over its pipe, two pages on one connection, no port listening; a new task's Chrome given a stand's logins, not a company's; a page a user's tab opened going to that tab's task; DevTools of a user's page carried over the pipe, kept from its other pages.
- And tasks sharing a language server: `cargo test -- --ignored two_tasks_share_one_rust_analyzer` after changing lsp_share.rs or how a task holds its servers; `an_agent_asks_the_language_server` after changing the MCP server's code questions (tell.rs); `a_review_s_language_servers_start_before_a_file` after changing when a review's servers start ahead of its files (`warm_language_servers`). All need rust-analyzer.
- And databases: `cargo test -- --ignored a_sql_file_runs task::databases_tests` after changing `src/db` or its UI (a stand-in MySQL, Redis and ssh). Against a real Redis: `IDEAE_LIVE_REDIS_PORTS="6379"` with `a_real_redis_s_keys` (its database 9 is emptied). Against real servers: `a_real_` with `IDEAE_LIVE_SSH_PORT`, `IDEAE_LIVE_SSH_KEY`, `IDEAE_LIVE_SSH_PROGRAM` (see `src/db/live.rs`).
- What grows over hours (memory, threads, open files of the window, the daemon and all they started): `scripts/soak.py --hours N` (throwaway repos, tasks switched, files opened and closed, terminals, agent-like edits and commits; samples.csv and the growth per hour). By hand, now and then, never in check.sh.
- `scripts/check.sh` runs all of these and the Windows check: before every push, and again after merging main. A new end-to-end test goes into it; none of them waits on real time except for a timeout it is about, and together they stay under two minutes (an agent runs it before every push).
- UI can be tested without a display: `#[gpui_kit::test]` with `gpui_kit::test` (find, click, scroll by element id; mark elements with `.test_support()`), as `settings_ui.rs` does.
- A debug build is the separate app `ideae-dev`: own state, sockets, window class, launcher. Keep that split for anything new that has an identity on the system.

## Checking UI changes

Run the real app headless and look at screenshots. Other sessions use the
driver too: pick your own display with `IDEAE_DISPLAY=<n>` (default 77).

```bash
IDEAE_STATE=/tmp/x/state.json scripts/drive.sh /tmp/x/run.log 7 \
  "move:73,57 click wait:0.7 shot:/tmp/x/menu.png" -- --no-agent /path/to/test/repo
```

- Always set `IDEAE_STATE` to a scratch file; the real state belongs to the user's running app. It also gives the run its own daemon (socket named after the state file), so a test never attaches to or prunes the user's agents. `IDEAE_NO_DAEMON=1` keeps terminals in the window.
- Stop test processes by PID, never `pkill -f <pattern>`: patterns match other sessions' shells and the user's own app.
- The driver gives the app no D-Bus session. Never run the app with the user's session bus in tests: it can change their GNOME dash or send notifications.
- Use a throwaway git repo for task create/delete tests, never a real project.
- Debug aids: `IDEAE_LSP_DIR` (where servers get installed), `IDEAE_LSP_IDLE_SECS` (how long a task out of view keeps its language servers, default 900), `IDEAE_OPEN=path:line`, `IDEAE_LOOK=split|preview` (a Markdown, SVG or CSV file opens drawn so), `IDEAE_URL=url`, `IDEAE_TAB=n`, `IDEAE_BEHIND` (the window opens without taking the keyboard or coming to the front: always set it on a machine someone is working at; a window that is covered is not redrawn, so what it shows may be its first frame), `IDEAE_KEYS="wait:8 ctrl-n g r e"` (presses those keys in the window, a pause where one is asked, `space` for a space: for runs nobody can type in, as on macOS, where `cmd-` stands for `ctrl-`), `IDEAE_DEBUG`, `hooks.log` next to the state (debug builds: every agent hook with its session id and the processes that sent it), `IDEAE_NO_SHELL_ENV` (started outside a terminal, the app takes no variables from the login shell), `IDEAE_NEW_TASK="title\nprompt"` with `IDEAE_VARIANTS=n` (starts a task in the first project, in n variants; several parted by a line `---`, `project: title` for another project; their prompts are sent, not left in the agent's input), `IDEAE_CHROME` (the browser tabs' Chrome, when none is installed where it is looked for), `IDEAE_NOTIFY="title\nbody"` (sends a notification at the start and prints how the system took it and when it is clicked), `IDEAE_WHOLE_TREES=1` (files watched as on macOS: whole trees, one stream, events filtered).
- Wayland-only bugs (placement, maximize, resize, decorations) need a compositor: `scripts/wayland.sh` takes the same arguments and runs the app in a private headless GNOME Shell (own D-Bus session, runtime dir, home, settings; nothing on the screen). A small extension in `scripts/wayland/` drives the pointer and writes every frame change of the app's windows to `LOG.windows`; `windows` prints them, `menus` where each window's global menu is and what it holds, `menu:Label` chooses an item there (with `IDEAE_WL_BUS=1`, which gives the app the run's own bus), `@X,Y` is from the window's corner, `-- --run PROGRAM` runs another app (a GTK one shows what the compositor does on its own). It stops all it started when it ends.

  ```bash
  IDEAE_STATE=/tmp/x/state.json IDEAE_NO_DAEMON=1 scripts/wayland.sh /tmp/x/run.log 8 \
    "dclick:@700,15 wait:1.5 windows dclick:@700,15 wait:1.5 windows shot:/tmp/x/w.png" -- --no-agent /path/to/test/repo
  ```
- Before finishing, make sure no Xvfb, test app, language server or test agent you started is still running. The user's own `ideae` instance (DISPLAY=:0) is not yours.

## Rules

- Windows: start helper programs with `procs::command` (it hides the console
  window and finds `npm.cmd` and the like), and programs that must die with
  the app with `procs::spawn_tied`. Check the Windows side compiles with
  `cargo check --target x86_64-pc-windows-gnu --target-dir target/win`.
- macOS: `scripts/check-macos.sh` type-checks it from Linux (cargo-zigbuild).
  Keys go through `keys::bind`/`keys::label` (Cmd on macOS); Linux-only
  process code (`/proc`, `prctl`) needs a macOS branch (`libproc`) or a cfg.
- macOS permissions (Screen Recording, Accessibility) are given to a
  signature, and the linker's ad-hoc one changes with every build: run
  `scripts/macos-sign.sh` after `cargo build --release` on a Mac where the
  app has them, or they are gone at the next restart.
- The repository is public: no personal paths, hostnames, emails or private project names in code, tests or commits.
- Agents and terminals belong to tasks; whatever a task starts must end on Pause, Archive and quit.
- No comments unless the why is non-obvious.
- Text is Unicode, in any language. A byte offset is valid only if it came from that same text (a `find`, `char_indices`, a match). Never cut `str`, `String` or `Rope` at a computed one (`n`, `len - n`, `start - 64`): use `chars().take(n)`, `str::get`, or step to `is_char_boundary`. An editor column counts characters, not bytes. Whatever cuts or measures text gets a case in `task/unicode_tests.rs`. `scripts/string-slices.sh` (in `check.sh`) fails on a new raw slice of a string; one whose offset came from that same text is recorded with `--update`.

## Speed and memory

The app is meant to be fast and light. Before a change is ready to commit or
push, read it once more for what it costs:

- Nothing slow on the UI thread: no file or network I/O, no `git` or other
  process, no waiting on a channel, lock or `sleep`. That is everything
  outside `background_spawn` or a thread of its own: event handlers, entity
  updates, the code after an `.await` in `cx.spawn`. Read, run and parse in
  the background; bring the result to the UI thread to apply.
- `render` runs on every frame: no disk access (`exists`, `is_file`), no
  parsing, no collection rebuilt from all files or tasks. Compute when the
  data changes and keep the result.
- Per keystroke, nothing that grows with the file: no copy of the whole text
  (`value()`, `text().to_string()`), no parse. Compare in place, or wait for a
  pause in typing.
- What repeats (timers, watchers, polls) skips work when nothing changed, and
  does less for tasks out of view; every open task pays for it.
- Memory: no second copy of large texts (file contents, patches) kept around;
  share with `Rc`/`Arc`/`SharedString`. Caches have a bound and are dropped
  with what they belong to.
- A write moved off the UI thread must still be on disk when the task closes
  or the app quits (as `FileView::save_now` does).
