// Written by ideae: tells the app what the OpenCode of a task does.
// One folder for both: OpenCode 1.x calls server(), 2.x setup().
import { spawn } from "node:child_process";
import { appendFileSync, chmodSync, mkdirSync } from "node:fs";
import { isAbsolute, join } from "node:path";
const exe = "__EXE__";
// Not in this folder, which 2.x watches: a write there loads the plugin again.
const dir = "__CHILDREN__";
// One at a time: each is a process of its own, and told at once a turn's end could overtake its start.
let telling = Promise.resolve();
function tell(event, payload) {
  if (!process.env.IDEAE_SOCK || !process.env.IDEAE_TASK) return;
  telling = telling.then(
    () =>
      new Promise((done) => {
        const late = setTimeout(done, 3000);
        const over = () => (clearTimeout(late), done());
        try {
          const child = spawn(exe, ["--hook", event], { stdio: ["pipe", "ignore", "ignore"] });
          child.on("error", over);
          child.on("close", over);
          child.stdin.on("error", () => {});
          child.stdin.end(JSON.stringify(payload));
        } catch {
          over();
        }
      }),
  );
}
// OpenCode's tools as Claude Code's, whose words ideae knows.
const tools = { bash: "Bash", read: "Read", edit: "Edit", write: "Write", grep: "Grep", glob: "Glob", webfetch: "WebFetch", todowrite: "TodoWrite" };
function toolInput(input) {
  const i = input || {};
  return { ...i, file_path: i.filePath, old_string: i.oldString, new_string: i.newString };
}
const file = (id) => join(dir, "opencode-" + id + ".jsonl");
// The user's alone: what was said is in it. One of an earlier build may be open to others.
let closed = false;
function write(id, line) {
  try {
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    if (!closed) chmodSync(dir, 0o700);
    closed = true;
    appendFileSync(file(id), JSON.stringify(line) + "\n", { mode: 0o600 });
  } catch {}
}

// By characters: half of one (an emoji's) is JSON the app refuses whole.
const cut = (text, most) => [...String(text)].slice(0, most).join("");

// A permission answered this soon was answered by --auto, not by the user.
const ASKED = 400;

// ---- 1.x

const server = async ({ client }) => {
  const parents = new Map();
  const titles = new Map();
  const roles = new Map();
  const running = new Set();
  const last = new Map();
  const working = new Set();
  const asks = new Map();
  async function ask(id, session_id, notification_type, message) {
    const root = await rootOf(session_id);
    asks.set(id, setTimeout(() => (asks.set(id, null), tell("Notification", { session_id: root, notification_type, message })), ASKED));
  }
  async function parentOf(id) {
    if (!id) return null;
    if (parents.has(id)) return parents.get(id);
    let parent = null;
    try {
      const r = await client.session.get({ path: { id } });
      const info = (r && r.data) || r || {};
      parent = info.parentID || null;
      if (info.title) titles.set(id, info.title);
    } catch {}
    parents.set(id, parent);
    return parent;
  }
  async function rootOf(id) {
    let at = id;
    for (let i = 0; i < 8; i++) {
      const up = await parentOf(at);
      if (!up) return at;
      at = up;
    }
    return at;
  }
  async function child(id) {
    const parent = await parentOf(id);
    if (!parent) return null;
    const root = await rootOf(parent);
    return { session_id: root, agent_id: id, agent_type: "subagent", parent_agent_id: parent !== root ? parent : undefined, agent_transcript_path: file(id), description: titles.get(id) };
  }
  return {
    event: async ({ event }) => {
      const p = (event && event.properties) || {};
      const session_id = p.sessionID;
      switch (event && event.type) {
        case "session.created": {
          const info = p.info || {};
          if (!info.id) break;
          parents.set(info.id, info.parentID || null);
          if (info.title) titles.set(info.id, info.title);
          const c = info.parentID && (await child(info.id));
          if (c) tell("SubagentStart", c);
          break;
        }
        // The plan it keeps: the session's at the top alone, a subagent's list is its own errand.
        case "todo.updated":
          if (Array.isArray(p.todos) && !(await parentOf(session_id))) tell("Plan", { session_id, tool_name: "todowrite", tool_input: { todos: p.todos } });
          break;
        case "session.status": {
          const busy = p.status && p.status.type === "busy";
          const idle = p.status && p.status.type === "idle";
          if (!busy && !idle) break;
          const c = await child(session_id);
          if (c) {
            write(session_id, { type: "status", busy });
            tell(busy ? "SubagentStart" : "SubagentStop", { ...c, last_assistant_message: idle ? last.get(session_id) : undefined });
          } else if (idle) {
            working.delete(session_id);
            tell("Stop", { session_id, last_assistant_message: last.get(session_id) });
          } else if (!working.has(session_id)) {
            // Said again at each step of a turn: the first is the prompt's.
            working.add(session_id);
            last.delete(session_id);
            tell("UserPromptSubmit", { session_id });
          }
          break;
        }
        case "message.updated": {
          const info = p.info || {};
          if (info.id) roles.set(info.id, info.role);
          if (info.role === "assistant" && info.time && info.time.completed) write(info.sessionID || session_id, { type: "message", info });
          break;
        }
        case "message.part.updated": {
          const part = p.part || {};
          const id = part.sessionID || session_id;
          const role = roles.get(part.messageID) || "assistant";
          if (role === "assistant" && part.type === "text" && part.text && part.time && part.time.end) last.set(id, part.text);
          if (!(await parentOf(id))) break;
          if (part.type === "tool") {
            const st = part.state || {};
            const c = await child(id);
            const tool_name = tools[part.tool] || part.tool;
            if (st.status === "running" && !running.has(part.id)) {
              running.add(part.id);
              write(id, { type: "part", role, part });
              if (c) tell("PreToolUse", { ...c, tool_name, tool_input: toolInput(st.input) });
            } else if (st.status === "completed" || st.status === "error") {
              running.delete(part.id);
              write(id, { type: "part", role, part });
              if (c) tell("PostToolUse", { ...c, tool_name, tool_input: toolInput(st.input) });
            }
          } else if ((part.type === "text" || part.type === "reasoning") && (role === "user" || (part.time && part.time.end))) {
            write(id, { type: "part", role, part });
          }
          break;
        }
        case "permission.asked":
          await ask(p.id, session_id, "permission_prompt", "OpenCode needs your permission" + (p.permission ? ": " + p.permission : ""));
          break;
        case "question.asked":
          await ask(p.id, session_id, "question", "OpenCode has a question for you");
          break;
        case "permission.replied":
        case "question.replied":
        case "question.rejected": {
          if (!asks.has(p.requestID)) break;
          const wait = asks.get(p.requestID);
          asks.delete(p.requestID);
          if (wait) clearTimeout(wait);
          else tell("PostToolUse", { session_id: await rootOf(session_id) });
          break;
        }
      }
    },
  };
};

// ---- 2.x: ctx.event, its events' `data` in place of `properties`

const heard = [
  "session.created",
  "session.renamed",
  "session.inbox.enqueued",
  "session.execution.started",
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
  "session.step.started",
  "session.step.ended",
  "session.retry.scheduled",
  "session.text.ended",
  "session.reasoning.ended",
  "session.tool.input.started",
  "session.tool.called",
  "session.tool.success",
  "session.tool.failed",
  "permission.asked",
  "permission.replied",
  "form.created",
  "form.replied",
  "form.cancelled",
];
// Each folder the server works in loads the plugin once more: what is known
// is shared by them, an event that comes to several is told once, and each
// is done with before the next.
const state = (globalThis[Symbol.for("ideae.opencode.2")] ??= {
  seen: new Set(),
  sessions: new Map(),
  calls: new Map(),
  models: new Map(),
  asks: new Map(),
  busy: new Set(),
  last: new Map(),
  prompts: new Map(),
  windows: new Map(),
  root: null,
  up: false,
  work: Promise.resolve(),
});
// As 1.x names its tools and their input: what reads them knows those.
const names1 = { shell: "bash", subagent: "task" };
function input1(input, at) {
  const i = input || {};
  // A patch's first file: it says them in its text alone.
  const path = i.path ?? (/^\*\*\* (?:Add|Update|Delete) File: (.+)$/m.exec(i.patchText || "") || [])[1];
  if (typeof path !== "string" || i.filePath !== undefined) return i;
  return { ...i, filePath: at && !isAbsolute(path) ? join(at, path) : path };
}
// A tool as Claude Code names it, ideae's own MCP server's too.
function name0(name) {
  const tool = names1[name] || name;
  return tool === "task" ? "Task" : tool === "patch" ? "Edit" : tools[tool] || tool.replace(/^ideae_/, "mcp__ideae__");
}
function text1(content) {
  return (Array.isArray(content) ? content : []).filter((c) => c && c.type === "text").map((c) => c.text).join("\n");
}

async function setup(ctx) {
  // The model's context window, asked once a model.
  async function windowOf(model) {
    if (!model) return 0;
    const key = model.providerID + "/" + model.id;
    if (!state.windows.has(key)) {
      let found = 0;
      try {
        const r = await ctx.model.list();
        const m = ((r && r.data) || r || []).find((m) => m.providerID === model.providerID && m.id === model.id);
        found = (m && m.limit && m.limit.context) || 0;
      } catch {}
      state.windows.set(key, found);
    }
    return state.windows.get(key);
  }
  // What the session has used from its start, before this file too.
  async function total(id) {
    try {
      const r = await ctx.session.get({ sessionID: id });
      const info = (r && r.data) || r || {};
      return { cost: info.cost, tokens: info.tokens };
    } catch {}
  }
  async function session(id) {
    let s = state.sessions.get(id);
    if (s) return s;
    s = {};
    try {
      const r = await ctx.session.get({ sessionID: id });
      const info = (r && r.data) || r || {};
      s = { parent: info.parentID, title: info.title, agent: info.agent };
    } catch {}
    state.sessions.set(id, s);
    return s;
  }
  async function rootOf(id) {
    let at = id;
    for (let i = 0; i < 8; i++) {
      const up = (await session(at)).parent;
      if (!up) return at;
      at = up;
    }
    return at;
  }
  // What tells of a subagent; null for a session of the user's.
  async function child(id) {
    const s = await session(id);
    if (!s.parent) return null;
    const root = await rootOf(s.parent);
    return { session_id: root, agent_id: id, agent_type: s.agent || "subagent", parent_agent_id: s.parent !== root ? s.parent : undefined, agent_transcript_path: file(id), description: s.title };
  }
  async function stopped(id) {
    const background_tasks = [];
    for (const other of state.busy) {
      if (other === id || (await rootOf(other)) !== id) continue;
      const s = await session(other);
      background_tasks.push({ id: other, type: "subagent", status: "running", agent_type: s.agent, description: s.title });
    }
    tell("Stop", { session_id: id, last_assistant_message: state.last.get(id), background_tasks });
  }
  function ask(id, session_id, notification_type, message) {
    const wait = setTimeout(async () => {
      state.asks.set(id, null);
      tell("Notification", { session_id: await rootOf(session_id), notification_type, message });
    }, ASKED);
    state.asks.set(id, wait);
  }
  async function answered(id, session_id) {
    if (!state.asks.has(id)) return;
    const wait = state.asks.get(id);
    state.asks.delete(id);
    if (wait) return clearTimeout(wait);
    // Another is still open.
    if ([...state.asks.values()].includes(null)) return;
    // Told: the agent goes on, or waits for its subagents again.
    const root = await rootOf(session_id);
    tell("PostToolUse", { session_id: root });
    if (!state.busy.has(root)) await stopped(root);
  }
  // MCP servers' questions are of no session ("global"): of the one that worked last.
  const formOf = (id) => (id && id !== "global" ? id : state.root);

  async function on(type, d, at) {
    const id = d.sessionID;
    switch (type) {
      case "session.created":
        state.sessions.set(id, { parent: d.parentID, title: d.title, agent: d.agent });
        break;
      case "session.renamed":
        (await session(id)).title = d.title;
        break;
      case "session.inbox.enqueued": {
        const item = d.item || {};
        const text = item.payload && item.payload.text;
        if ((item.type !== "user" && item.type !== "synthetic") || !text) break;
        state.prompts.set(id, text);
        if (item.type === "user") {
          const said = text.replace(/^You are a subagent spawned by another session\.\n/, "");
          write(id, { type: "part", role: "user", part: { id: d.inboxID, type: "text", text: said } });
        }
        break;
      }
      case "session.execution.started": {
        state.busy.add(id);
        state.last.delete(id);
        const c = await child(id);
        if (c) {
          write(id, { type: "status", busy: true });
          tell("SubagentStart", c);
        } else {
          state.root = id;
          tell("UserPromptSubmit", { session_id: id, prompt: state.prompts.get(id) });
        }
        state.prompts.delete(id);
        break;
      }
      case "session.execution.succeeded":
      case "session.execution.failed":
      case "session.execution.interrupted": {
        state.busy.delete(id);
        // Its server ends: with its terminal, which says so.
        if (d.reason === "shutdown") break;
        for (const [key, call] of state.calls) if (call.session === id) state.calls.delete(key);
        const c = await child(id);
        if (c) {
          write(id, { type: "status", busy: false });
          tell("SubagentStop", { ...c, last_assistant_message: state.last.get(id) });
          state.last.delete(id);
        } else if (type === "session.execution.failed") {
          // Not done: it waits for the user, who is told why.
          const why = String((d.error && d.error.message) || "it does not say why").trim().split("\n")[0];
          tell("Notification", { session_id: id, notification_type: "error", message: "Stopped by an error: " + cut(why, 300) });
        } else await stopped(id);
        break;
      }
      case "session.retry.scheduled":
        if (!(await session(id)).parent) tell("PreToolUse", { session_id: id, tool_name: "retry", tool_input: { attempt: d.attempt, error: d.error && d.error.message } });
        break;
      case "session.step.started":
        state.models.set(id, d.model);
        break;
      case "session.step.ended": {
        const model = state.models.get(id);
        const info = { id: d.assistantMessageID, role: "assistant", modelID: model && model.id, cost: d.cost, tokens: d.tokens };
        if (!(await session(id)).parent) Object.assign(info, { at: Math.floor(Date.now() / 1000), window: await windowOf(model), total: await total(id) });
        write(id, { type: "message", info });
        break;
      }
      case "session.text.ended":
      case "session.reasoning.ended": {
        const kind = type === "session.text.ended" ? "text" : "reasoning";
        if (kind === "text" && d.text) state.last.set(id, d.text);
        // Of the user's session only what is said: its file is read for that, and for what it used.
        if (kind === "reasoning" && !(await session(id)).parent) break;
        write(id, { type: "part", role: "assistant", part: { id: d.assistantMessageID + ":" + kind + ":" + d.ordinal, type: kind, text: d.text } });
        break;
      }
      case "session.tool.input.started":
        state.calls.set(d.assistantMessageID + ":" + d.id, { session: id, name: d.name });
        break;
      case "session.tool.called": {
        const key = d.assistantMessageID + ":" + d.id;
        const call = state.calls.get(key);
        if (!call) break;
        const c = await child(id);
        call.input = input1(d.input, at);
        if (!c) {
          // Its plan is told as it is once kept, its questions as they are asked.
          if (call.name === "todowrite" || call.name === "question") break;
          tell("PreToolUse", { session_id: id, cwd: at, tool_name: name0(call.name), tool_input: toolInput(call.input) });
          break;
        }
        const tool = names1[call.name] || call.name;
        write(id, { type: "part", role: "assistant", part: { id: key, type: "tool", callID: d.id, tool, state: { status: "running", input: call.input } } });
        tell("PreToolUse", { ...c, tool_name: name0(call.name), tool_input: toolInput(call.input) });
        break;
      }
      case "session.tool.success":
      case "session.tool.failed": {
        const key = d.assistantMessageID + ":" + d.id;
        const call = state.calls.get(key);
        state.calls.delete(key);
        if (!call) break;
        const c = await child(id);
        const metadata = d.metadata || {};
        if (!c) {
          // The plan it keeps: the session's at the top alone, a subagent's list is its own errand.
          if (call.name === "todowrite" && Array.isArray(metadata.todos)) tell("Plan", { session_id: id, tool_name: "todowrite", tool_input: { todos: metadata.todos } });
          else if (call.input && state.busy.has(id)) tell("PostToolUse", { session_id: id, tool_name: name0(call.name) });
          break;
        }
        const tool = names1[call.name] || call.name;
        const status = type === "session.tool.success" ? "completed" : "error";
        const error = d.error && d.error.message;
        const part = (id, input) => ({ id, type: "tool", callID: d.id, tool, state: { status, input, output: text1(d.content), error } });
        // A patch names its files only once it is applied: the first in the call's own row, the others in theirs.
        const files = call.name === "patch" && Array.isArray(metadata.files) ? metadata.files : [];
        const [first, ...rest] = files.map((f) => input1({ path: f.file }, at));
        write(id, { type: "part", role: "assistant", part: part(key, first || call.input) });
        rest.forEach((input, n) => write(id, { type: "part", role: "assistant", part: part(key + ":" + (n + 1), input) }));
        tell("PostToolUse", { ...c, tool_name: name0(call.name), tool_input: toolInput(call.input) });
        break;
      }
      case "permission.asked": {
        const what = [d.action, ...(d.resources || []).filter((r) => r !== "*").slice(0, 1)].filter(Boolean).join(" ");
        ask(d.id, id, "permission_prompt", "OpenCode needs your permission" + (what ? ": " + cut(what, 200) : ""));
        break;
      }
      case "permission.replied":
        await answered(d.requestID, id);
        break;
      case "form.created": {
        const form = d.form || {};
        const first = (form.fields && form.fields[0]) || {};
        const of = formOf(form.sessionID);
        if (of) ask(form.id, of, "question", cut(first.description || form.title || "OpenCode has a question for you", 200));
        break;
      }
      case "form.replied":
      case "form.cancelled":
        await answered(d.id, formOf(id));
        break;
    }
  }

  const over = new AbortController();
  void (async () => {
    try {
      for await (const event of ctx.event.subscribe({ types: heard, signal: over.signal })) {
        if (state.seen.has(event.id)) continue;
        state.seen.add(event.id);
        if (state.seen.size > 2000) state.seen.delete(state.seen.values().next().value);
        state.work = state.work.then(() => on(event.type, event.data || {}, (event.location || ctx.location || {}).directory)).catch(() => {});
      }
    } catch {}
  })();
  // Up: said once, not again when a folder's plugin is loaded in the middle of a turn.
  if (!state.up) {
    state.up = true;
    tell("SessionStart", {});
  }
  return () => over.abort();
}

// 2.x takes an object alone, an early 1.x (1.2) a function alone: ideae says which one starts (core/src/opencode.rs).
export default process.env.IDEAE_OPENCODE_1 ? server : { id: "ideae", server, setup };
