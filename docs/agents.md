# Agents

Each task runs an agent in its agent tab: a program in a terminal, as you
would run it yourself. Which program, with which flags and environment, is
an agent **profile** (Settings → Agents). A fresh install has one, Claude
Code (`claude`); with one profile nothing below shows and everything works
as it always did.

## Installed agents

On the first start the app looks for Claude Code (`claude`), Codex
(`codex`), OpenCode (`opencode`), Kimi Code (`kimi`), Antigravity (`agy`)
and Gemini CLI (`gemini`, as any other program) on PATH (the login shell's) and where their installers put them:
`~/.local/bin`, `~/.claude/local`, `~/.npm-global/bin`, `~/.bun/bin`,
`~/.opencode/bin`, `~/.volta/bin`, nvm's and pnpm's folders, `/usr/local/bin`,
`/opt/homebrew/bin`; on Windows `%APPDATA%\npm`, `%USERPROFILE%\.local\bin`,
pnpm, Scoop, WinGet, Volta, `%LOCALAPPDATA%\agy\bin`. Claude Code alone, and the default: nothing is
said. Others found: a card offers to add them as profiles (the default stays
unless you tick it). None: a card says where to get one, and that tasks open
with a shell until then, or connects a model to [ideae's own agent](#ideaes-own-agent). "Don't show again", or Add, ends it; it never shows
while presenting. Settings → Agents → **Find installed agents** looks again
and adds what it finds to the list.

## Profiles

A profile has a name, a kind (Claude Code, Codex, OpenCode, Kimi Code,
Antigravity, Z.ai GLM, or any other program), a command (the program and its flags: `claude --model opus`) and
variables for the agent alone. Two accounts of one agent are two profiles
with their own config folder:

| Agent | Variable for a second account |
| --- | --- |
| Claude Code | `CLAUDE_CONFIG_DIR=~/.claude-work` |
| Codex | `CODEX_HOME=~/.codex-work` |
| OpenCode | `XDG_DATA_HOME=~/.local/share/opencode-work` |
| Kimi Code | `KIMI_CODE_HOME=~/.kimi-code-work` |

**Z.ai GLM** is Claude Code on Z.ai's GLM models: the kind fills in the
variables that point it there (`ANTHROPIC_BASE_URL=https://api.z.ai/api/anthropic`,
`API_TIMEOUT_MS`; `https://open.bigmodel.cn/api/anthropic` in China), and
the profile editor's **API key** is your GLM Coding Plan's key, kept sealed
as `ANTHROPIC_AUTH_TOKEN`. Everything else is Claude Code's: hooks,
sessions, `claude -p`. Which GLM model answers for Opus, Sonnet and Haiku
is Z.ai's mapping unless `ANTHROPIC_DEFAULT_OPUS_MODEL` and the like are
set. **Continue with another agent** between it and Claude Code on
Anthropic's models starts a new session told where the work stands: what
one model thought, signed, the other's endpoint refuses. A chat on GLM has
no daily limit, since its cost is reported at Anthropic's prices. Switching
a profile's kind away from Z.ai GLM takes its Z.ai variables and key out.

One profile is the default. A project can have its own (its menu in the
sidebar: "New tasks: …"); it is kept in the app's state, not in
`.ideae.toml`, since whose subscription runs is yours alone. The new-task
dialog picks the project's, and lets you choose another; each variant of a
task can have its own, next to its own line of the prompt.

With more than one profile, a task on another agent than its project's new
tasks get says so: its row has the agent's letter (C, X, O, or the first
letter of the profile's name), the head of its agent's tab the profile's
name. Variants of one task on different agents all have their letters, and a
question names its agent when it is not its task's. Settings → Sidebar →
Agent marks puts the letters on every task, or on none; a row's tooltip
names the agent either way. A profile can
have a mark of its own instead (a letter or a few: W, Me) and a faint color
(the profile editor's Mark; a click on it changes the color, shown at once
on agents that run too), so two
accounts of one agent tell apart at a glance.

## Sessions

The app keeps each task's agent sessions: which profile ran, its session id,
when it started. A new task's Claude Code starts under an id the app chooses
(`--session-id`), and a restart, or the next run of the app, resumes exactly
that session (`--resume`). An id the agent reports itself (after `/clear`, or
Codex's and OpenCode's own) replaces the one known. A task from before ids
were kept continues the latest conversation in its folder, as it did, and
its id is learned then. A `--continue`, `--resume` or `--session-id` in your
own command still wins.

**What was cut off.** A session resumed in a new process (the task paused,
the app, the daemon or the machine restarted) is told once what the process
before had under way: a turn that never ended and the step it had begun, the
commands it ran in the background. Their ids and output are gone; the agent
decides from your next request whether to do any of it again, and nothing is
started for it. Claude Code's hooks note this in the worktree's own git
folder (`ideae/agent-*.jsonl` there, on the machine the agent runs on) and
give it at `SessionStart` of the resumed conversation; a chat agent gets it
beside its next prompt, with the tool calls that were running. You see the
same over a Claude Code agent's tab ("Cut off when its process ended: …")
until its next turn ends.

**Continue with another agent…** (a task's menu, with more than one profile)
stops the task's agent and starts another in the same worktree, in a new
session. It is first told the task, what the agent before it said last, and
that `git log` and `git diff` show what was done. The earlier session stays
recorded with the task.

A question has it too, in its row's menu: its agent stops, the other starts
in the same tab. It is told what was asked, what was said last, and the file
the conversation so far is in (the agent's own; a chat's is written to
`.ideae/in/`). A closed question is asked again first.

An archived task keeps its sessions' files (Claude Code's transcript and its
subagents', Codex's rollout); a restore puts them back for the new worktree
and resumes the latest session by its id, else starts a new one told a
summary (see [features](features.md#pause-archive-restore)).

## Chat agents (ACP)

A profile can run as a **chat** instead of a terminal (the profile editor's
"Runs as"): its command starts the agent's Agent Client Protocol server,
`opencode acp`, `gemini --acp`, `kimi acp`, `agy acp`, `qwen --acp`, or an adapter such
as `npx -y @agentclientprotocol/codex-acp`. The agent tab then shows the
conversation: its messages (markdown), what it did on the way, its plan
while it is followed, and a prompt (Enter sends, Shift+Enter a new line). PgUp and PgDn turn its pages, from the prompt too (a click in the conversation gives it Home, End, ↑, ↓ and Space besides; a letter typed goes to the prompt); **↓ Latest** goes
back to its end, which is followed as it grows only from there.

**Steps.** What an agent does between what it says (thinking, reading,
commands, edits) is one line under your prompt: how long it worked, how many
of each, how many failed. A click on it shows them all, a line each; a click
on one, its whole command, its diff, its output and who allowed it. While it
works the last three are there anyway. A step that failed is folded as the
others are, with the error it gave on its line; a question and an error that
ended the turn never are. Under a turn
that changed files is what it changed, by whatever means, each a way to its
change in Changes; of more than six the rest come on a click. **⋯ → Show every step** has the steps of every chat
shown, turn by turn folded instead.

**What waits.** Prompts sent while it works are listed over the input and
sent one by one when it is done; each can be sent now (the turn at work is
stopped for it), changed (back in the input, its pictures with it) or
dropped. Esc stops the turn and keeps them: they then wait for you, as they
do after a turn that failed or a restart. A prompt the agent cannot take
(it has ended, its daily limit is spent) waits there too; one written to an
agent that has ended starts it again. A turn that did not finish has
**Retry**, which sends your prompt again, and, once it had begun to work,
**Continue**: its conversation is kept, and it goes on from there. What is written and not sent is kept through a restart of the app.

**Adding one.** Settings → Agents → **Browse ACP agents…** lists the
agents of the ACP registry by how they would run here: installed already,
through `npx` or `uvx`, or downloaded (checked against the registry's
sha256 and unpacked into the app's data folder). The one chosen opens in
the profile editor, filled in. **Find installed agents** adds Gemini CLI,
Qwen Code, Goose, Cursor, Copilot and Mistral Vibe as chats; Kimi Code and
Antigravity as terminals, which Runs as → Chat makes `kimi acp` and
`agy acp`.

**Choices.** What the agent lets be chosen (model, effort, mode, and
whatever else it offers) is a row of menus under the prompt; a long list of
models is searched, grouped by provider. What you choose is what the
agent's new sessions start with: the profile editor shows it ("Starts
with") and forgets it. The new-task dialog, and each variant, can start a
task with a model of its own.

**Permissions.** A tool call that asks shows the agent's answers on its
card, the whole command and the change it would make when the agent sends it
first (Alt+Y allows it once, Alt+N declines, whatever is being written); the
task's row and the notification say what is asked. An agent with an "auto"
mode of its own (Claude Code, Codex, Qwen, Kimi) has it in its mode menu.
One without gets **Permissions** under the chat:

- *Ask me*: every question waits for you;
- *Auto*: rules first, then the agent's own model, then you. The rules allow
  reading in the worktree, changes inside it and commands that only look,
  build or test (git status/diff/log, cargo/npm/go/make test and build,
  grep, ls…), each part of a line with `cd`, `git -C`, pipes, `&&` and `;`
  looked at where it runs. The agent's own temporary folder
  (`/tmp/opencode` and the like) is its as the worktree is. A known command
  given a way to write elsewhere or run another (`env cmd`, `sort -o`,
  `sed w`, `rg --pre`, `git diff --output`, `cargo --config`, `make --eval`,
  `npm --prefix`, `awk`, `npx` of a
  package that is not the tool asked for…) and any word the shell would
  expand (`$HOME`, `~`) are not known. The rules are no sandbox: a build or
  a test runs the project's own code (`build.rs`, a `Makefile`,
  `conftest.py`), which the agent may have changed;
- *Allow all*.

What the rules do not know, Auto asks the **agent's model** about, in a
session of its own beside the conversation (deleted afterwards where the
agent can). It is shown your last prompts, the command, its folder and the
scripts it runs (in the worktree or the temporary folder), not what the agent said, on the chat's model and in the
agent's read-only mode where it has one (*plan*). Its tools are declined, and
an answer after it tried one is not taken; nothing of it comes into the chat
but its cost. It lets the command through or has
you asked, and its reason is on the card. Late (40 s), failed or unclear, you
are asked; after two failures in a row it is not tried again until the agent
restarts, and the chat says so. An answer, its or yours, holds until the
agent restarts for the same command in the same folder while the files it
names are the same: `python3 a.py` is looked at again once `a.py` changed.
Settings → Agents → "Auto: the agent's model looks at unknown commands"
turns it off; then you are asked.

**Nobody answers.** While the model looks at commands, a question on Auto is
declined after 3 minutes (Settings → Agents → "Auto: go on without my answer
after"; 0: it waits), never allowed. The card counts the time down, **Wait for
me** stops it. ideae's own agent is told why it was asked, and to find a way
that needs no permission or to go on without it and say so at the end; another
hears its own "reject". After three in a row the next waits for you, whatever
you send or answer starts the count again. A plan to agree to always waits,
and so does all once the model could not be asked. Elsewhere questions wait,
unless "Decline an unanswered question after" is set.

**Always asked** on Auto, whatever the model would say: pushing and
publishing, deleting or writing files outside the worktree (a redirect, `cp`,
`mv`, `tee`… to a path there; writing in the temporary folder is not, the model looks at it), deleting all of the
worktree, `sudo`, running
what was just downloaded (`curl … | sh`), files of keys and passwords
(`.env`, `.npmrc`, `.ssh`, `.git-credentials`…, by the name given, by one a
pattern matches or a link leads to, and a search through a folder that has
one), formatting or stopping the machine.

**Always: …** on a question allows it and the like of it from then on in all
tasks of the project; the button says what that is: `git fetch *` (any
arguments that stay in the worktree), `python3 a.py`, pages of a site,
reading in a folder. ideae keeps it, not the agent, which is only told "once":
OpenCode's own "always" would keep a wider one, out of sight. It holds on
*Ask me* too, never for what is always asked. ⋯ → *Always allowed in this
project…* lists them, to remove one or all.

A conversation gone on with keeps who answers it, and its model and mode,
whatever was chosen since in another task. Each card says who allowed it. OpenCode, which asks nothing by itself, is
made to ask, and starts on Auto. A variant left to work answers yes.

**Commands** the agent runs through the app (ACP's terminals; Claude Code's
adapter runs its Bash this way) show their output live on their card, and
end with the agent (killed when one ignores being asked to).

**Subagents.** The host tells the agent it takes subagents as sessions of
their own (ACP's `subagents` capability; Claude Code's adapter does from
0.117, which the app runs, a profile of an older one of the app's moved on
to it). A child session's updates go to a file of its own beside the
thread's journal, not into the conversation; its row and tab are as a
terminal agent's subagents' (docs/features.md, Subagents).

**Around the chat.** **@** typed in the prompt offers the task's files as
their names are typed (↑ ↓, Enter; the **@** button opens the finder): one
goes to the agent as a link to it. `/` offers the agent's own commands the
same way. ↑ in an empty prompt goes back through your prompts, ↓ forward.
What is typed while a text or a button of the chat has the keyboard goes
into the prompt. **Follow** opens the files the agent read or changed
beside the chat, at their line (the eye under the prompt); when it changes files by a command of its
own that names none (a script), the file of the task written last while
the command ran. A picture pasted (Ctrl+V), files dropped on the chat or
chosen by the paperclip go with the next prompt: pictures in it, for agents
that take them, the rest written into the worktree's `.ideae/in/` and named
in the prompt. Its plan is over the tab, as every agent's
(docs/features.md, Plans and their steps); a question's or a subagent's is over
its own chat while it is at it. Under the prompt the bulb is how hard
it thinks, the shield who answers its permission questions.

A file the agent names (`src/main.rs:2`, a path in its text, on a step, over
a diff) opens at its line. A code block has a copy of it alone, and **Run**
when it is a shell's: in a new terminal of the task. An answer has **Copy**
under it; a prompt of yours, on hover, a copy, **Change** (into the input,
its pictures with it) and the files to go back to. Commands, outputs, diffs
and thoughts are selected with the mouse. Ctrl+F marks the words it finds
and opens the step they are in.

**Checkpoints.** Before each prompt the task's files are kept as a git
tree (untracked files too, not ignored ones nor any over 16 MB; the index
is not touched). Hovering a prompt shows **↺ 3 files**, those that changed
since it, and nothing when none did: what would change is listed first, then the files go back, and a note in the
chat has **Undo**. Only the files change: the conversation and what is
staged stay, and the agent is not told. They are kept by refs under
`refs/ideae/checkpoints/`, the last 50 of a chat, and dropped with its
worktree or when another agent takes the task.

**Review in Changes** on a tool call's diff opens that change in the
Changes tab beside the chat, where it is staged or reverted whole or in
parts.

**ideae's tools.** A chat agent, and Claude Code and OpenCode in a task's
terminal (`--mcp-config`, and `mcp` in the config given for the session; the
token in the terminal's variables, not on the command line), is given ideae as an MCP server (`ideae --mcp`), for its
own task alone: `open_files` (the files open in
the editor, the one in front with its cursor and selection, those not
saved), `diagnostics` (what the language servers report for a file of
the worktree or for the open ones), `run_check` (the project's check,
run as after a turn, the user's trust of a `.ideae.toml` asked first),
`databases` and `run_sql` (the connections the user opened to agents, and a
statement that reads run on one once the user has seen it and said Run; see
[databases](databases.md#agents)), and questions for the task's language servers: `definition`, `references`,
`hover` (a file, a line and the name on it) and `symbols` (names the
project declares), and `present_files`. Those start the task's server when it sleeps, keep it
from sleeping while the agent asks, and wait out its indexing rather
than answer nothing: the agent needs no language server of its own. It
asks the window over a socket of the app, with a token made for its
worktree: another task's agent cannot ask about this one. With no window
open it says so. Claude Code or OpenCode in a terminal of this machine's daemon
reaches it over HTTP instead: one server in the daemon for all such
agents, on a loopback port, its URL and headers (the port, the worktree,
its token) filled in by the agent from the terminal's variables, so no
process runs beside each agent. It refuses a request without the
worktree's token and any a browser's page sends. Other agents, chat
agents, agents on another machine and terminals in the window (no daemon,
Windows) run `ideae --mcp`.

**Results.** What an agent makes for you rather than for the code (a
report, a mockup, a screenshot, a table) goes in the task's `.ideae/out/`,
as ideae's MCP server tells it. Git does not see that folder: a line
`/.ideae/` in the repository's own `info/exclude` (shared by its
worktrees, no file of the repository changed), written when the agent
starts. `present_files` shows such files under the task in the sidebar
(as a tab kept there, marked the agent's) and opens the first when you are
looking at the task. What the agent wrote there in a turn without calling it
is found at the turn's end (with the window closed, when its task opens) and
listed under one folded row of them all, "▸ 4 results" (the latest 50), not opened; × on that
row takes them all away, the files stay. A paused task shows none of its
kept tabs: they are back when it goes on. The approved plans ideae keeps there
are the Plan panel's, not listed. One elsewhere (`/tmp`) is copied into `.ideae/out/` first, a file of
the repository is shown where it is. The folder goes into the task's
archive and comes back with a restore.

**Keys.** When it asks, with the prompt empty: **Y** allows, **A** allows
always, **N** declines (the letters are on the buttons). **Esc** stops its
turn. **↑** in an empty prompt brings back the last one. **Ctrl+F** looks
through the conversation (Enter, Shift+Enter go through what it found).

**Status** is what the agent says, not guessed: working, asking, done,
ended, as Claude Code's hooks tell it for a terminal agent. The agent reads
a file open with unsaved edits as it is in the editor.

**Continue with another agent** between a chat and a terminal of the same
agent (Claude Code, OpenCode, with the same config folder) goes on with
the same session: the conversation is the agent's own, shown again in the
chat. If it cannot be loaded, the new session is told where the work
stands, as for another agent.

**Sessions.** The app keeps the conversation (in `acp/` next to its state),
so a task shows it again after a restart without the agent's replay, and
resumes the agent's session when it can load one; an archive keeps it too.
A chat agent with nothing to do, in a task out of view for a while
(Settings → Agents → Chat agents; 30 minutes unless set, 0 for never), is
stopped to free its memory, and starts again with its conversation when the
task is shown.

**Away from the window.** A chat agent goes on working when the window
closes; a question it asks then is a desktop notification, and waits for
you, or is declined after a time set (Settings → Agents → Chat agents).
Its **Log** (under the prompt) is what it wrote on its error stream. A
context nearly full shows in the warning's color. An agent left running
through an update of the app may not answer what came with it: the chat
says so, with a Restart; **⋯** → Restart the agent does it at any time.

**What it used.** Under the chat: the tokens in its context, how many fit,
and what the session cost (`10k / 1M · $0.03`; under a cent it is
`<$0.01`). The pointer over it, or over the agent's tab, tells the rest: the
model, the last turn's and the session's tokens, those of the cache apart,
the cost as the agent estimates it, with what Auto's checks of commands cost.
What an agent does not tell is not
there; a cost of $0 is a free model or a price the agent does not know, so
no price is shown. A turn cut short (the model's limit of tokens or of
requests, a refusal) says so in the chat. Insights counts chat agents'
tokens by day and model too, where the agent keeps no transcript that is
read already.

**Cost.** A chat profile can have a **daily limit** in dollars: once its
sessions cost that much today (UTC), as the agent reports its cost
(Claude Code's adapter does), the turn stops and no prompt is sent until
the limit is raised or the day ends. An agent that tells its cost only as
its turn ends is stopped after that turn, not in it; one that tells none, $0
or another currency is not stopped at all, and its chat says so. It is counted in `spend.json` next to
the state, by what each session grew, so a run with no window open counts.

**When it goes wrong.** An agent that ends in the middle of its turn is
started again once a minute at most, going on with its session; the chat
says why it ended. One whose program is not there says what it needs
(Node.js for `npx`, uv for `uvx`); one that does not answer in 3 minutes is
stopped (the first start through `npx` or `uvx` downloads it, and says
so). The kept conversation is replaced whole on disk, never half-written,
and written anew when it grows.

The agent runs under a small host process of the app (`ideae --acp-host`),
which speaks ACP with it and keeps the thread; with the daemon, the host is
one of its sessions, so the agent goes on working when the window closes,
and a daemon of a newer build takes it over without stopping it. Without
the daemon (Windows) the host is a thread of the window.

**Claude Code as a chat** runs Anthropic's adapter with
`--hide-claude-auth`: an app may not offer a claude.ai plan's login to an
agent built on the Agent SDK, so it runs on an API key (the profile
editor's **API key**, kept sealed as `ANTHROPIC_API_KEY`, or a gateway).
Codex's adapter and Gemini get the same field (`OPENAI_API_KEY`,
`GEMINI_API_KEY`). A Claude plan is used
by the terminal profile, as before.

## ideae's own agent

A small coding agent built into ideae, optional: it talks to a model's API
itself, so there is nothing to install and no process beside the chat's
host. Claude Code and Codex stay the way to use a subscription, OpenCode
the one with plugins. It shows as any chat agent does, and all of the above
holds for it.

**Connecting a model.** Settings → Agents → **Use ideae's agent…** (on the
card shown where no agent is installed too): the provider, its key, **Check** (asks for its list of models, which costs
nothing), the model. One profile is one connection; two are two profiles.
It is in the lists of agents beside the others, as `ideae · Ollama`.

| Source | What it needs |
| --- | --- |
| DeepSeek, Z.ai (GLM), Moonshot (Kimi), Alibaba (Qwen), MiniMax, OpenRouter, OpenAI, Anthropic, Google, xAI, Mistral, Groq | a key paid by the token |
| Ollama, LM Studio, llama.cpp, vLLM | the server's address (its usual one is filled in); how much the model holds is asked of the server |
| the other providers of [models.dev](https://models.dev) that speak these APIs | a key |
| **Your own address…** | an address, the API it speaks (OpenAI's chat or responses, Anthropic's), a key if it wants one |

Claude is asked through Anthropic's Messages API, GPT through OpenAI's
Responses API, the rest through what each documents. How a model is told
how hard to think, given back what it thought, and what it refuses differs
by provider; what one is not known to take and refuses is left out from
then on.

- **Not subscriptions.** The GLM Coding Plan's, Kimi Code's and a claude.ai
  plan's terms name the programs they are for; this is not one. A key paid
  by the token is.
- **Tried live** through Ollama alone (DeepSeek Flash in its cloud), not with
  a key of each provider: the requests follow their documentation and are
  tested against a stand-in server.
- The key is kept sealed as other keys are, or printed by a command
  (`$(pass show deepseek)`), run on this machine. It goes to the chat's host
  alone: the commands the agent runs do not see it. A task on another machine
  has its host there: the key goes to it over ssh, for as long as it runs,
  and is written nowhere there. What your own shell exports (an
  `OPENAI_API_KEY` of yours) the commands do see, as any agent's do. A key
  refused is asked for in the chat. One given for an address is not sent to
  another. **Check** asks from this machine, a task from its own.
- What each model holds and costs comes from the provider where it says, else
  from models.dev's list: one comes with the app, and a newer is fetched, once
  a day at most, when a model is connected or a chat of this agent starts.
  Nothing of yours is sent for it. A model of Ollama's cloud used through your
  own Ollama (`…:cloud`) is counted at the cloud's prices, twice as much for
  DeepSeek's at its peak (weekdays, 12:00 to 18:00 UTC); what is taken from
  your plan's balance is that. One that runs on your machine has no price.

**What it does.** Four tools: read, edit, write and shell, and
[ideae's own](#chat-agents-acp) (the language servers, the check, the
databases…) asked with no process between. It reads the project's
`AGENTS.md`, else `CLAUDE.md`, yours for all projects, and lists the skills
in `.agents/skills` and `.claude/skills`. Permissions are ideae's, on Auto at
first. The model, and how hard it thinks, can be changed between turns. A
conversation that no longer fits is summed up and goes on (`/compact` does it
now); a model that holds little is told less of the rules and of what it
reads. Pictures are left out, and the chat says so, for a model that takes
none. An overload or a cut connection is tried again; a call repeated over
and over is stopped.

**Told in the midst of a turn.** A prompt that waits has **Tell it now**
beside *Send now*: it goes into the turn at work, heard at its next step, and
nothing is stopped. Until it is heard it stays over the input; then it is in
the conversation where it was. A turn stopped before that leaves it waiting.

**Edit from here**, on a prompt of yours: it is back in the input, and sent
in its own place. The agent forgets its answer and all that came after;
the files go back as they were before it too, if you tick that, and a note
with **Undo** says which. Esc leaves
the conversation as it is.

`scripts/compare-agents.py` runs it beside OpenCode on the same tasks and the
same model, each result checked by a script.

## What you repeat

A prompt you send a task's agent or one of its questions (a Claude Code
agent's, by its hook; a chat agent's, from its input) is compared with what
you sent in the project's other tasks. A task is counted once with its
variants and its questions. Said in three other tasks on two days, it is
offered over the tab of the agent you said it to: "You wrote this in 3
other tasks since Tue 2 Dec: keep it as a rule?". In a chat it is offered
before you send it, half a second after you stop typing.

How it is kept is told by its shape, with no model asked: a **rule** if
nothing in it changes from task to task and it reads as a standing
instruction ("never", "before", "always", "не", …); a **skill** if it is a
procedure (two or more steps in a list, or 60 words or more); else a
**snippet**, its changing parts made `$1`…`$n`. That kind is offered first,
the others after it:

- **In CLAUDE.md…** (AGENTS.md for an agent that reads that) adds the rule
  at the end of the task's worktree's file, where it is reviewed and
  committed with the task; **My rule…** to your own file of that agent
  (`~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`,
  `~/.config/opencode/AGENTS.md`). Either shows the rule to word and the
  file's end with it before anything is written.
- **Skill…** opens `.claude/skills/<name>/SKILL.md` of the worktree
  (`.agents/skills/` for other agents) in the editor, unsaved: its name and
  description up front as Claude Code reads them, the prompt after. The
  name is made of its words; a folder that is there already is never
  written over, the next name is taken. It is written when you save it.
- **Snippet…** shows the snippet to word, its name, and where it goes: your
  Settings (every project), the project's space, the project alone, or the
  team's `.ideae.toml` in the worktree, under `[prompts]`, reviewed and
  committed with the task. What is written is shown before.

**Not again** keeps it, and what is like it, from being offered.

Nothing of a prompt's text is kept: only hashes of its runs of three
words, with its task and day, by project, in `prompts/` beside the state.
Code, links, paths and numbers are left out before, so "fix #12" and "fix
#14" are one; commands (`/compact`), prompts under eight words or over 4000
characters, prompts ideae sends itself (`[Sent by ideae, not typed: …]`)
and what ideae put in the input (a new task's prompt, a ticket's, a review
asked, a failed check, a question an agent asked, a snippet inserted) are
not counted. What is kept already is not offered: the worktree's CLAUDE.md
or AGENTS.md, a snippet that applies to the project, a skill in the
worktree's `.claude/skills` or `.agents/skills`, or yours in
`~/.claude/skills` or `~/.agents/skills`. Settings → Agents → "Offer to
keep what you repeat" turns it off.

### Snippets

Prompts kept to insert again, for any agent. **Insert snippet…** in the
palette lists those of the task's project and puts the one chosen into its
agent's input, to finish and send; its `$1`…`$n` are asked first, and one
left empty (or **Leave them to fill**) stays in the text. The new-task
dialog has **Insert snippet ▾** under its prompt. They come in layers, as
other settings do: Settings → Agents → Snippets, a space's and a project's
settings (each lists those under it, to change or turn off there), and a
team's `.ideae.toml`:

```toml
[prompts]
review-checklist = "Review $1 for the migrations, the error paths and the tests"
```

A layer's snippet of a name another has replaces it there; one of empty
text takes it out. The team's are read from the main checkout, as the rest
of its `.ideae.toml` is.

## Keys

A profile's variables whose names say they are secrets (`…_KEY`,
`…_TOKEN`, `…SECRET…`, `…PASSWORD…`) are not kept in the state: their
values go to `secrets.json` next to it, readable by you alone, each sealed
(ChaCha20-Poly1305) with a key made from this machine's id, your user and a
random salt. A copy of the file elsewhere opens nothing; on this machine it
is no vault, which no store is against an agent handed the key anyway. No
keyring is asked, so no password dialog shows. The profile editor shows
them masked; leave the mask to keep one. A value `$(pass show anthropic)`
is a command run when the agent starts, for a password manager.

## Quick questions

Commit messages ("✦ Write") and the variants' judge ask one question and
want one answer. Settings → Agents → "Agent for quick questions" says which
profile answers (the default one unless chosen): `claude -p`, `codex exec`,
`opencode run`, or ideae's own agent, which asks the model at once. Any other program cannot be asked that way.

## What each kind can do

| | Claude Code, Z.ai GLM (its own adapter, glm.rs) | Codex | OpenCode | Kimi Code | Antigravity | Any other |
| --- | --- | --- | --- | --- | --- | --- |
| Status | hooks (`--settings`) | turn end by `notify`; approvals as terminal notifications; work guessed | plugin events | its hooks, added when asked; else guessed | turn end by its hooks, added when asked; else guessed | guessed |
| Session id chosen by the app | yes | no, learned | no, learned | no, learned by its hooks | no, learned by its hooks | — |
| Resume | `--resume <id>` | `codex resume <id>` | `--session <id>` | `--session <id>`; else the worktree's latest | `--conversation <id>`; else the worktree's latest | — |
| Variants run unasked | `--permission-mode auto` | `--sandbox workspace-write --ask-for-approval never` | `--auto` | `--yolo` (still asks what is risky) | `--mode auto` (its sandbox) | as typed |
| Tokens and context | transcript | rollout file (`$CODEX_HOME/sessions`) | told by the plugin | — | — | — |
| One question | `claude -p` | `codex exec -` | `opencode run` | — | — | — |
| Subagents | hooks, their transcripts | spawned threads' rollouts, their turn ends by `notify` | plugin events; it writes their transcripts | — | — | — |
| Archived sessions | transcript and subagents | rollout file | its database, left as it is | its folder, left as it is | its folder, left as it is | — |

Nothing of an agent's own configuration is written. Claude Code gets its
hooks from a `--settings` file the app writes in its runtime folder (on macOS
next to its state: the system empties the temporary folder); Codex
its `notify` through `-c` for the session; OpenCode a plugin in the
same folder, added with `OPENCODE_CONFIG_CONTENT` (a profile that sets that
variable itself keeps it, and then reports nothing). The one thing put in
an agent's own folder is a restored task's session files, where it keeps
its sessions (a new file next to the others, none replaced).

**OpenCode 1.x and 2.x** both work, with the command written as 1.x takes
it: `opencode -m provider/model --agent plan`. The app starts it through
itself (`ideae --opencode …`, `ideae-server --opencode …` on another
machine), which asks the program its version there and puts the command as a
2.x does:

- `--standalone`: a server of the task's own, which ends with the task's
  terminal. The background service 2.x otherwise shares among its windows
  knows neither the task nor the plugin; yours is not used and not stopped.
  A `--server` or `--standalone` in your command stands, and with a server
  of your own the app is told nothing. Each agent takes more memory for it
  (some 300 MB).
  OpenCode is found in a longer command too: the last of several
  (`cd x && opencode`), behind a program that starts it (`env`, `nice`,
  `bunx`, `npx`, `mise` and the like), or by an alias or a function of your
  bash, zsh or fish. An alias named as a program that is there is not used:
  put what it adds in the profile's command. A group or a loop
  (`(cd x; opencode)`) is run as it is, on the shared service of a 2.x.
- the model and the agent, which 2.x's window has no flags for, in the
  config given for the session (`model`, `default_agent`). An agent with a
  model of its own in your config keeps that one.
- a copy of a session (a question that starts from the main thread's) made
  by its API first.
- its todo list, off by default in 2.x, on (`OPENCODE_FLAGS=todo`; `-todo`
  in yours keeps it off): the task's plan is read from it.

A 2.x's subagents always work in the background: the turn that started them
ends, and the task waits for them. On Windows this has not been tried live.

Of a 2.x the task shows the command or file it is at, a provider asked
again, and a turn stopped by an error (no credit, a wrong key, no network) as
waiting for you, with the error, not as done. A 1.x tells of its turns,
questions, plan and subagents, not of each tool nor of errors. For the
tokens, the context and the cost, the plugin writes what each answer used,
and what was said, to `opencode-children/` in the same folder; files not
written to for two weeks are deleted. A cost of 0 is not shown: OpenCode
says so of a model it has no price for too.

**Codex has not been tried live**: its adapter follows its source code
(openai/codex `codex-rs/`), and the tests run a stand-in that behaves as
that code says. Kimi Code's and Antigravity's follow their documentation.
The profile editor says so.

Kimi Code and Antigravity read hooks from their own files alone
(`config.toml` in `KIMI_CODE_HOME`, `~/.gemini/config/hooks.json`). The app
asks before it puts its own there: once a run, for a terminal profile of
one of them on this machine (Add, Not now, Don't ask again), and the
profile editor's **ideae's hooks** adds or removes them at any time. Only
ideae's entries change: the rest of the file stays as it was, and a copy of
it before the first change is kept beside it (`….before-ideae`). The hooks
run `agent-hook` in the app's data folder, a script written again at each
start with where the app is; outside a task of this app (a release and a
debug build each have theirs) it ends at once. With them Kimi Code tells
when it works, asks for permission and is done, and its session id, which
a restart resumes; Antigravity tells its conversation id and a turn's end,
its questions still read from its terminal. Without them, in a terminal
their status is guessed and a task goes on with the latest session of its
worktree; as chats (`kimi acp`, `agy acp`) they tell it all. Either way
they answer no one-shot questions: they take a prompt as an argument only.
Not on Windows yet, nor for a task on another machine.

### Guessed status

An agent that reports nothing (or, like Codex, only a turn's end) is watched
in its terminal: writing for two seconds with nobody typing is work, five
quiet seconds after that is done, a bell or a desktop notification it asks
for (OSC 9 / 777) is done, or a question when its words say so. The row's
tooltip says when a status is guessed. Text for such an agent's prompt goes
in once its terminal has been quiet a moment after it started.

## Insights

**Insights…** (a project's menu, or the palette) reads its agents' past
sessions together: Claude Code's transcripts of the project's checkout, its
tasks' worktrees and the worktrees beside it of tasks gone, the latest 300.
What stands out comes as a card with its numbers and an example, and one
thing to do: **Make a task…** opens a new task with its prompt written, to
change before it starts; **Hide** keeps it from showing again. Nothing is
applied by itself. Shown are:

- a command that fails again and again: 3 failures or more, in at least 8%
  of its runs and 2 sessions, with the error line seen most and the next run
  of it that worked (a run you or a permission rule refused is no failure);
- a result of 50,000 characters or more, asked for in 2 sessions;
- the same call 3 times in a row, in 2 sessions;
- a file changed 5 times or more over 3 sessions: worth describing in
  CLAUDE.md for the next agent.

The sessions are read in the background when Insights opens, each from where
it was read last (a transcript that only grew is read on, one rewritten
again from its start), into `insights/` beside the state. No prompt's text
is kept; a command or an error line is kept short, what looks like a key or
a password masked.
