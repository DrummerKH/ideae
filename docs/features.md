# What ideae does

## Projects and tasks

Add a repository, start a task from a title. The title becomes a branch
(`DEV-123 Fix login` gives `DEV-123_fixLogin`, any other text a slug with a
random suffix). The task gets a worktree in `<repo>.worktrees/<branch>`,
branched from the remote's default branch, with the main checkout's ignored
`.env*` files copied in. A branch of that name on origin (a colleague's, or
yours from another machine) is the task's start instead: its commits, the
local branch following it, as `git checkout` does; a second branch of its
name beside it could be pushed only over it. New task says so under the
title, in a line of its own, with who made its last commit and when, and
names origin's other branches of the title's key; **Review instead…** there
opens Review… on it, for a colleague's work. A branch of the name here with
no task is taken as it is; a task already on it keeps it, and the new one is
refused. origin is asked once, while the title is typed: Create finds its
answer there, and fetches the default branch only when origin's has moved
since it was last fetched.

What the agent should see goes with the task: an image pasted into New task
(a screenshot of the bug), files dropped on it from a file manager, copied
there or chosen with the paper clip, and the pictures of the ticket its title
names, read with your token ([integrations](integrations.md)). They are written into the worktree's
`.ideae/in/`, out of git, once it is made, and the prompt names them by their
paths; with no prompt, the agent is told to look at them. A project's [settings](services.md) can install
what it needs there, check the agent's work after each turn and clean up
when the task goes.

**Review…** (a project's menu, and File) makes a task to review a
colleague's work: the requests open now (GitHub's pull requests, GitLab's
merge requests), those asking your review first and yours last, then the
branches of origin no request is of, narrowed as you type. The task is on
its branch, following origin's (a request's head is fetched, a fork's too),
named after it (a request by its title alone) and marked a review in the
list; it first opens with Changes on its branch,
a tab behind its agent's (Settings → Tasks puts it in the column beside, for
a wide window); a branch gone from origin
since it was listed makes none. Its prompt is shown to change before it
goes: the review asked, the ticket its branch or title names (one a tracker
set up owns), "Do not push.", and how to review: the whole diff and what it
touches, one concern at a time, each finding tried (the code that would
prevent it read, the check or a throwaway test run) before it is kept, the
repository left as it was. **How** picks the way: **Thorough** (at first)
is that; **Quick**, a read of the diff and the findings that plainly hold,
for a small change. A team's own method goes in its `.ideae.toml`
(`[project] review = "…"`) and is told in place of ideae's when thorough.
How to review (Settings → Tasks, a space's, the team's or a project's) can
instead start with `skill:<name>` and what to tell it: a skill of the
agent's that reviews. Where the agent has it, it is the way at first:
Claude Code's (and GLM's) in the repository's `.claude/skills` or
`.claude/commands` as its main checkout has them (the agent runs it as the
branch reviewed has it, which may lack it or change it), or in those of
its configuration (`CLAUDE_CONFIG_DIR`, else `~/.claude`); another agent's
in `.agents/skills`, the repository's or yours; read on the project's host
for one on another machine. It is called by its folder's name, on one
line: what How to review tells it first, as its arguments, then what is
reviewed (`/name … Review PR #12 (…). Do not push.`), and a request to leave
the repository as it was and to put its findings on their lines with
report_findings too; named in words for another agent and for a skill only
the agent may call. One Claude Code may have built in or from a plugin,
not among those files, is called as it stands, which Review… says (in
warning colours for a name it does not know); one another agent has not is
said, and ideae's method stands with what was to be told. Review waits for
the agent's skills to be read. The agent's other skills whose names say
they review are offered beside; another agent chosen has its own read.
Choosing another row or way
changes what choosing wrote, not what you wrote, and a prompt that names
another request is said so. It is sent as it stands. What has a task (a
request by its link) is switched to instead. Push in a review, and Create
PR, ask first: the branch is someone else's. What is pushed to a branch
following origin's is fetched with the request's state, and the branch bar offers **Review again ↓N**: the
new commits brought in (after a force-push, the branch moved onto them, the
old ones not brought back) and a review of what they change (`git diff
old..new`) sent to the agent (when its turn ends, if it is busy), with the
agent's findings still in Changes: it says whether the new commits deal
with them and reports only what is new. Changes in a
review has **Mark reviewed**: read to here. Then **Since review (N)** shows
what the branch got after that commit and nothing of before, nor what it
took in since from its base, merged in or rebased onto (with git 2.38 or
later; an older git shows that as the branch's, and so does Since review once
the base took in the branch's own work after the mark). Another branch merged
in is the branch's, as its request shows it, and so is how a merge's conflict
was resolved. Its files are read as HEAD has them, nothing in it reverted or
staged; Viewed and the review keys as in the other diffs. Review again fetches
the base too, marks the review where the branch was when nothing was marked,
and turns Changes to what came. The mark is a ref of the repository
(`refs/ideae/checkpoints/reviewed-<branch>/mark`): it outlives a restart,
keeps the commit read to after a force-push dropped it from the branch, and
goes with the task. Its request merged or closed
offers to archive it; archived and restored, it is a review still, unmarked. A task's
menu (and the Task menu, the palette) has **Mark as Review** for a colleague's
branch made a task of otherwise, and **Unmark as Review** to take the mark off.

The agent puts the findings that hold on their lines with ideae's
`report_findings`: review comments in Changes (marked the agent's, with how
much each matters), to read, change or drop as your own. **Post review…** in
Changes (a task whose request is open) posts them on the request in one go,
with a text and a verdict you click: Comment, Request changes or Approve,
never chosen for you. Those on lines of the request's diff go on their lines
of its last commit (fetched when not here), one on removed lines on that
line of the old side when the request's base has its text there; the
others are told in the text. The worktree must be at that commit, the
commented files without changes of their own: with new commits pushed
since, Review again comes first. GitHub takes it as one review; GitLab as a
discussion on each line, the text as a note (Request changes said in it:
GitLab has none) and an approval. Posted, they leave Changes and come back
as the request's threads.

A prompt written with the title is sent once the agent is up; with
Settings → Tasks → "Send the prompt at once" off, it waits in the agent's
input for you to finish and send.

What a button hands the agent whole (review comments from Changes, PR
feedback, a conflict to resolve, Review again, what is picked on a page or its
errors) is sent: at once, or when its turn ends if it is busy. Only an agent
not up yet gets it in its input, for you to send. Code sent from the editor
and a snippet stay in the input, to add your question to.

Worktrees made outside the app show up as tasks too. Those an agent made for
itself (Claude Code's subagents in `.claude/worktrees/`, a try in a temporary
folder, or one its Claude Code made anywhere with `git worktree add`, which
its hook tells) are folded under the task they came from, with the commits and
changes they hold, and open with a shell, not an agent.

The main thread is the repository's own checkout, meant to be on its default
branch. When it is on another one (left there weeks ago, or switched in a
terminal), a line above its tabs says so and offers the fix: **Switch to
main** when the remote's main already has all of the branch (merged,
squashed or rebased; the branch is deleted, main brought up to date), or
**Move … to a task** when it holds work of its own: a worktree for it, with
what was not committed yet, and the main checkout back on main. **Keep … here**
stops it for that branch.

Projects, tasks, open tabs, cursor lines and open folders survive a restart
(`~/.local/share/ideae/state.json`). A task that is done is archived, not
deleted: see below.

A Jira link pasted as the title (`…/browse/DEV-123`) becomes its key, and
the agent is told to read the issue (the link with it); a prompt the dialog
filled in and you left as it was is sent at once. After the agent's first
turn, the task gets a title from what it said (`DEV-123 Fix login`). The
branch keeps the key: ideae renames no branch under an agent at work, and
how a project names its branches is for its agent (its CLAUDE.md) or you. A
Linear link has the issue's title in it: the task and its branch are named
from it at once (`ENG-123_fixTheLoginForm`).

A task keeps its tickets and links; its key is a mark on its row that opens
it. Which tracker a key is of, and settings for a space or a project of its
own: [integrations](integrations.md).

## Chats of no project

Not all work starts in a repository: a ticket to understand, a script for
once, a question about another service. **New chat** (the speech bubble at
the top of the sidebar, the palette's "New chat", or "No project: a chat" in
the new task's dialog) starts an agent in a folder of its own, listed under
**NO PROJECT** above the projects while there are any. It is named after its
agent's first turn unless you gave it a title. A chat is a task of a
project the list does not show: a git repository beside the state
(`chats/`, its worktrees in `chats.worktrees/`) made on the first chat, so
its agent, terminals, Files, Web tabs, results and questions work as a
task's do, and Archive and Restore too. It has no branch line, no commit
box and no variants; Changes lists the files it made.

A chat is of the space it was started in and shows there and in All; one
started in All shows in All alone. Its menu puts it into another space.

**To a project…**, over its tabs, takes it into a project of this machine:

- **A new task**: a worktree on a new branch, its agent the chat's, going on
  with the whole conversation (its session carried there, as a question
  becomes a task);
- **A question in its main checkout**: beside the project's agent, the
  chat's agent going on there as a question (its conversation forked), to
  be made a task later if it grows.

Its files can go along, copied into `.ideae/out/<chat>/` there, which git
leaves out; its agent is told where they are. The chat is archived then,
its row in Archived… saying where it went.

## Projects on another machine

A repository on a server or another computer, reached by ssh as a terminal
reaches it (keys, `~/.ssh/config`): **Add project → On another machine…**
(the machine, its port, the repository there, and a machine on the way if
there is one; or a whole address in the first field, `me@box:/home/me/project`
or `ssh://me@box:2222/home/me/project`), or
`ideae ssh://me@box/home/me/project`. The dialog says how it reads what is
typed, and stays open saying what went wrong, in words, until the project
is added. A host not reached says so beside its projects; a click tries
again. A machine this one cannot reach, or
has no key for, is reached through one that can, with that one's keys,
`~/.ssh/config` and known hosts: `me@hub>me@mac:/Users/me/project` (a
server at home: only its port need be open to the outside, the other is
reached from it). That one asks nothing on the way: the other takes its
key, not a password, and is a host it has met (`ssh me@mac` from it once).
ideae puts a small `ideae-server` of
its own version there (static, for Linux x86_64 and aarch64 and macOS; no
network needed there) and its tasks run there: their worktrees, agents and
terminals, git, the changes and the files you open and save. The agents
report as local ones do and go on while the window is closed or the link is
down; the window dials again on its own. Exit ends those this window
started there, and not the others: those another window shows (a second
computer of yours at work on that machine) or that machine's own ideae
started (its window closed with × leaves them running). They run in that user's own ideae daemon there, the one that
machine's own ideae runs its tasks in too, and the tasks themselves are that
machine's: their titles, notes, links, questions and review notes are kept
there, shared with its own ideae's window (a task renamed at that machine's
desk is renamed here), and this computer keeps no more of them than its
tabs. The projects of that machine this window does not show (made at its
desk, or removed here, where they are only no longer shown) are offered
below the projects: **box: 3 more projects ▾**, each to show, or all. Its tasks run that machine's agents
(the profiles its own ideae has, their commands and keys being its): its
default agent, else the one of the same name as this computer's; a
machine with none of its own (a server no ideae of its own runs on) runs
this computer's. An ideae-server there that a newer window cannot
speak with is replaced, unless another window is at work on it: then the
window says why it cannot connect. That machine's own ideae is never
replaced from here: one too old for this window is to be updated there.

Its files are watched there, and a change shows as a local one does. Pull
requests are asked of GitHub here, with your sign-in (`gh`), of the
repository its origin there names: their state, checks and comments in
the sidebar, and **PR** pushes there and opens one here. Its archive (Archive,
Defer) is made and kept there, with what was nowhere else; here only what
the archived list shows of it, and Restore makes its worktree there again.

Variants are made there too, from one commit. Its language servers run
there, those its login shell finds (rust-analyzer, gopls…, installed there),
and answer for its files as for a local task's.

Its `.ideae.toml` is read there: setup, check and teardown run there,
`[task] copy` copies there and `clone` clones there, by the ideae-server
on that machine.

What ssh asks (a password, a key's passphrase, a host it has not met) is
asked in the window, once a link: kept nowhere, it is asked again only when
the link is made anew. Exit closes ssh's links too.

The Run panel starts its services there and tells the ports its processes
listen on there; a Web tab opens such an address (`localhost:3000` there)
through ssh, forwarded to the same port here when that one is free. The
host's sshd must allow forwarding (`AllowTcpForwarding`, on by default but
on Alpine).

Chat agents (ACP) run there too: their host is the ideae-server there, the
agent started by the login shell there, its conversation kept there.

Its agents there have ideae's MCP tools as local ones do (the open files,
the language servers' problems and answers, the check, questions and tasks
for other agents, tickets): their server is the ideae-server there, which
asks the window through its socket reached there by ssh, a socket of yours
alone there; the files they name are those there.

With **Agents on other machines drive Chrome here** on (Settings →
Browser, or a space or a project of machines whose root you trust; off at
first, never a team's file's to say), its agents there drive its Web tabs
as a local task's do: IDEAE_BROWSER_CDP names the same port there, which
ssh carries back to the task's Chrome here while the task is open. That port
lets through only your user's processes there; another user's is closed
unanswered (its root can still reach it: only for machines whose root you
trust).

## A repository cloned

**Add project → Clone a repository…** lists your repositories on a code
host you are signed in to: those your integrations set up (GitHub
Enterprise, a GitLab of your own), then github.com and gitlab.com, through
`gh` and `glab` as you signed in to them. Yours, your organizations' and
those you work on, the last pushed first; words typed narrow the list, and
the one they leave is the one cloned. A path there (`owner/repo`) or any
address (`https://…`, `git@host:…`, a folder on disk) typed goes as it is.
It goes into a folder of its name, in the folder most of your projects
are in unless another is chosen: the others your projects are in are a
click away under it, any other is typed or chosen. A hosted one is cloned by its CLI (its protocol, its
credentials; gh adds a fork's upstream), an address by git; what ssh asks
is asked in the window. Cloned, it is a project, its main thread open; the
dialog closed meanwhile, the clone goes on and the project comes when it is
done.

## Pause, archive, restore

A task's menu ends with **Pause** and **Archive**. Pause stops its agent,
terminals and servers and runs the project's teardown; the task goes from the
list to its project's **Paused** line, folded under the project's tasks with
the one last worked in first, and a click there starts it again, its agent
going on with its conversation, back in its place in the list (the main
checkout's Pause takes it out of the list, as before). A variant, a task
back from deferred, one an agent's worktree is under and one whose question
answered unread stay in the list. A task and those its agent started stay
together: they go under the Paused line, the started ones under it there too,
only when all of them would, placed by the one last worked in. One started
by the main checkout's agent or a variant's goes there on its own, as those
two never do. The list keeps the order tasks were made in, or dragged to; a star
does not move one up, it marks it ★ and lists it under Starred too. The fold
button over the list folds the projects where nothing is at work (an agent
working or asking, a task being made, the one in view) and closes the Paused
lines; again, it unfolds them all. **Tasks, reviews and questions apart**
(the sidebar's ⋯ menu, or Settings → Sidebar) lists a project's tasks under Tasks and its reviews under
Reviews, each head saying how many, and the open questions of the tasks not
in the list (the paused ones') under Questions; it is on at first in Air, off
in Classic. The search finds a task by each of its words in its title,
note, branch, links (a ticket's key and title), PR or prompt, and a task's
questions by their names, notes, what was asked and answered, closed ones
dimmed; a click on one opens it again.

**Note…** (a task's menu, a question's right click) keeps a few lines of
your own with it: who asked, the letter's sender, what was decided, tags
such as `#support`. The task's tooltip shows it, it is archived and restored
with the task, and both searches find it. A question keeps what it was
asked whole (a letter pasted, say) besides the name its agent gives it, and
a question made a task takes that and its note along. Closed questions are
kept as long as archived tasks (Settings → Tasks, 90 days at first), 100 of
a task at most; what a question was asked, its first 2,000 characters.

Archive is how a task ends when it is done, merged or not: one click, since
nothing is lost. The task is paused, then one file is written for it,
`archive/<project>/<branch>-<time>.tar.zst` next to the state
(`~/.local/share/ideae/archive`; `IDEAE_ARCHIVE_DIR` puts it elsewhere):

- `task.json`: title, prompt, project, branch, base and last commit, the
  PR, review comments not sent, what the agent said last, the agent's
  sessions with their profiles, the branch's commits, its links and note,
  dates, the version;
- the agent's session files (Claude Code's transcript and its subagents',
  Codex's rollout; OpenCode keeps its own in its database);
- work that exists nowhere else: commits on no remote and no other branch
  (a git bundle) and changes not committed, new files too (a binary patch);
- the task's results, its `.ideae/out/`, and the files it was given, its
  `.ideae/in/` (up to 64 MB a file, 256 MB in all each),
  put back there by a restore as old as they were, and the tabs shown under
  the task as they were: one taken away does not come back.

The task leaves the list at once; it comes back if its archive fails. The
file is read back before anything goes; only then the worktree and the
local branch are removed, the worktree moved aside in a moment and its
files (build output and all) deleted after. Remote branches are never touched. If the archive
cannot be written, nothing is removed and you are told. A project's menu
archives all of its tasks whose PR was merged at once.

**Delete remote branches of my merged PRs…** (a project's menu, shown when
there are some) lists the branches on origin left after a PR of yours was
merged (a colleague's branch is theirs to delete), each with a box, all on:
a branch goes when the latest merged PR of its name has its head in this
repository (not a fork) and its tip is the PR's head as merged (squash and
rebase merges) or is in the default branch and no newer than the merge. Not
listed: the default branch, a branch a task has checked out, one with an
open PR, one with commits since. One push deletes them, a
`git fetch --prune` follows; a branch origin refuses (protected) is said and
not offered again. The merged requests stay on GitHub or GitLab. Looked for
in the background with `gh` or `glab` every half hour, and when a task's PR is merged.

**From an archived task…** (a project's + and menu; "Archived tasks…" in the
command palette for all projects in the window; Recent tasks, Ctrl+E, once
something is typed, after the tasks there are) lists them with the
questions closed in the projects' tasks, newest first (All, Tasks or
Questions over the list, as last chosen), each with its note's first line.
The search finds each word in a field: title, note, prompt, tickets and
links, PR, branch, commits, what the agent said last, the date; for a
question, what was asked and answered. A row found by a word it does not
show says where: `prompt: …payment stuck, E-4012.`, the word marked. Note…
changes an archived task's note (kept in `memos.json` beside the archives,
the archive itself not written again); Open asks a closed question again,
its conversation going on. Restore takes the goal up
again: a new worktree from origin, as a new task is made, on the branch it
had (renamed by its agent or you, as the project names them; from its title
only when it had none), which you can change, or, when its PR is
still open, its branch fetched from origin. The commits on no remote are
cherry-picked onto it and the changes not committed applied, if you like;
what does not apply is kept in the worktree's git folder, and you and the
agent are told where. The agent's session files go back where it looks for
them for the new worktree, and it resumes that same session, first told
when the task was archived, what became of its PR, that main has moved on,
its commits then, and what came back. With Settings → Tasks → "Restore
with: A summary only", or when its agent can no longer resume it, a new
session starts, told the task, what was said last and the same news.

**Defer…** (a task's menu) is Archive for a task you will come back to,
as the week of crash reports after a release: it goes as Archive does,
and is kept, not cleaned up, until a day chosen then (a week to six
months, or not sure yet). On that day it comes back by itself, as Restore
does with what it offers first (from origin, or its PR's branch when that
is still open; the work on no remote applied), paused and out of view, marked "back from deferred" in the sidebar: its
project's setup runs and its agent is told what changed when you open it.
Archived tasks lists the deferred ones first, with their day; Day… changes
it, Archive makes one an archive like the others, Defer… defers an
archived one. A project removed from the list takes its deferred tasks
back to archives like the others.

The archive stays after a restore: archived again, the task replaces it,
unless it holds work the restored task did not get back. Delete one for
good from the list. Settings → Tasks deletes archives after a while (3
months by default; never, if you like), with their conversation and any
work in them that was never pushed.

A worktree an agent made for itself has **Remove** instead: its branch goes
too when everything on it is on a remote or another branch, else it stays
and you are told.

## Agent status

Claude Code runs with hooks passed through `--settings`; nothing is written
to `~/.claude` or the repository. Other agents (Codex, OpenCode, any program)
report what they can, and the rest is guessed from their terminal: see
[agents](agents.md) for profiles, sessions and what each kind of agent can
do. The sidebar shows working / needs input / done, and a desktop notification fires when a task out of view wants you.
A question Claude Code asks (AskUserQuestion) or a plan it waits to have
approved counts as needing you. Notifications carry the agent's last answer
or its question; Settings → General → "What the agent said, in
notifications" off, they say only Finished or Needs your answer.
The Changes and Files panels mark the file the agent is writing to and those
it wrote to since your last prompt.

An agent that goes round in circles (Claude Code making the same tool call
four times running, or two calls in turn three times each, within one turn)
is not stopped, since that may be meant: its row says `↻ round in circles: …`
with what it repeats, a notification says so, and a bar above its tab stops
its turn (as Esc) or lets it go on, not told again that turn.
Reading a background command's output again and a command with `sleep` in it
are waiting, not repeating.

Settings → Agents → "Agents out of view" stops a chat agent that has had
nothing to do in a task you have not opened for a while (30 minutes), to free
its memory; "Terminal agents too" does the same for Claude Code in a terminal.
Its tab and row say asleep, and opening the task resumes its session. It is
left running while it works or asks, while something of its own would end
with it (a command it runs in the background, a timer it set with
CronCreate or ScheduleWakeup, text typed into it since it last reported, a
message waiting for it), and when its session is not known or it does not
report its status.

Tasks of a project that changed the same files are marked by them in the
sidebar: `⇄ n`, the files in common, and `⚠ k` in red for those a merge of
the two would leave in conflict. The two are merged as they are now (what is
not committed too) in git's trees only, in the background, nothing in their
worktrees moving; `⇄` turns grey once it is known they merge cleanly. Its
tooltip lists the conflicting files first, then the rest, a folder of many
(translations, generated files) as one line with its count and two of its names.

By a task in the sidebar, a small dial shows how full its agent's context is
(yellow from three quarters, red from nine tenths; the numbers when the
pointer rests on the task). The window is the one the agent tells: Claude
Code's through its status line (ideae's command runs your own status line in
its place, so it still shows), Codex's in its session, a chat agent's with
its usage; for a session that has not told it, it is guessed from the model.
The title bar can show what all the agents took in the last 24 hours, and on
a Claude or ChatGPT plan how much of its 5-hour and weekly limits is used,
with when each starts again in the tooltip (Settings → General → Title bar).
A session that has used more than a limit you set is told of once
(Settings → Agents).

## Questions aside

**Ask a question…** (Ctrl+I, a project's +, the File menu and the command
palette, for the project in hand) is for something to find out, not to
change: it goes to an agent of its own in the main thread, beside the main
thread's agent, which goes on with what it was doing. No branch, no worktree,
no title to think of: its first line names it, and the agent for quick
questions gives it a shorter name when there is more. It runs where the main
thread is, told to change nothing unless asked (Claude Code asks before each
change, Codex has a read-only sandbox, OpenCode asks), which it may still do
with your leave: notes for thinking it over, say. A screenshot pasted or a
file dropped on its dialog goes with it, as with a new task, into the main
checkout's `.ideae/in/`: an image alone is a question, named after its file.

A question can start from what an agent of the project knows: **Context** in
its dialog is empty by default, or names any of them. An agent of the same kind
goes on from a copy of that conversation, which itself stays as it was; another
kind is pointed to its file to read.

Each open question is a row under the main thread, with what its agent does
(a double click renames it), and a tab with its mark, after the agent's, that
can be dragged among the others. One that asks you something or has answered
while you were elsewhere is in Needs you under its task, stays visible under a
folded project; the sidebar narrowed to a rail lists them too. Alt+Down goes to it, and its notification
opens it. The tab's × only hides it, the agent going on; its row
brings it back. **Close question** above the tab (or the row's ×) ends its
agent; **Closed questions…** in the project's + lists them, and one picked
goes on with its conversation. Recent tasks (Ctrl+E) lists the open ones
with the tasks, marked `?`, and the closed ones once something is typed, as
archived tasks. **Make a task** (above its tab) carries a question on in a
task of its own: a worktree and a branch named after it, its conversation
resumed there, and its agent told the files it wrote in the main thread, to
move them over. Asked while the main thread is not running,
only the question's agent starts, and the main thread's first tab waits with a
button (or Ctrl+1), through a restart too. Pausing the main thread stops its
questions' agents as well, saying first what that would cost one; their rows and
tabs stay, marked asleep, and opening one starts only that agent, its
conversation going on, or says so if it was not found. Questions come back after a restart, their agents running on
in the background. A question's agent with nothing to do for a while, its
tab not in front, stops (Settings → Tasks, 15 minutes): the row says asleep,
its tab keeps its place, and the agent resumes the conversation when it is
opened. An open one with no message for days (3), yours or its agent's, goes
to the closed ones, unless its answer was not read. Once a question was asked, every agent there is resumed by its own
session: the main thread's session, if its id was never told, is found when
the first question is asked.

## Tabs in the sidebar

**Show in sidebar** in a tab's menu (a file's, a page's) puts it under its
task in the sidebar, after its questions, with its icon: for a project whose
work is a `.sql` file or a page more than its agent. A click there brings
the task and that tab, opened again if it was closed; a click on the task
itself still goes to its agent. A mark after its name tells how a file's
last run went (statements of a `.sql`, requests of a `.http`): running,
failed, gone through. A file deleted or moved is struck through and says so
when clicked. Its ×, its menu or the tab's **Remove from sidebar** takes it
away. They are listed in the rail too, and in Recent tasks (Ctrl+E). They do
not make a project count as at work, and a folded project folds them.

The row marked as the one in view is that of the tab in the focused pane: a kept tab's
or a question's when one of those is, else the task's, whose line at its side
still says it is the task in view. An agent asleep for having nothing to do
wakes when its own tab comes to the front, not when its task is shown on a
file or a question; and what it did while another tab was in front waits in
Needs you, as for a task out of view.

A task with no agent running (paused, or none of its own) opens on the tab
it was left at, not on its agent's place.

## Agents that start agents

With Settings → Agents → "Agents may start agents" on (it is on at first; a
question starts at once and spends your subscription's limit or tokens like
any agent's turn; a change reaches agents started after), a task's agent can, through ideae's MCP server
(Claude Code gets it with the hooks), start other agents
and wait for what they say; off, it is not shown those tools at all:

- `ask_agent`: a subagent beside it, in the task's own worktree (what is not
  committed is there to be read), the same agent on the model its chat is on,
  from nothing or from a copy of the asking agent's conversation. It can only
  read, so it starts at once. It is a row under the task, "subagent", which
  goes once it has answered and you send the task's agent your next prompt; its
  chat stays among the closed questions. The step in the asking agent's chat is
  shown in a folded turn too, **Open** on it brings the subagent up.
- `start_task`: a task of its own, with a title and a prompt. You are asked
  first (Start / Decline), in Needs you and in a card over the asking agent's
  tab: that tab alone is held (its keys too, nothing typed goes to the agent),
  the rest of the window is yours, and a task out of view has that tab put in
  front for when you come to it; allowed, its worktree is made out of view, its
  agent sent the prompt, and it is listed under the task whose agent asked.
- `wait_for`: waits, a few minutes a call, for that agent to end its turn or
  ask you something, and gives what it said; `tell_agent` sends it more;
  `agent_changes` gives a task's commits and diff since it left the base, to
  review or take over its work.

A task's own agent starts others, four at work at once at most. A question's
agent you asked proposes tasks too (`start_task`, not `ask_agent`): they go
under its task, and it alone waits for them, tells them and reads their work.
A question an agent asked starts none, nor does the agent of a task another
agent started. A proposed
task waits in Needs you (Start / Decline) and is told of, nothing comes over
what you do; a started one is listed under the task whose agent asked, and
Pause or Archive of that task asks whether its tasks go too. Questions an
agent asks are its to read: they are not unread for you, their row says
whose, and only one that asks you something notifies. The ids are kept in
the state (the latest hundred).

### Other projects

An app and its server, say: a task's agent can work with another project
too, once you link the two. Its agent is shown only the projects linked with
its own, by name and what each project's **About, for agents** says (its own
settings, or the team's `.ideae.toml`), never their paths.

- `projects`: which it may work with. The first time a project's agent asks,
  you are asked over its tab: tick the projects of its space (all of them, in
  none), link the whole space, or keep them apart. Kept apart, it is not asked
  again; Ask again in the project's settings.
- `ask_agent` and `start_task` take `project`: a linked one's name. A question
  there starts beside its main thread at once; a task there is asked of you as
  any, made in that project (its worktree, its branch, its base), its agent
  told whose agent asked for it. It is listed in its own project with "← app:
  the task", and the task whose agent asked has a line "→ server: the task"
  under it, a click away even in another space; `wait_for`, `tell_agent` and
  `agent_changes` reach it as any. A question asked with the asker's
  conversation (`with_my_context`) goes to a project of the same machine
  only.
- A project not linked that you named to the agent ("make a task in abc for
  this"): its card asks Link and start (or Link and ask), Only this one, or
  Decline. Declined, that name is not asked again for the task, and the agent
  is told of it as of a project that is not there.

A link holds both ways: agents of either ask the other's agents (whose answers
read its code) and propose tasks there. Settings → a project → Linked projects
lists them, Unlink, Link with…; a space's **Projects work together** links all
of its projects, those added later too; Settings → Agents lists every link. A
project removed from the list takes its links with it.

## Subagents

The subagents an agent starts for parts of its work (Claude Code's `Agent`
tool, Codex's spawned threads, OpenCode's child sessions, a chat agent's
child sessions) are rows under their agent's, a subagent's own under it: their
kind, what they were asked, what they do now. They fold into one line,
however many ("▸ 3 subagents · 2 at work", and what the one at work does),
opened and folded again with a click; "Subagents unfolded" in the sidebar's ⋯
menu lists them open at first. Agents of Claude Code's own (of no kind, after
a turn) are none of these: not shown. A paused task has none: they end with
its agents. One that ends shows ✓ until your
next prompt, then goes; one its agent stopped goes at once. A subagent in a
worktree of its own stays as that worktree's row under the task until the
worktree is merged or removed.

A click opens its tab: its transcript as a chat that cannot be written to,
read as it grows; its model, how long it ran, what it cost, and the files its
edits changed, each a link (a command it ran may have changed others). The
tab goes with its row at your next prompt; one you are looking at, when you
leave it. It comes back after a restart. Its worktree's row opens with that tab, not
an agent of its own. The transcripts stay where the agent wrote them; a
remote task's are read through its host, only what each grew by. A chat
agent's go into an archive with its conversation and come back with it.

A turn that ends with subagents still at work in the background (Claude
Code's) is not over: the agent's row says it waits for them, and the turn
ends with the agent's last words when they are done. Their plans are not the
task's (see Plans and their steps): Claude Code's subagent calling ideae's
update_plan is told so.

## Variants

A hard task can be started as up to four variants: the same prompt to as
many agents, each in a worktree of its own from the same commit, with a line
for each one alone if you like (the smallest patch, a failing test first…).
Their agents run in Claude Code's auto mode (or the like for other agents),
so the same question is not asked in each. With more than one agent profile,
each variant can run a different one.

They show as one group. Its screen has, for each variant, what its agent
says it did, what it changed and what it cost, and which variant changed
which file. Any two can be compared file by file (A ↔ B); a message goes to
all of them at once. A command typed there (tests, a benchmark) runs in every
variant, one after another so that their times compare; with Auto it runs by
itself when all of them have finished. A judge, one more agent run that
can only read (the agent for quick questions), says which to keep and what to take from the others, and that
can be sent on to the agent of the one it picks.

For a site, "Start servers" runs every variant's [services](services.md) on
ports of its own, and the judge gets a picture of each. Keep one, or discard
all: what is removed stays under `refs/ideae/variants` for two weeks.
"Another variant…" on any task gives it a second try.

## Editor

- Tree-sitter highlighting; go to definition, usages and implementations
  (with a language server, else a search-based fallback). A missing server
  can be installed from the editor header. A list of places colors each
  one's line by tree-sitter, the line on its own: without the language
  server's semantic colors and without the lines around it (a line from
  inside a multi-line comment or string may be colored as code). The name
  looked up is lit where the language server says each reference is (a PHP
  `$total` with its `$`), or where the search matched without one. Places
  in tests are a section of their own after each section's
  (`Usages in tests (4)`), and **Tests** under the list leaves them out,
  remembered.
- A test file is told by its path: a folder of tests (`tests`, `__tests__`,
  `testdata`, `e2e`, `cypress`; `spec` and `specs` for Ruby and JS/TS
  files only, as elsewhere they often hold an API's specification), a JVM
  source set named as tests (`androidTest`, `integrationTest`,
  `testFixtures`), or a name as tests have it (`*Test.php`, `*_test.go`,
  `*.spec.ts`, `test_*.py`, `.feature`…). A project adds its own globs from
  its root: Settings → Git → Test files, a space's or a project's page, or
  the team's `.ideae.toml` (`[project] tests = ["qa/**", "**/*.t"]`).
- A declaration's place in its hierarchy, by its line number: a red arrow
  up on a class that extends or implements another and on a method that
  overrides or implements one of theirs; an arrow down on a class or
  interface something extends or implements and on a method overridden or
  implemented there; both arrows for both. The arrow's ring is an I (green)
  where it is about implementing: an interface, a trait or an abstract
  method, and what implements them; else a circle (blue), an abstract class
  too. A click goes to the one place, or lists them as usages are listed
  (those in tests under their own heading). The types below come from the
  language server, else a search; those above from the names after
  `extends`, `implements` or `:` (Python's parentheses), found where the
  server says, else by name in files of the same language; methods are
  matched by name, constructors left out. A struct or an enum has nothing
  below it (Rust's `impl` blocks are not read as kin either). Read again
  after a save or a change from outside that changed a declaration, once
  more when a language server that was reading the project is done; a task
  out of view reads them when it comes back.
- Language servers: gopls (Go), rust-analyzer, typescript-language-server
  (TypeScript, JavaScript), intelephense or phpactor (PHP), kotlin-lsp, basedpyright
  (Python), clangd (C, C++), jdtls (Java), csharp-ls (C#), LuaLS, zls (Zig),
  bash-language-server, the JSON, CSS and HTML servers of VS Code,
  yaml-language-server, Taplo (TOML), Marksman (Markdown),
  dockerfile-language-server, terraform-ls. ruby-lsp, sourcekit-lsp (Swift),
  Dart's, elixir-ls and Metals (Scala) are used when on PATH: they come with
  their language, or need it to install. A server on PATH wins over one ideae
  installed; Settings → Language servers turns each off.
- PHP has intelephense or phpactor, chosen in Settings → Language servers,
  with intelephense's licence key kept sealed there. intelephense without one
  is marked "no licence" in the editor header: a click opens that page.
- The tasks of a project share one language server per language: a task's
  worktree is one more folder of it, and what they have alike (the standard
  library, the dependencies, the system's headers) is read once, about a
  third of the memory for three tasks. rust-analyzer, clangd, gopls,
  basedpyright and the TypeScript server; a branch on another toolchain or
  TypeScript gets its own. Jumps, usages, rename and Go to symbol stay in
  the task's own worktree. A server that ends by itself starts again.
  Settings → Language servers → A language server for each task turns it off.
- A task you have not opened for a while (Settings → Language servers) stops
  its language servers. The task on screen stops them too when the app has
  been in the background as long and its agent is not working. They start
  again when you come back. Servers that index no project (JSON, YAML, CSS,
  HTML, TOML, Markdown, shell, Dockerfiles) stop a minute after their last
  file closes.
- Servers are started lighter than their defaults: rust-analyzer with one
  proc-macro server and two threads for its first read, TypeScript with one
  tsserver and no typings downloaded, jdtls with a heap of at most 2 GB, and
  each with two of glibc's malloc arenas rather than one per thread.
- A review's servers start before a file is opened, those of the languages
  its request changed: when you open the review and when its agent ends a
  turn in view, so the project is indexed by the time you read its code (not
  under power saving, nor for a task on another machine). Another task's
  start with its first file.
- Types and parameter names from the server are shown in the code where it
  has them (most of the above; intelephense only with a licence).
- With a language server: completion as you type, problems underlined (F2
  steps through them), fixes (Alt+Enter), rename everywhere (Shift+F6),
  reformat (Ctrl+Alt+L, or on save), parameter info (Ctrl+P), names colored
  by what they are, Ctrl+N for a class or function anywhere in the project.
- Edit prediction by a small model on this computer (downloaded on
  consent): gray text at the cursor that Tab takes, or the next edit nearby,
  struck through and green, that Tab makes; one further away is reached
  with a first Tab.
- The declarations you are inside of stay at the top as you scroll.
- File structure (Ctrl+F12) in every language with a grammar: declarations,
  Markdown's headings, keys and sections of config files, tags, CSS selectors,
  a `.sql` file's statements. Syntax-aware selection, CamelHumps words
  (Settings → Editor).
- Folding by syntax, and in any language by `region`/`endregion` comments
  (`//region`, `#region`, `-- region`, `<editor-fold>`), which the structure
  shows as sections, and by runs of line comments such as a license. A file no
  grammar reads folds by its indentation. What is folded stays so after a
  restart.
- What is there to read can be copied: commits' messages and hashes, errors
  (whole, with a Copy), notices and dialogs are selected with the mouse; a row
  that is clicked (a commit, a task, a question, a tab, a stash, a declaration)
  has it in its right-click menu.
- The gutter marks what differs from the last commit, and so does the
  scrollbar, for the whole file: a click there scrolls to it. A right click on the
  line numbers annotates the file with git blame. Bookmarks (F11) follow
  their text and are listed for the whole task (Shift+F11).
- A file's header has Find (Ctrl+F) and a menu of how the editor shows it:
  line numbers, a minimap (the whole file in the theme's colors beside it, a
  click or a drag there to go), indent guides, spaces and tabs, type hints,
  long lines wrapped (by file extension), and who changed the cursor's line
  (off, in the header, at the line's end) or every line beside its number.
- **Search everywhere** (Shift tapped twice, nothing between, or from the
  palette; Settings → Keys changes or clears it): one list as you type, a
  few of each kind under its heading, classes first, then files, the other
  declarations (the language servers', or the files' own where they find
  none), the tables of your databases and the commands. Tab narrows it to one kind (Shift+Tab back), and
  to the files' text, looked through only there, each line with its file.
  With no task in view it finds commands; for a project on another machine,
  its files and the commands.
- Find in files lists matches in code before those in comments and prose
  (Markdown, text), within a file and among files; the matches in tests
  after all the rest, under their own title.
- Replace in files (Ctrl+Shift+R) shows every match with what it becomes.
- Autosave when you leave a file.
- Markdown (with Mermaid diagrams), SVG, Mermaid files and CSV/TSV (a
  sortable table) are shown as text, drawn, or side by side (Ctrl+Shift+V),
  the drawing following what you type; diagrams and `currentColor` icons
  take the theme's colors. An HTML file opens in a Web tab.

## The side

A strip at the window's right edge has a mark for each panel: Changes,
Files, Structure, Run, Database, HTTP (Alt+1 to 6). A click shows or hides a panel. The
side has two halves, a panel in each: Changes, Files, Database and HTTP are of the upper
one, Structure and Run of the lower, and a mark dragged to the other end of
the strip moves its panel there. With nothing shown the strip is all there
is of the side, and the pointer resting on a mark brings its panel over the
task until it leaves.
A file clicked in Changes shows its diff, where the review keys (J/K, N/P, S,
R, C) go on from it and F4 opens the file at its first change. With the
keyboard in the list (Alt+1), arrows move, Enter shows the diff, F4 opens the
file.

Tabs in the side (Settings → General → Tabs) adds a Tabs panel (Alt+7) of the
lower half: the task's tabs one under another, under the name of their pane
when the panes are split. A click shows a tab in its pane, the middle button
closes it, a right-click has its menu, and dragged it goes on another row (its
pane too), on a pane or to a pane's edge to split. The panel opens in its half
whenever that half is empty. With No row of tabs over the panes on as well,
the panes lose their rows of tabs while the panel is in view: a small label at
a pane's upper right (the end of a file's own header) tells what it shows, and
is the tab to middle-click, right-click or drag. With the panel out of view
(another panel in its half, a narrow window, Focus mode) the rows are back.

Learn the keys (Settings → Keys), as JetBrains' Key Promoter: a command that
has keys, chosen from a menu, a right-click menu, the command palette or a
button (Back, Forward, History, Go to file, Find, a panel's mark, closing a
tab, Focus mode, the branches, a Web tab's and a picture's toolbar, Run and
Stop of a `.sql` file, Push), shows its keys large at the bottom of the
window for a few seconds, apart from the notifications, and how many times
it was done without them.
The Files panel and Go to file leave out what the system writes into folders
for itself (.DS_Store, Thumbs.db, desktop.ini and the like); Changes still
lists one git does not ignore.

## HTTP requests

A `.http` (or `.rest`) file holds requests as JetBrains' HTTP Client writes
them: the format is its open specification (JetBrains'
http-request-in-editor-spec, CC BY 4.0); no code or drawing of theirs is in
the app. `###` parts the requests, a request line (`POST {{host}}/users`,
`GET` when there is no method), headers, a blank line and the body; `< ./file`
puts a file of the project in the body (in a `multipart/form-data` body the
lines are parted as a form's are), `# @name`, `# @no-redirect`,
`# @no-cookie-jar`, `# @timeout 30` (`600 ms`, `2 m`; `@readTimeout` too) and
`# @connection-timeout 5` say more of a request. Ctrl+Enter (▶ Run over the
text, or the right-click menu) sends the one the cursor is in, off the
window's thread; Ctrl+Shift+Enter (Run all) sends every request of the file
in its order and stops at the first that fails. An answer comes under the
text: the status, how long it took, its size, the body (JSON laid out and
colored, with the editor's search), the headers, the request as it went and
what its scripts tested, with Copy and Copy as curl. The file keeps its last
50 answers, 64 MB of them at most. Compressed answers (gzip, brotli) are
read as what they hold.

`{{name}}` comes from the environment chosen over the text (Env ▾), read from
every `http-client.env.json` and `http-client.private.env.json` from the
project's root down to the file's folder (a nearer file over a farther, the
private one over the other, `$shared` in every environment), from what a
script kept, or from a line `@name = value` of the file. A value that is an
object is read by its path (`{{card.id}}`, `{{users.0.name}}`). `{{$uuid}}`,
`{{$timestamp}}`, `{{$isoTimestamp}}`, `{{$randomInt}}`,
`{{$random.integer(1, 10)}}`, `{{$random.alphanumeric(8)}}` and
`{{$env.NAME}}` are made for each request. A request with a name in its URL or
headers that nothing set is not sent, and the answer says which; in a body
such a name goes as written (it may be the body's own template).
`Authorization: Basic user password` is encoded.

Cookies an answer sets go with the requests after it, kept for the project
and the environment until the app is closed; `# @no-cookie-jar` over a
request sends none and keeps none.

An environment that is production by its name (`prod…`, `live…`) is red over
the text, is never the one chosen by itself, and a request goes there only
after production is unlocked for requests: a lock of their own, for as long as
a database's.
A server's certificate is checked, except where an environment's
`"SSLConfiguration": {"verifyHostCertificate": false}` in the private file
says not to, and for this machine's and a private network's hosts when
Settings says so. A redirect to another host does not take `Authorization`
along.

Scripts are JavaScript, run in an engine of the app's own (QuickJS) with the part
of JetBrains' API such scripts use: `< {% … %}` or `< file.js` before a
request (`request.variables.set`, `request.environment.get`,
`crypto.hmac.sha256()` and the other digests, for a signature), `> {% … %}`
or `> file.js` on its answer (`client.test`, `client.assert`, `client.log`,
`response.status`, `response.body`, `response.headers`), and
`client.global.set`/`get`, kept for the project until the app is closed, which
is how one request hands a token to the next. A script reads the request, the
answer and the environment, and nothing else: no files, no network; a loop
that never ends is stopped. Tests show as `Tests 2/3` over the answer, red
when one failed. `>> file` (an answer saved to a file), `import`, `run` and
requests that are not HTTP (gRPC, WebSocket) are not done, and the answer
says so.

Import / Export ▾ over the text: a curl command in the clipboard becomes a
request of the file; the request at the cursor is copied as curl without
being sent; the file is written as a Postman collection (v2.1; scripts stay
behind, Postman's are another API). The HTTP panel imports too: a curl
command into `imported.http` (said when it brought a key or a cookie along),
a Postman collection into `.http` files under `http/`, one for each of its
top folders, never over a file already there.

Settings → HTTP Client: how long a request may take, whether redirects are
followed, whether local hosts' certificates are checked, whether scripts run.

The HTTP panel (Alt+6) lists the project's `.http` files and the requests
this task sent, the last first (without their queries: a token is often
there), each opening its file at the request; + makes a new file with two
requests to start from. While presenting, a request as it went is not shown.

## Plans and their steps

An agent that keeps a plan shows it over its tab: "Plan 3/7" and the step in
hand, all of it in the tooltip and, on a click, under the line, and whole in
the side's **Plan** panel (Alt+8), the same for an agent in a terminal and in a
chat; its row in the sidebar says "3/7 steps". The plan is taken from
whatever its agent keeps it with: ideae's own `update_plan` tool, which every
agent ideae starts is offered through its MCP server and told to keep a plan
of more than a couple of steps with (Claude Code has no todo list of its own
any more); the plan Claude Code puts up for approval in plan mode, once you
approve it, its numbered steps (or numbered headings) as steps to do, which
the agent then marks done in the same words; Claude Code's todo list where it
still has one;
Codex's update_plan read from its rollout; OpenCode's todos, told by its
plugin; a chat agent's plan. One of them is followed while it has steps to
do: another list its agent keeps beside it, in other words, is not taken for
a new plan. Only the task's own agent's: a subagent's list and a question's
are their own errands. A remote task's plan is followed the
same way, its steps kept as trees there (Codex's of a remote task is not read
yet: its rollout is there). A step is taken as it is marked done: ideae's
update_plan answers the agent only once it is, so its next edits are the next
step's; Codex's rollout is read every few seconds while it works. An approved
plan's whole text (its context, risks, how it is checked) is kept in the
task's `.ideae/out/` and opened from the panel. A new plan does not lose the
one before: the panel lists the earlier plans (ten at most), each unfolding to
its steps done, each read By step as the plan now's. The panel has each step with its
status, the steps done, the reviews. Each time it marks a step done, the
worktree is taken as a git tree (untracked files too, ignored ones not), kept
by a ref of its own; nothing goes into the branch. Changes has **By step** beside Uncommitted and Branch: the diff of a
step, from the step before it (or from where the plan began) to it, its
title over it, ◀ ▶ to the steps around it, the review keys and Viewed as in
the other diffs; so a long task reads as a few small changes. **N steps done
▾** over the agent and a click on a step in the Plan panel open it there. A
step in which you saved files too says so. **Commit by step** makes them
commits of their own on the branch as it was when the plan began, what was
there before the plan first and what came after the last step left
uncommitted; when the branch moved meanwhile (a commit, a pull) it refuses.
A step that changed nothing is none.

**Review steps** (Project settings, a space's or the team's): when a reviewer
of the task's own reads its work: off (the default: each review is an agent
run, paid as any), **before a push** (with or without a plan), at **each
step** done, or at the **end of each turn**. The reviewer is a question
beside the task's agent that only reads, of the **Reviewer agent** profile
(a space's or the project's; empty, the task's own agent: another model
reads the work more freshly). A step's or a turn's reviewer is told the
step's text, its diff and the project's check output (a review waits for a
check that runs); one before a push reads what goes out, step by step where
the agent kept a plan. It answers through ideae's `report_findings` with a
verdict, a summary, the order to read the files in and its findings
(path, startLine, endLine, body: BUG:, RISK: or DEBT: with a case where it
fails). Its findings come into Changes on their lines, marked the
reviewer's, each with **Keep** and **Drop**: kept ones go with Send to
agent, and are followed after the agent's turn as your own comments are.
**Findings back to the agent** sends them by itself, at most that many rounds
in a row (a turn of yours starts the count again), as a failed check does.
The Plan panel lists the reviews, the latest first, with what each read, its
verdict and summary and the files in its order; one review at a time, a step
done meanwhile read with the next. Every step done has its own **Review**
there, whatever the setting. What the reviews took is counted with the task:
runs and tokens (a terminal agent's transcript), the cost a chat agent
reports, in the Plan panel and the task's tooltip; a chat reviewer's cost
counts for its profile's daily limit too. A review question started by
itself closes when the next one starts.

## Git

- Changes with stage, unstage and discard, single hunks reverted or staged;
  commit, push, a pull request (`gh`), the branch against its base.
- Each changed file is in the Changes panel once, with a box before it (Space on
  the keyboard's row): ticked, it goes into the commit; a dash, only a part of it
  does, which its tooltip counts, and Take whole over the message takes the rest.
  A folder, a heading and the panel's title have one for all under them. With
  none ticked, Commit takes everything. The boxes are git's index: what an agent
  or a terminal stages is ticked here. A file ticked here goes as it is when the
  commit is made, changed since or not; one staged elsewhere and changed since
  has a dash. The panel's ⋯ (or Settings) has staged and not staged as two lists
  instead, a file staged in part in both, marked ◐, each with its own lines.
- Review comments on lines of the diff go to the agent together (Send to
  agent) and stay, marked sent. When its turn ends each is looked for in its
  file: its code gone or changed, it says "changed: look again"; still there
  as it was, "still open": it moves to where the code is now and goes again
  with the next Send. Remove changed takes those you have looked at; × is
  done with one; a click on one goes to its line, and each file's header
  says how many it has.
  A comment is added with Ctrl+Enter (Cmd+Enter on macOS too); Enter is a
  new line.
- A request's open review threads are under their lines in Changes and at
  their line's end in the editor (a click opens the thread there), each with
  Reply, Resolve (through `gh` or `glab`) and Open. One that is not in the
  code (outdated, on a removed line) is in the list of `PR #N · K threads ▾`,
  which opens its page. A thread on a file renamed since (as git sees a rename: `git mv`, both names staged) is on its new name.
  A GitLab thread is outdated as GitLab tells it: its position is of another
  version of the request's diff than the newest.
- In a diff, a gap between changes has arrows for more lines above or below
  (Settings → Git → Lines per arrow) and names where the code after it is,
  `Class > method()`; a file larger than 1 MB on either side is not opened
  whole, which is said; the file read has its header at the top, and the file
  list beside the diff follows it. Tint of changed lines sets how strongly
  they are colored. A test file has a flask beside its name in the list of
  files (beside the diff and in the Git panel) and in its header in every
  diff. Tests apart, in the Changes panel's ⋯, puts the tests' files after
  all the rest under a heading of their own, as a tree or a list, and the
  diff in that order.
- Viewed folds a file and goes on to the next one not viewed; Branch keeps
  its own marks, and Mark all viewed marks every file at once. ▾ beside
  Branch is typed into, other tasks' branches first; the branch picked is
  kept with the task.
- By commit, beside Branch: the branch's own commits since its base, one at
  a time, each against the commit before it, with its whole message over the
  diff. ◀ ▶ (or `[` and `]`, which step By step too) go to the commits before
  and after, ▾ lists them all, typed into. Viewed marks are kept by commit,
  and a commit whose every file is viewed says so in the head and in the
  list. The one shown stays shown when new commits come. A review comment
  made there tells the agent which commit its lines are of. In History a
  line marks where the branch's own commits end, and Review by commit on one
  of them opens it here.
- A task follows its branch: renamed (`git branch -m`) or grown into a new
  one by its agent, the new name is the task's. Left on another branch that
  was there before, or detached, the task says so once its agent's turn is
  over (not during it), and offers to keep that branch as the task's or to
  go back on its own; nothing is switched or renamed by itself.
- Safe pull: Pull is marked when what comes would conflict with your work,
  and is then not tried. So is the base branch, as last fetched: when it
  changed the same lines as the task, its Rebase button turns yellow with the
  files, and the task's row says so (`⚠ conflicts with main`), before a PR would; so it does when the PR's host
  says the PR conflicts. Where the host says the PR merges and the copy here is only behind its branch there (a
  merge of the base there, not pulled; nothing here not pushed or not committed), the host's word stands: the branch
  is fetched to learn that. Where a pull, rebase, pick or revert would conflict,
  nothing changes and the agent is asked to do it and resolve the conflicts.
- A task's base branch is the one its request goes into (a fix for
  `production` is compared with `production`, not with `main`), else its
  project's New tasks from, else the remote's default branch, and is fetched
  with it. Its conflicts, Rebase ↓N and Changes' Branch are of that one; the
  main checkout's stays the default.
- The working tree, or one file of it, compares with any branch, tag or
  commit.
- Branches (a click on the branch name, Ctrl+Shift+\`): open one as a task,
  compare it, delete it here or on the remote, the merged ones all at once.
- File history (a right click in the editor, on a tab, in Files or Changes): a
  file's versions in a tab of their own, through its renames, what is not
  committed first, each with what it changed in that file alone. Show commit
  opens the whole commit in History; Compare with now, that version against
  the file as it is. Shift+click takes several versions together, their
  changes summed up in one diff; Cmd+click (Ctrl+click) compares two.
- History of any branch, narrowed by words, `@author` and `file:path`, with
  the whole commit message; a commit is cherry-picked, reverted, or made the
  start of a new task.
- ⑂ Graph in History: every branch, local and on the remote, newest first,
  with lanes for where each left and joined, as JetBrains and Zed draw it.
  Branches can be hidden by pattern (`tenant/*`), and those of the remote
  with no commits of their own (only merges into them) left out; both are
  kept in the repository's git config.
- Stash, and the stashes listed to look into, bring back or drop.
- A changed image shows in diffs as it was and as it is, an SVG above its
  text; any other binary file with its size before and after.

## Terminals and browser tabs

Terminals are built on libghostty-vt; Ctrl+click on paths, `file:line`, class
and function names opens them in the editor; a folder written as one
(`dir/`, `~/x`, `./x`, `/x/y`) opens in the system's file manager. A right
click on a path or an address, there, in a chat or in a Markdown preview, has a
menu of where to open it: here, in an editor installed, in the file manager or
the system's app, or its path copied; elsewhere in a terminal a right click is
the program's, as before. A
`file://` link a program prints (Claude Code's, as a hyperlink) opens its
file in the editor too, at the line it names (`#L12`, `:12`). They live in a
daemon, so the agents keep running when the window restarts.

Browser tabs are headless Chrome streamed into a tab, with as many pixels
as the window's screen has (the Chrome installed, else Chromium, Edge or
Brave; another one named in `IDEAE_CHROME`). The dashed square in the toolbar picks for the
agent: click elements (each with its selector, markup, text, React
components, the styles it is made of and a picture), drag over an area, or
take the whole page; say what to do with them and send them all in one prompt.

- Each task has a Chrome of its own: its profile is kept between runs, so
  logins stay; tasks share no cookies, so variants on other ports of
  localhost do not log each other out.
- A new task's Chrome starts signed in to the project's stands as its last
  task's was, and to no other site: a Jira or a mail signed in to in a
  task's tab never reaches the next task's Chrome, which its agent drives.
  A stand is told by where it is, not by its name: localhost and its
  subdomains, a host the task's pages were served from by this machine, its
  containers or VMs (a site behind a proxy here is not), a host that
  resolves to this machine as the new task starts, and the hosts named in
  Settings → Browser → Stand hosts (`*.app.test`), a space's or a project's;
  not by a repository's `.ideae.toml`, which could name every site. Its
  cookies and local storage come along; another site's, none.
- To the sites it opens it is the Chrome it is, not a headless one: the
  user agent of the same version with a window, no `navigator.webdriver`, the
  graphics card where there is one. A dev stand's "Sign in with Google"
  works; Google's sign-in refuses a browser that says it is headless.
- The page's errors (exceptions, `console.error`, requests that failed) are
  counted in the toolbar: ⚠ lists them, and Send to agent puts them into its
  prompt.
- The task's own site is a page of this machine at a port of the task: one
  of its services', or one its processes listen on. A tab showing it loads
  it again when the agent's turn ends (Settings → Browser → Pages; off for a site that
  reloads by itself and should keep its state); a page of elsewhere is left
  alone. The address bar offers the task's own addresses.
- A page of this machine that could not be loaded (a dev server still
  starting) is loaded again once something listens at its port.
- The screens' mark in the toolbar shows the page at a phone's, tablet's or desktop's size
  (made smaller to fit, touches from the mouse on a phone), turned or not,
  and asks it for light or dark colors, or the IDE's.
- Pages are told you prefer less motion (`prefers-reduced-motion`) and
  scroll without animation: a tab is a stream of frames, and each animation
  slows it. Settings → Browser → Motion: Reduced (at first), Full, or as
  the system asks.
- Addresses of this machine Ctrl+clicked in a terminal open in a Web tab of
  the task; others where the task's links open (below).
- A task out of view as long as its language servers stay (Settings) closes
  its pages, unless its agent is at work: its Chrome ends, and each tab opens
  its page again when shown.
- `</>` or F12 opens Chrome's DevTools in a panel of the tab, below the page
  or right of it; the page gives it room, and the divider moves.
- The task's terminals, the agent's included, have the task's DevTools
  endpoint as `IDEAE_BROWSER_CDP` (a port that stays the task's), and as
  `PLAYWRIGHT_MCP_CDP_ENDPOINT`, which Playwright MCP reads by itself: an
  agent's Playwright drives the pages you see, with the task's logins,
  rather than starting a Chromium of its own. In a project's `.mcp.json` for
  Claude Code, where none is set up yet:

  ```json
  { "mcpServers": { "playwright": { "command": "npx",
      "args": ["@playwright/mcp@latest", "--cdp-endpoint", "${IDEAE_BROWSER_CDP}"] } } }
  ```

  Chrome runs while the task has a Web tab, and a minute after the last
  closes; a call at the task's port starts it again, so the agent finds it.
  Playwright drives the tab you see; a page it opens shows as a tab behind
  the one you look at.

### Your own browser

The task's Chrome is its agent's as much as yours: for its stands, not for
the sites you sign in to. Those open in your own browser, in tabs of the
task all the same (the globe in the tab bar, or New Tab of Your Own Browser
in the palette): one Chrome for each space, its logins apart from the other
spaces', and one for projects in no space. Its mark on the toolbar says
whose it is.

- No agent reaches it through ideae: it has no DevTools port at all (it is
  spoken to over a pipe only ideae holds), nothing of it is in a task's
  terminals or in what the MCP server tells, and its pages are never the
  task's site to reload. It runs under your own user, as the agent does:
  an agent could still read its files, and this is no wall against that.
- Its cookies are encrypted with a key from the system's keyring (the
  Secret Service on Linux, DPAPI on Windows); where there is none the mark
  says they are kept unencrypted. On macOS, for now, they are not.
- On Windows it needs Chrome 117 or later (or Edge), which take their pipe
  as handles; this has not been tried on a live Windows yet.
- A page it opens (`window.open`, a sign-in's window) comes up as a tab of
  the task whose page opened it, and a download is told there.
- Pick sends to the agent only what you choose of a page, and only what is
  seen: an element's text and picture, an area, the whole page as a picture,
  or the page's text (Page text: a ticket, an error). Its address goes
  without what may be a sign-in's (tokens, codes, signatures).
- Settings → Browser → Links open in (a space or a project can say otherwise):
  a tab of your own browser, as it is unless set so, or the system's
  browser. A task's links open there, a tab in that task: its ticket, its pull request, an address
  Ctrl+clicked in its terminal, a link in its chat or in a Markdown file. An
  address of this machine opens in the task's own browser either way.
- To sites it is the Chrome it is, not a headless one, as the task's.
- ↗ opens the page in the system's browser, for a site it cannot sign you in
  to: a passkey, a security key or a client certificate needs a browser's
  own window, which this one has none of. A site that asks for a passkey or
  a security key is told no at once, not left waiting, so it can offer
  another way in, and a bar offers the system's browser. Always open … there keeps the
  site's links in the system's browser (Settings → Sites for the system's
  browser).
- `</>` or F12 opens DevTools as in the task's tabs; with no port to serve
  them from, they come from inside that Chrome and ideae carries what they
  say to the page, and to that page alone.
- While presenting its tabs are hidden, as files git ignores are, until you
  ask to see them.
- It ends five minutes after its last tab closes. Forget the Logins of Your
  Own Browser (palette) signs you out of every site in it; removing a space
  forgets its browser's logins too.

## Window

- One menu bar on every system: File, Edit, View, Navigate, Task, Git, Window
  and Help. macOS has it at the top of the screen; on Linux and Windows it is
  behind ☰ in the title bar, or Alt pressed alone (Settings → General → Title bar can
  keep it shown). On Linux it is also told to the desktop as a GTK app tells its
  menus, so GNOME Shell with a global menu extension (Orbit's Global Menu, on Wayland
  and on X11) shows it in the top bar; ☰ stays, since whether anything shows it
  cannot be known. The app needs no X11 library but libxkbcommon on a Wayland
  system: libxcb and libxkbcommon-x11 are loaded only under X11.
- Themes: Ayu, Catppuccin, Gruvbox, Solarized, Everforest, Flexoki, GitHub, One,
  Rosé Pine, Tokyo Night and JetBrains' Islands, each light and dark, and Darcula,
  dark, with a terminal palette of its own (One Light its light side), and High
  Contrast, for weak sight: black and white grounds, text, code and every color that
  tells something at 7:1 or more, its own terminal palette. Settings has
  the light one and the dark one apart, and whether the window is light, dark or
  follows the system. Whatever the theme, its text reads (4.5:1 at least: quieter
  text, a button's words, the colors of a status) and a field's edge and the focus
  ring show; a color that already did is left as the theme's author made it.
- Red and green apart (Settings → General → Look), for eyes that confuse them: the
  theme's greens drawn blue and its reds orange, in the window, diffs and terminals;
  statuses that stand side by side (an agent's, a check's, a request's, a file's) in
  blue, sky blue, amber and vermilion of two lightnesses, which a test holds apart as
  protan and deutan eyes see them in every theme; and git's letter of a file (M, A,
  ? untracked, U a conflict, ! ignored, D) beside its name wherever it is colored.
- Style (Settings → General → Look): Classic, dense, or Air, with more room;
  its colors are the theme's, a step lighter or darker for heads and groups.
  In both a diff marks its changed lines with a bar by their numbers, as the
  editor does, controls that go together (Uncommitted and Branch, Split and
  Unified, Fetch and Pull) share a ground, and buttons show their marks, their
  words in the tooltip. In Classic regions are parted by lines, the tab in
  front of the pane worked in is underlined, and a tab's head is a line over
  it: the agent's (its mark, the task's name with what the agent calls its
  conversation under the pointer, what it does in the color of its status,
  how full its context is; once it has ended, that and Restart; its tab is
  Agent), a
  question's, a file's (its folders quieter than its name), an image's; a
  terminal's text keeps off the pane's edge, and a review's row in the
  sidebar has its kind's mark.
  In Air the window's parts are plates on a darker ground with no lines
  between them: the sidebar's projects, the task's branch line, each pane's
  card and what it shows. Room beside a grip (4 at first) is between a plate
  and the grip that resizes it, the same at each (the sidebar and the task,
  the task and its right panel, two columns, a pane and the one under it);
  plates are twice that and the grip apart, above and below one another too,
  and 10 from the window's edges. The title bar is 34 high.
  The sidebar: each project is a framed block, its name bold on a head of its
  own; its rows are cards with a mark of their kind in its color (question,
  task, review); a task's questions are under it, a step in, the one in front
  lit and its task as its parent. Rows (the sidebar's ⋯, or Sidebar → Density): Compact, a card of one
  line; Default, a card with what needs you on its second line (its pull
  request as a quiet mark whose color says what its reviewers decided, grey
  none yet, green approved, orange changes asked for, a draft dimmer, merged
  purple; its open review threads, failed checks and a conflict beside it; a
  context dial once 70 % full; its ticket's key once; when it was last busy),
  the rest in its tooltip; Comfortable, all of it and a title on two lines. A
  folded project's buttons come over its end under the pointer. On the rail
  the rows are as large as the cards, and the row under the pointer comes out
  as its card.
  The task: the branch's line is a card of its own; under it each pane's card
  has its tabs as segments (in the left pane the task's own first, Agent,
  Changes and History while they are open, wherever they are shown, the
  branch's line offering each once it is closed, then a thin line and what is
  open, which scroll, and New terminal and New browser tab, the pane in focus
  mode having them instead; in another pane only what was moved to it, one of
  the task's own a tab there that goes back to the left pane when it is closed
  there, and closes from the left pane's row) and the head
  of the tab in front: the agent's (its mark, the task's name as the list has
  it, what it does, how full its context is; once it has ended, that and
  Restart), a question's, a file's (its whole path, Open in: an editor
  installed here, the file manager, the system's app; its language server), an image's. A terminal, a file and an image are on a plate of
  their own under the card.
- Text (Settings → General): the interface text, 10 to 28 points, the whole
  window drawn to it as a page zoomed (Ctrl+Alt+= and Ctrl+Alt+- step it,
  Ctrl+Alt+0 gives it back to the system: at first it follows the system's text
  scale, GNOME's or Windows'); the code font (Fira Code or JetBrains Mono, which
  come with ideae, or one installed), ligatures on or off, the size
  of code in files, Changes and terminals and of the sidebar's text (Ctrl+wheel
  over a view sets it too; over the sidebar its rows and icons grow with it), and
  a terminal's letter spacing and line height.
- Spaces sort projects into sets (work, personal, a client); the window shows
  one at a time, and the agents of the others keep working unseen.
- Presentation mode (View → Presentation Mode…) leaves only the tasks you pick in the window, draws code
  larger, and hides what git ignores (keys, local settings) until asked for.
- Focus mode (Shift+Esc) puts one pane over the whole window.
- Dragged narrow, the sidebar becomes a rail that still says what each task
  is doing and what it holds; the row under the pointer grows to the whole of
  it, as a dock's icon does. The rail is dragged wider for longer names, and
  past its widest it is the sidebar again, while the pointer still drags. Its
  rows scroll under its buttons and follow Rows (compact, default,
  comfortable) as the sidebar's do.
- The load readout in the title bar (CPU, RAM, what ideae and the tasks
  take) tells the machine's load, the app's by kind and its heaviest tasks,
  by project and task, when hovered. A click opens Processes in the task in
  view: all of it and every process the app started, followed while the tab
  is in front and held still while text in it is selected; Copy All for the
  whole page, a process's menu to copy it, go to its task, or end it.
- Power save mode stops the language servers, the background fetch and the
  load readout; on a battery running low the app suggests it once.
- While an agent works, or a setup or a check runs, the system does not go to
  sleep for being left alone (the screen still dims and locks); Settings can
  keep it to the times the machine is plugged in, or turn it off. It is the
  machine the agent runs on that stays up: a desktop working for a laptop's
  agents with its own window closed too; the laptop is not kept up for
  agents running elsewhere.
