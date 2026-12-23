#!/usr/bin/env python3
"""ideae's own agent beside OpenCode: the same tasks, the same model, each
result checked by a script the agent does not see.

  cargo build --release
  COMPARE_KEY=sk-… scripts/compare-agents.py --base https://api.deepseek.com --model deepseek-chat

A model of your Ollama needs no key:

  scripts/compare-agents.py --provider ollama --base http://localhost:11434/v1 --model qwen3:8b

It spends what the model costs: --tasks fix-bug tries one first, --max-usd
stops where the agent tells its cost. --folder DIR takes tasks of your own:
a folder each, with task.md (the prompt), repo/ (what it starts from) and
check.sh (run in the result; 0: done). Every run has a home, a repository and
a state of its own in a temporary folder; the key is in no file.

Told of each: whether it was done, how long it took, the tokens it read (of
those from the cache) and wrote, the most memory of its processes.
"""
import argparse, json, os, queue, shutil, signal, subprocess, sys, tempfile, threading, time

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

def big():
    return "".join(f"def step_{n}(value):\n    # Step {n} of the chain.\n    return value + {n}\n\n\n" for n in range(1200)) + "def total(value):\n    for n in range(1200):\n        value = globals()[f'step_{n}'](value)\n    return value\n"

# name: (prompt, files, check in Python run in the result, commands before it starts)
TASKS = {
    "fix-bug": ("The tests of this project fail. Find out why and fix the code, not the tests.",
        {"cart.py": "def total(items, discount=0):\n    \"\"\"Sum of price * count, less the discount in percent.\"\"\"\n    s = 0\n    for price, count in items:\n        s += price * count\n    return s - discount\n\n\ndef cheapest(items):\n    return min(items)[1]\n",
         "test_cart.py": "import unittest\nfrom cart import total, cheapest\n\nclass T(unittest.TestCase):\n    def test_total(self):\n        self.assertEqual(total([(10, 2), (5, 4)], 10), 36)\n    def test_cheapest(self):\n        self.assertEqual(cheapest([(10, 2), (5, 4)]), 5)\n\nif __name__ == '__main__':\n    unittest.main()\n"},
        "from cart import total, cheapest\nassert total([(100, 1)], 25) == 75 and total([(3, 3)]) == 9 and cheapest([(9, 1), (4, 7)]) == 4\nassert 'assertEqual(cheapest([(10, 2), (5, 4)]), 5)' in open('test_cart.py').read()", ""),
    "add-flag": ("Add a --json flag to report.py: with it, the same rows are printed as a JSON list of objects with the keys name (text) and lines (a number). Without it nothing changes. Tell of the flag in the README too.",
        {"report.py": "import argparse, pathlib\n\ndef rows(folder):\n    for p in sorted(pathlib.Path(folder).glob('*.txt')):\n        yield p.name, len(p.read_text().splitlines())\n\ndef main():\n    parser = argparse.ArgumentParser()\n    parser.add_argument('folder')\n    args = parser.parse_args()\n    for name, lines in rows(args.folder):\n        print(f'{name}\\t{lines}')\n\nif __name__ == '__main__':\n    main()\n",
         "README.md": "# report\n\n`python3 report.py FOLDER` prints the lines of each .txt file.\n", "data/a.txt": "1\n2\n", "data/b.txt": "1\n"},
        "import subprocess, json, sys\nrun = lambda *a: subprocess.run([sys.executable, 'report.py', *a], capture_output=True, text=True, check=True).stdout\nassert run('data') == 'a.txt\\t2\\nb.txt\\t1\\n'\nassert json.loads(run('data', '--json')) == [{'name': 'a.txt', 'lines': 2}, {'name': 'b.txt', 'lines': 1}]\nassert '--json' in open('README.md').read()", ""),
    "rename": ("Rename the function fetch to load_user everywhere in this project: its definition, its uses, the documentation. The method fetch of the class Queue is another thing: leave it.",
        {"app/__init__.py": "", "app/users.py": "def fetch(uid):\n    return {'id': uid}\n", "app/queue.py": "class Queue:\n    def __init__(self):\n        self.items = [1]\n    def fetch(self):\n        return self.items.pop()\n",
         "app/main.py": "from app.users import fetch\nfrom app.queue import Queue\n\ndef run():\n    return fetch(Queue().fetch())\n", "app/admin.py": "from app import users\n\ndef name(uid):\n    return users.fetch(uid)['id']\n", "docs/api.md": "`users.fetch(uid)` loads a user. `Queue.fetch()` takes the next one.\n"},
        "from app import users, main, admin\nfrom app.queue import Queue\nassert users.load_user(3) == {'id': 3} and not hasattr(users, 'fetch') and main.run() == {'id': 1} and admin.name(7) == 7 and Queue().fetch() == 1\nd = open('docs/api.md').read()\nassert 'users.load_user' in d and 'Queue.fetch' in d", ""),
    "big-file": ("In steps.py, step_777 must subtract 777 instead of adding it. Change nothing else.",
        {"steps.py": big()}, "import steps\nassert steps.step_777(1000) == 223 and steps.step_778(0) == 778 and steps.step_77(0) == 77\nassert len(open('steps.py').read().splitlines()) >= 6000", ""),
    "unicode": ("В messages.py исправь опечатку «Здраствуйте» на «Здравствуйте» и добавь функцию bye(name), которая возвращает «До свидания, ИМЯ 👋» с подставленным именем.",
        {"messages.py": "# Тексты — “кавычки” и emoji 🎉 как есть\ndef hello(name):\n    return f\"Здраствуйте, {name} 🎉\"\n\n\nQUOTE = '“да” – нет'\n"},
        "import messages as m\nassert m.hello('Аня') == 'Здравствуйте, Аня 🎉' and m.bye('Аня') == 'До свидания, Аня 👋' and m.QUOTE == '“да” – нет'\nassert '“кавычки”' in open('messages.py').read()", ""),
    "conflict": ("The merge of the branch feature stopped on a conflict. Resolve it so that both changes work, and finish the merge with a commit.",
        {"price.py": "def price(n):\n    return n * 10\n"},
        "import subprocess\nfrom price import price\ngit = lambda *a: subprocess.run(['git', *a], capture_output=True, text=True).stdout\nassert abs(price(1) - 12) < 0.01 and abs(price(100) - 1080) < 0.01, (price(1), price(100))\nassert '<<<<' not in open('price.py').read() and len(git('log', '-1', '--format=%P').split()) == 2 and not git('status', '--porcelain', '-uno')",
        "git checkout -q -b feature && printf 'def price(n):\\n    # Ten percent off from 100.\\n    return n * 10 * (0.9 if n >= 100 else 1)\\n' > price.py && git commit -qam 'Discount from 100' && git checkout -q main && printf 'def price(n):\\n    # 20 percent of tax.\\n    return n * 10 * 1.2\\n' > price.py && git commit -qam Tax && ! git merge feature"),
    "write-tests": ("slug.py has no tests. Write them in test_slug.py with unittest: what its docstring promises, each promise covered. slug.py is right: do not change it.",
        {"slug.py": "import re\n\ndef slug(title, most=20):\n    \"\"\"Lower case, words joined by one dash, no dash at the ends, at most\n    `most` characters; an empty title gives 'untitled'.\"\"\"\n    s = re.sub(r'[^a-z0-9]+', '-', title.lower()).strip('-')\n    return s[:most].strip('-') or 'untitled'\n"},
        "import subprocess, sys\nok = lambda: subprocess.run([sys.executable, '-m', 'unittest', '-q', 'test_slug'], capture_output=True).returncode == 0\nright = open('slug.py').read()\nassert ok()\nfor a, b in [('.lower()', ''), (\"or 'untitled'\", ''), ('[:most]', ''), (\"+', '-'\", \"', '-'\")]:\n    assert a in right\n    open('slug.py', 'w').write(right.replace(a, b))\n    assert not ok(), f'not covered: {a}'\nopen('slug.py', 'w').write(right)", ""),
    "trace": ("Running `python3 main.py orders.csv` ends with an error. Fix it so that it prints the sum of every order that can be read, and says on standard error how many lines it passed over.",
        {"main.py": "import sys\nfrom parse import orders\n\nprint(sum(o['sum'] for o in orders(sys.argv[1])))\n", "parse.py": "from money import amount\n\ndef orders(path):\n    with open(path) as f:\n        next(f)\n        for line in f:\n            who, value = line.split(',')\n            yield {'who': who, 'sum': amount(value)}\n",
         "money.py": "def amount(text):\n    return int(text.replace('$', ''))\n", "orders.csv": "who,sum\nann,$10\nbob,\ncy,$5\n\ndee,n/a\neve,$7\n"},
        "import subprocess, sys\nr = subprocess.run([sys.executable, 'main.py', 'orders.csv'], capture_output=True, text=True)\nassert r.returncode == 0 and r.stdout.split() == ['22'] and ('3' in r.stderr or '2' in r.stderr), r", ""),
}


def sh(line, cwd):
    env = {**os.environ, "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t", "GIT_CONFIG_GLOBAL": os.devnull}
    subprocess.run(["bash", "-ec", line], cwd=cwd, check=True, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def tasks(folder):
    if not folder:
        return {name: dict(prompt=t[0], files=t[1], check=t[2], before=t[3]) for name, t in TASKS.items()}
    found = {}
    for name in sorted(os.listdir(folder)):
        at = os.path.join(os.path.abspath(folder), name)
        if os.path.isfile(os.path.join(at, "task.md")):
            found[name] = dict(prompt=open(os.path.join(at, "task.md")).read(), repo=os.path.join(at, "repo"), script=os.path.join(at, "check.sh"))
    return found


def prepare(task, repo):
    if "repo" in task:
        shutil.copytree(task["repo"], repo, symlinks=True)
        if os.path.exists(os.path.join(repo, ".git")):
            return
    os.makedirs(repo, exist_ok=True)
    for name, text in task.get("files", {}).items():
        path = os.path.join(repo, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)
    sh("git init -q -b main; git config user.name t; git config user.email t@t; git add -A; git commit -qm start", repo)
    if task.get("before"):
        sh(task["before"], repo)


def checked(task, repo):
    command = ["bash", task["script"]] if "script" in task else [sys.executable, "-c", "import sys; sys.path.insert(0, '.')\n" + task["check"]]
    try:
        r = subprocess.run(command, cwd=repo, capture_output=True, text=True, timeout=600)
    except subprocess.TimeoutExpired:
        return False, "the check did not end"
    said = (r.stderr or r.stdout).strip().splitlines()
    return r.returncode == 0, said[-1][:160] if said and r.returncode else ""


def memory(pid):
    """Megabytes of a process and all under it, what is shared counted by its part."""
    kids, total = {pid}, 0
    if not sys.platform.startswith("linux"):
        return 0
    table = [tuple(map(int, l.split())) for l in subprocess.check_output(["ps", "-eo", "pid=,ppid="], text=True).splitlines()]
    grew = True
    while grew:
        more = {p for p, up in table if up in kids} - kids
        kids |= more
        grew = bool(more)
    for p in kids:
        try:
            total += sum(int(l.split()[1]) for l in open(f"/proc/{p}/smaps_rollup") if l.startswith("Pss:"))
        except OSError:
            pass
    return total // 1024


def run(agent, task, args, key):
    root = tempfile.mkdtemp(prefix="ideae-compare-")
    repo, home = os.path.join(root, "repo"), os.path.join(root, "home")
    os.makedirs(home)
    prepare(task, repo)
    env = {k: os.environ[k] for k in ("PATH", "LANG", "TERM") if k in os.environ}
    env.update(HOME=home, IDEAE_STATE=os.path.join(root, "state", "state.json"), **{f"XDG_{n}_HOME": os.path.join(home, n.lower()) for n in ("DATA", "CONFIG", "CACHE", "STATE")})
    spec = {"cwd": repo, "journal": os.path.join(root, "chat.jsonl"), "policy": "all", "unasked": True}
    if agent == "ideae":
        spec["own"] = {"provider": args.provider, "base": args.base, "key": key, "model": args.model, "effort": args.effort}
    else:
        model = {"name": args.model, "limit": {"context": args.context, "output": 32000}}
        if args.effort:
            model["options"] = {"reasoningEffort": args.effort}
        config = {"autoupdate": False, "share": "disabled", "model": f"compared/{args.model}", "small_model": f"compared/{args.model}",
                  "provider": {"compared": {"npm": "@ai-sdk/openai-compatible", "name": "Compared", "options": {"baseURL": args.base, "apiKey": key or "none"}, "models": {args.model: model}}}}
        spec["command"] = args.opencode
        spec["env"] = [["OPENCODE_CONFIG_CONTENT", json.dumps(config)]]
    began = time.time()
    host = subprocess.Popen([args.ideae, "--acp-host"], cwd=repo, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, start_new_session=True)
    lines = queue.Queue()

    def read():
        for line in host.stdout:
            lines.put(line)
        lines.put(None)
    threading.Thread(target=read, daemon=True).start()

    def send(m):
        host.stdin.write((json.dumps(m) + "\n").encode())
        host.stdin.flush()

    status, usage, entries, asked, peak, why, looked = "Starting", {}, [], False, 0, "", 0
    try:
        send(spec)
        send({"m": "Attach", "version": 6})
        while True:
            if time.time() - looked > 1:
                peak, looked = max(peak, memory(host.pid)), time.time()
            if time.time() - began > args.minutes * 60:
                why = f"not done in {args.minutes} minutes"
                break
            try:
                line = lines.get(timeout=0.5)
            except queue.Empty:
                continue
            if line is None:
                why = "its host ended"
                break
            try:
                m = json.loads(line)
            except ValueError:
                continue
            # As the app's window does: unanswered, each file is waited for.
            if m.get("m") == "Read":
                send({"m": "Buffer", "request": m["request"], "text": None})
            if m.get("m") == "Hello":
                status, entries = m["thread"]["status"], m["thread"]["entries"]
            op = m.get("op") if m.get("m") == "Op" else None
            if op:
                kind = op["op"]
                if kind == "Status":
                    status = op["status"]
                elif kind == "Usage":
                    usage = op["usage"]
                elif kind == "Push":
                    entries.append(op["entry"])
                elif kind == "Set":
                    entries[op["ix"]] = op["entry"]
                elif kind == "Append" and "text" in entries[op["ix"]]:
                    entries[op["ix"]]["text"] += op["text"]
            if status in ("Idle", "Done") and not asked:
                asked, began = True, time.time()
                send({"m": "Prompt", "text": task["prompt"]})
                status = "Working"
            elif status == "Done":
                break
            elif status == "SignIn" or isinstance(status, dict):
                why = "the key is not taken" if status == "SignIn" else f"it ended: {status.get('Exited')}"
                break
        took = time.time() - began
        peak = max(peak, memory(host.pid))
        try:
            send({"m": "Stop"})
            host.wait(10)
        except (OSError, subprocess.TimeoutExpired):
            pass
    finally:
        try:
            os.killpg(host.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    done, said = checked(task, repo)
    tokens = usage.get("session") or {}
    result = dict(agent=agent, done=done, why=why or said, seconds=round(took, 1), tokens=tokens, usd=usage.get("amount") or 0, memory=peak, entries=len(entries))
    if args.keep:
        result["folder"] = root
    else:
        shutil.rmtree(root, ignore_errors=True)
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--base", required=True, help="the address of an OpenAI-compatible API, as https://api.deepseek.com")
    p.add_argument("--model", required=True)
    p.add_argument("--provider", default="custom", help="its id in ideae (deepseek, zai, moonshotai…): its own ways and prices")
    p.add_argument("--effort", default="")
    p.add_argument("--context", type=int, default=128000, help="what the model holds, for OpenCode")
    p.add_argument("--agents", default="ideae,opencode")
    p.add_argument("--opencode", default="opencode acp")
    p.add_argument("--ideae", default=next((b for b in (os.path.join(HERE, "target", d, "ideae") for d in ("release", "debug")) if os.path.exists(b)), "ideae"))
    p.add_argument("--tasks", default="", help="some of them, by name, a comma between")
    p.add_argument("--folder", help="tasks of your own")
    p.add_argument("--repeat", type=int, default=1)
    p.add_argument("--minutes", type=float, default=10)
    p.add_argument("--max-usd", type=float, default=0)
    p.add_argument("--keep", action="store_true", help="leave each run's folder")
    p.add_argument("--out", help="every run, a line of JSON each")
    args = p.parse_args()
    args.ideae = os.path.abspath(args.ideae) if os.path.exists(args.ideae) else args.ideae
    key = os.environ.get("COMPARE_KEY", "")
    chosen = tasks(args.folder)
    if args.tasks:
        chosen = {name: chosen[name] for name in args.tasks.split(",")}
    results, spent = [], 0
    for name, task in chosen.items():
        for _ in range(args.repeat):
            for agent in args.agents.split(","):
                if args.max_usd and spent >= args.max_usd:
                    print(f"${spent:.2f} spent: stopped here")
                    break
                r = dict(task=name, model=args.model, **run(agent, task, args, key))
                spent += r["usd"]
                results.append(r)
                t = r["tokens"]
                print(f"{name:12} {agent:9} {'done' if r['done'] else 'NOT DONE':9} {r['seconds']:7.1f}s  read {sum(t.get(k, 0) for k in ('input', 'cache_read', 'cache_write')):>8} ({t.get('cache_read', 0)} cached)  wrote {t.get('output', 0):>6}  {r['memory']:>4} MB  {r['why']}", flush=True)
                if args.out:
                    with open(args.out, "a") as f:
                        f.write(json.dumps(r) + "\n")
    print()
    for agent in args.agents.split(","):
        mine = [r for r in results if r["agent"] == agent]
        if mine:
            print(f"{agent:9} {sum(r['done'] for r in mine)} of {len(mine)} done, {sum(r['seconds'] for r in mine):.0f}s, ${sum(r['usd'] for r in mine):.3f} told, {max(r['memory'] for r in mine)} MB at most")


main()
