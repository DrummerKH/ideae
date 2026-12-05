#!/usr/bin/env python3
"""A long run of the app, to find what grows: memory, threads, open files.

Not one of the checks (check.sh): run by hand, for hours, now and then.

    scripts/soak.py [--hours 2] [--out DIR] [--display 79] [--tasks 9]

It makes throwaway repositories in DIR (a new scratch folder by default),
starts the debug build on a private Xvfb with a state of its own (and so a
daemon of its own), and has it make tasks in them. Then, for the hours
asked, it switches tasks, opens and closes files, runs output through
terminals, opens Changes and History, while files change in the worktrees as
an agent's would and now and then a commit is made. Every 30 s it writes what
the window, the daemon and everything else started for this run hold
(PSS, threads, file descriptors) to DIR/samples.csv, and at the end how each
grew per hour over the second half of the run, after things have settled.

It stops everything it started, found by the state file in its environment,
never by name.
"""

import argparse
import os
import random
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
# IDEAE_SOAK_APP: another build (one with GPUI_LEAK_DETECTION, say).
APP = os.environ.get("IDEAE_SOAK_APP") or os.path.join(ROOT, "target", "debug", "ideae")
SAMPLE_EVERY = 30


def sh(*args, cwd=None):
    return subprocess.run(args, cwd=cwd, check=True, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True).stdout


def make_repo(path, kind, files):
    os.makedirs(path)
    for i in range(files):
        sub = os.path.join(path, f"part{i % 7}")
        os.makedirs(sub, exist_ok=True)
        if kind == "rust":
            name, text = f"mod{i}.rs", "".join(f"pub fn f{i}_{j}(x: u32) -> u32 {{ x + {j} }} // строка {j}\n" for j in range(60))
        elif kind == "python":
            name, text = f"mod{i}.py", "".join(f"def f{i}_{j}(x: int) -> int:\n    return x + {j}  # 文字 {j}\n\n" for j in range(60))
        else:
            name, text = f"mod{i}.md", "".join(f"## Раздел {j}\n\nТекст {j} 🎉 [ссылка](note{j}.md)\n\n" for j in range(60))
        with open(os.path.join(sub, name), "w") as f:
            f.write(text)
    sh("git", "init", "-q", "-b", "main", cwd=path)
    sh("git", "add", "-A", cwd=path)
    sh("git", "-c", "user.email=soak@example.invalid", "-c", "user.name=soak", "commit", "-qm", "init", cwd=path)


def ours(state):
    """Every process of this run: its environment names this run's state."""
    found = []
    needle = f"IDEAE_STATE={state}".encode()
    for pid in os.listdir("/proc"):
        if not pid.isdigit() or int(pid) == os.getpid():
            continue
        try:
            with open(f"/proc/{pid}/environ", "rb") as f:
                if needle in f.read().split(b"\0"):
                    found.append(int(pid))
        except OSError:
            pass
    return found


def measure(pid):
    try:
        pss = 0
        with open(f"/proc/{pid}/smaps_rollup") as f:
            for line in f:
                if line.startswith("Pss:"):
                    pss = int(line.split()[1])
                    break
        with open(f"/proc/{pid}/status") as f:
            threads = next(int(l.split()[1]) for l in f if l.startswith("Threads:"))
        fds = len(os.listdir(f"/proc/{pid}/fd"))
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            cmd = f.read().split(b"\0")
        return pss, threads, fds, cmd
    except (OSError, StopIteration):
        return None


def drive(display, steps):
    subprocess.run([sys.executable, "-I", os.path.join(HERE, "xdrive.py"), *steps], env={**os.environ, "DISPLAY": display}, check=False)


def worktrees(repos):
    found = []
    for repo in repos:
        for line in sh("git", "worktree", "list", "--porcelain", cwd=repo).splitlines():
            if line.startswith("worktree ") and line[9:] != repo:
                found.append(line[9:])
    return found


def churn(trees, n):
    """What an agent does: a file changed now and then, a commit at times."""
    if not trees:
        return
    tree = random.choice(trees)
    files = [os.path.join(d, f) for d, _, fs in os.walk(tree) if ".git" not in d for f in fs]
    if files:
        with open(random.choice(files), "a") as f:
            f.write(f"// changed {n} — изменено\n")
    if n % 20 == 0:
        subprocess.run(["git", "-c", "user.email=soak@example.invalid", "-c", "user.name=soak", "commit", "-qam", f"step {n}"], cwd=tree, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


PARTS = ("switch", "open", "changes", "shell", "panels")


def cycle(display, n, tasks, out, only=None):
    hold = ["down:ctrl"]
    let_go = ["up:ctrl"]
    steps = []
    if only == "idle":
        time.sleep(10)
        return
    part = {}
    # Another task, from Recent.
    part["switch"] = hold + ["type:e"] + let_go + ["wait:0.6"] + ["key:down"] * (1 + n % max(1, tasks)) + ["key:return", "wait:2", "key:escape"]
    # A file opened by name, then another.
    part["open"] = []
    for name in (f"mod{n % 40}", f"mod{(n * 7) % 40}"):
        part["open"] += hold + ["down:shift", "type:n", "up:shift"] + let_go + ["wait:0.6", f"type:{name}", "wait:0.8", "key:return", "wait:2", "key:escape"]
    # The finder alone: a name typed, nothing opened.
    part["finder"] = hold + ["down:shift", "type:n", "up:shift"] + let_go + ["wait:0.6", f"type:mod{n % 40}", "wait:0.8", "key:escape", "wait:2"]
    # One file opened again and again: the same tab.
    part["same"] = hold + ["down:shift", "type:n", "up:shift"] + let_go + ["wait:0.6", "type:mod1", "wait:0.8", "key:return", "wait:2", "key:escape"]
    # A file opened, then its tab closed.
    part["openclose"] = hold + ["down:shift", "type:n", "up:shift"] + let_go + ["wait:0.6", f"type:mod{n % 40}", "wait:0.8", "key:return", "wait:2"] + hold + ["key:f4"] + let_go + ["wait:0.5", "key:escape"]
    # Changes and History.
    part["changes"] = hold + ["type:2"] + let_go + ["wait:1.5"] + hold + ["type:3"] + let_go + ["wait:1.5"]
    # Output through the shell.
    # The task's shell is its first tab: clicked, and into its text.
    part["shell"] = ["move:390,111", "click", "wait:1", "move:760,500", "click", "wait:0.5", "type:__seq_1_20000", "key:return", "wait:2"]
    # Panels, and tabs closed and one reopened.
    part["panels"] = ["down:alt", "type:2", "up:alt", "wait:1", "down:alt", "type:1", "up:alt", "wait:1"]
    part["panels"] += hold + ["key:f4"] + let_go + ["wait:0.5"] + hold + ["key:f4"] + let_go + ["wait:0.5"]
    if n % 5 == 0:
        part["panels"] += hold + ["down:shift", "key:f4", "up:shift"] + let_go + ["wait:1"]
    for name in (*PARTS, "finder", "same", "openclose"):
        if only == name or (only is None and name in PARTS):
            steps += part[name]
    if only == "churn":
        time.sleep(10)
        return
    steps += ["key:escape"]
    # Now and then what it looked like, to see that the steps still land.
    if n % 25 == 1 and "type:__seq_1_20000" in steps:
        steps.insert(steps.index("type:__seq_1_20000") + 3, f"shot:{os.path.join(out, f'cycle-{n}.png')}")
    drive(display, steps)


def summary(rows, out):
    """Growth per hour over the second half, by what was measured."""
    half = [r for r in rows if r[0] >= rows[-1][0] / 2]
    lines = [f"{len(rows)} samples over {rows[-1][0] / 3600:.2f} h"]
    for col, name in [(1, "window PSS MB"), (2, "window threads"), (3, "window fds"), (4, "daemon PSS MB"), (5, "daemon threads"), (6, "daemon fds"), (7, "all of the run PSS MB"), (8, "processes")]:
        xs = [r[0] / 3600 for r in half]
        ys = [r[col] for r in half]
        if len(xs) < 3:
            continue
        mx, my = sum(xs) / len(xs), sum(ys) / len(ys)
        var = sum((x - mx) ** 2 for x in xs)
        slope = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / var if var else 0.0
        lines.append(f"{name:24} start {rows[0][col]:>8.1f}  end {rows[-1][col]:>8.1f}  second half {slope:+8.1f}/h")
    text = "\n".join(lines)
    print(text)
    with open(os.path.join(out, "summary.txt"), "w") as f:
        f.write(text + "\n")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--hours", type=float, default=2.0)
    ap.add_argument("--out", default=None)
    ap.add_argument("--display", default="79")
    ap.add_argument("--tasks", type=int, default=9)
    ap.add_argument("--only", choices=(*PARTS, "finder", "same", "openclose", "churn", "idle"), help="one kind of step alone (churn: an agent's edits alone; idle: nothing), to find what grows")
    args = ap.parse_args()
    if not os.path.exists(APP):
        sys.exit("build first: cargo build")
    out = args.out or tempfile.mkdtemp(prefix="ideae-soak-")
    os.makedirs(out, exist_ok=True)
    state = os.path.join(out, "state.json")
    display = f":{args.display}"
    repos = [os.path.join(out, name) for name in ("rusty", "snake", "notes")]
    for repo, kind in zip(repos, ("rust", "python", "markdown")):
        if not os.path.exists(repo):
            make_repo(repo, kind, 40)

    xvfb = subprocess.Popen(["Xvfb", display, "-screen", "0", "1600x1000x24"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1)
    env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY",)}
    env.update(DISPLAY=display, DBUS_SESSION_BUS_ADDRESS="disabled:", IDEAE_STATE=state, IDEAE_BEHIND="1")
    log = open(os.path.join(out, "app.log"), "a")

    def start(extra):
        return subprocess.Popen([APP, "--no-agent", *repos], env={**env, **extra}, stdout=log, stderr=log)

    def stop(app):
        app.send_signal(signal.SIGTERM)
        try:
            app.wait(10)
        except subprocess.TimeoutExpired:
            app.kill()

    try:
        # The tasks, made once; a run after that restores them, which is part of it.
        if not worktrees(repos):
            names = [os.path.basename(r) for r in repos]
            made = "\n---\n".join(f"{names[i % 3]}: soak {i}" for i in range(args.tasks))
            app = start({"IDEAE_NEW_TASK": made})
            time.sleep(20 + 3 * args.tasks)
            stop(app)
        app = start({})
        time.sleep(15)
        trees = worktrees(repos)
        print(f"soak: {len(trees)} tasks, {args.hours} h, samples in {out}/samples.csv", flush=True)
        csv = open(os.path.join(out, "samples.csv"), "w")
        csv.write("seconds,window_pss_mb,window_threads,window_fds,daemon_pss_mb,daemon_threads,daemon_fds,all_pss_mb,processes\n")
        rows = []
        began = time.time()
        next_sample = 0.0
        n = 0
        while time.time() - began < args.hours * 3600 and app.poll() is None:
            n += 1
            if args.only in (None, "churn"):
                churn(trees, n)
            cycle(display, n, len(trees), out, args.only)
            now = time.time() - began
            if now >= next_sample:
                next_sample = now + SAMPLE_EVERY
                window = measure(app.pid)
                daemon = None
                total, procs = 0, 0
                for pid in ours(state):
                    m = measure(pid)
                    if not m:
                        continue
                    total += m[0]
                    procs += 1
                    if pid != app.pid and b"--daemon" in m[3]:
                        daemon = m
                if not window:
                    break
                d = daemon or (0, 0, 0, None)
                row = (now, window[0] / 1024, window[1], window[2], d[0] / 1024, d[1], d[2], total / 1024, procs)
                rows.append(row)
                csv.write(",".join(f"{v:.1f}" if isinstance(v, float) else str(v) for v in row) + "\n")
                csv.flush()
        if app.poll() is not None:
            print(f"soak: the app ended by itself after {time.time() - began:.0f} s (exit {app.returncode}); see {out}/app.log", flush=True)
        else:
            stop(app)
        log.flush()
        held = [int(l.split("held for ")[1].split(" ms")[0]) for l in open(os.path.join(out, "app.log"), errors="replace") if "UI thread held for " in l]
        if rows:
            summary(rows, out)
        print(f"UI thread held {len(held)} times, the longest {max(held, default=0)} ms (app.log)")
    finally:
        for pid in ours(state):
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass
        time.sleep(2)
        for pid in ours(state):
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        xvfb.terminate()
        xvfb.wait()


if __name__ == "__main__":
    main()
