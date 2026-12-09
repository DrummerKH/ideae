#!/usr/bin/env python3
"""src/ui_scale.rs wraps gpui's Platform and PlatformWindow. A method a newer gpui adds with a body of its own would
be taken by the wrapper as that body, not as the system's: the window would quietly lose what it does. Every
method of the two traits is to be in the wrapper, but those named here."""
import json, re, subprocess, sys
from pathlib import Path

# Only in gpui's own tests, or behind a feature of gpui's that ideae does not turn on.
LEFT_OUT = {"as_test", "render_to_image", "set_exclusive_edge"}

root = Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1"], cwd=root, capture_output=True, check=True).stdout)
gpui = next(p for p in meta["packages"] if p["name"] == "gpui-fast")
platform = (Path(gpui["manifest_path"]).parent / "src" / "platform.rs").read_text()
ours = (root / "src" / "ui_scale.rs").read_text()


def block(text, opening):
    start = text.index(opening)
    end = re.compile(r"^}", re.M).search(text, start).start()
    return text[start:end]


def methods(text):
    return set(re.findall(r"^    fn (\w+)", text, re.M))


missing = []
for trait, wrapper in [("Platform", "impl Platform for Scaled {"), ("PlatformWindow", "impl PlatformWindow for ScaledWindow {")]:
    declared = methods(block(platform, f"pub trait {trait}"))
    wrapped = methods(block(ours, wrapper))
    missing += [f"{trait}::{name}" for name in sorted(declared - wrapped - LEFT_OUT)]

if missing:
    print("src/ui_scale.rs does not pass on what gpui's platform traits have:", file=sys.stderr)
    for name in missing:
        print(f"  {name}", file=sys.stderr)
    print("Pass each on to the system's (scaled where it is a place or a size), or name it in LEFT_OUT with why.", file=sys.stderr)
    sys.exit(1)
