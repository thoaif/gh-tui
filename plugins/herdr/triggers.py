"""Choose PR prompts in a Herdr popup and observe PRs on the plugin's show calls."""

import fcntl
import json
import os
import re
import select
import shutil
import subprocess
import sys
import termios
import textwrap
import time
import tty
from contextlib import contextmanager
from pathlib import Path
from urllib.parse import quote

LABELS = {
    "head_changed": "New commits",
    "updated": "Any PR update",
    "status_changed": "Any status change",
}


def configured(settings):
    rules = settings.get("triggers", [])
    if not isinstance(rules, list):
        raise ValueError("Use one [[plugin.herdr.settings.triggers]] table per trigger.")
    seen = set()
    for rule in rules:
        if not isinstance(rule, dict) or set(rule) != {"when", "prompt"}:
            raise ValueError("Each trigger needs a when and a prompt.")
        when, prompt = rule["when"], rule["prompt"]
        if not isinstance(when, str) or not (
            when in LABELS or re.fullmatch(r"status:[a-z0-9_-]+", when)
        ):
            raise ValueError("Use head_changed, updated, status_changed or status:ID for when.")
        if when in seen:
            raise ValueError(f"Duplicate trigger for {when}. Keep one prompt per trigger.")
        seen.add(when)
        if (not isinstance(prompt, str) or not prompt.strip()
                or not prompt.replace("\n", " ").isprintable()):
            raise ValueError(f"Give {when} a nonempty prompt without control characters.")
    return rules


@contextmanager
def locked(path):
    # A popup and more than one gh-tui may be open for the same repository.
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.with_suffix(".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield json.loads(path.read_text()) if path.exists() else {"watches": []}


def save(path, state):
    text = json.dumps(state, ensure_ascii=False)
    if path.exists() and path.read_text() == text:
        return
    temp = path.with_suffix(".tmp")
    temp.write_text(text)
    temp.replace(path)


def changes(old, pr):
    if pr["head_oid"] != old["head_oid"]:
        yield "head_changed"
    if pr["updated_at"] != old["updated_at"]:
        yield "updated"
    if pr.get("status_id") != old["status_id"]:
        yield "status_changed"
        if pr.get("status_id"):
            yield "status:" + pr["status_id"]


def observe(path, request, deadline):
    if "prs_fetched_at" not in request:
        raise ValueError("Update gh-tui to use PR triggers.")
    if request["prs_fetched_at"] is None:
        return  # Only issues have loaded so far.
    # Jiff writes UTC, with optional fractional seconds before the Z.
    fetched = request["prs_fetched_at"].removesuffix("Z")
    with locked(path) as state:
        if fetched < state.get("fetched", ""):
            return
        state["fetched"] = fetched
        before = state.get("prs", {})
        try:
            rules = configured(request.get("settings", {}))
            state.pop("error", None)
        except ValueError as error:
            # Keep the other Herdr features working. Explain the problem in the popup.
            rules = []
            state["error"] = str(error)
        if not rules and "error" not in state:
            path.unlink(missing_ok=True)
            return
        unchanged = {r["when"] for r in rules if r in state.get("rules", [])}
        state["rules"] = rules
        prs = {str(entry["pr"]["number"]): entry["pr"] for entry in request["prs"]}
        state["prs"] = {
            number: {k: pr.get(k) for k in ("head_oid", "updated_at", "status_id")}
            for number, pr in prs.items()
        }
        for watch in state["watches"]:
            number = watch["target"]["number"]
            watch["enabled"] = [when for when in watch["enabled"] if when in unchanged]
            if number not in before or number not in prs:
                watch["enabled"] = []
                continue
            pending = set(watch["pending"]).union(changes(before[number], prs[number]))
            watch["pending"] = [when for when in watch["enabled"] if when in pending]
        state["watches"] = [w for w in state["watches"] if w["enabled"]]
        save(path, state)
        for watch in state["watches"]:
            number = watch["target"]["number"]
            if not watch["pending"]:
                continue
            url = prs[number]["url"]
            if not re.fullmatch(r"https://[a-zA-Z0-9.-]+(:[0-9]+)?/[\w.-]+/[\w.-]+/pull/" + number, url):
                continue
            if time.time() + 1 > deadline:
                break
            deliver(path, state, watch, url)


def agents():
    result = subprocess.run(
        ["herdr", "agent", "list"], capture_output=True, timeout=1, check=True
    )
    for pane in json.loads(result.stdout)["result"]["agents"]:
        session = pane.get("agent_session") or {}
        agent, identity = pane.get("agent"), session.get("value")
        if session.get("kind") != "id" or session.get("agent") != agent:
            continue
        if all(isinstance(s, str) and s and s.isprintable() for s in (agent, identity)):
            yield pane, {"agent": agent, "id": identity}


def deliver(path, state, watch, url):
    target = watch["target"]
    session = {"agent": target["agent"], "id": target["id"]}
    try:
        panes = [p for p, who in agents() if who == session]
    except (subprocess.SubprocessError, ValueError):
        return  # Herdr is unavailable. Leave the prompt pending.
    if len(panes) != 1 or panes[0].get("agent_status") not in ("idle", "done"):
        return
    prompts = [rule["prompt"].replace("{url}", url)
               for rule in state["rules"] if rule["when"] in watch["pending"]]
    if not prompts:
        return
    # Claim first. If gh-tui stops the plugin during submission, never send a second time.
    pending, watch["pending"] = watch["pending"], []
    save(path, state)
    command = ["herdr", "agent", "prompt", panes[0]["pane_id"], "--", "\n\n".join(prompts)]
    try:
        result = subprocess.run(command, capture_output=True, timeout=0.8)
        if result.returncode == 0:
            return
        if json.loads(result.stderr).get("error", {}).get("code") == "agent_blocked":
            # Herdr explicitly rejected this before sending any input.
            watch["pending"] = pending
            save(path, state)
            return
    except (ValueError, subprocess.TimeoutExpired):
        pass
    raise ValueError(f"Check #{target['number']}. Herdr did not confirm the prompt.")


def label(when):
    if when.startswith("status:"):
        return "Status becomes " + when[7:].replace("_", " ").title()
    return LABELS[when]


@contextmanager
def keyboard():
    if not sys.stdin.isatty():
        yield
        return
    original = termios.tcgetattr(0)
    try:
        tty.setcbreak(0)
        print("\x1b[?1049h\x1b[?25l", end="")
        yield
    finally:
        termios.tcsetattr(0, termios.TCSADRAIN, original)
        print("\x1b[0m\x1b[?25h\x1b[?1049l", end="", flush=True)


def key():
    char = os.read(0, 1)
    if char != b"\x1b":
        return char
    seq = b""
    while len(seq) < 2 and select.select([0], [], [], 0.06)[0]:
        part = os.read(0, 1)
        if not part:
            break
        seq += part
    return {b"[A": b"k", b"[B": b"j", b"": b"\x1b"}.get(seq, b"?")


def choose(title, rules, enabled, pending):
    selected = page = 0
    with keyboard():
        while True:
            width, height = shutil.get_terminal_size()
            width = max(10, width - 4)
            count = max(1, min(len(rules), height - 10))
            start = max(0, min(selected - count // 2, len(rules) - count))
            lines = [title[0], f"{title[1]}   ·   {len(enabled)} enabled", ""]
            for i in range(start, start + count):
                when = rules[i]["when"]
                mark = "x" if when in enabled else " "
                queued = " · pending" if when in pending and when in enabled else ""
                lines.append(f"{'>' if selected == i else ' '} [{mark}] {label(when)}{queued}")
            rule = rules[selected]
            prompt = [part for line in rule["prompt"].split("\n")
                      for part in (textwrap.wrap(line, width) or [""])]
            size = max(1, height - count - 8)
            pages = (len(prompt) + size - 1) // size
            page = min(page, pages - 1)
            more = f"    {page + 1}/{pages}   [ ] Page" if pages > 1 else ""
            lines += ["", f"Prompt{more}   ·   {rule['when']}",
                      *prompt[page * size:(page + 1) * size]]
            lines += [""] * (height - len(lines) - 2)
            lines.append("↑↓ Move   Space Toggle   Enter Save   Esc Cancel"
                         if width >= 48 else "↑↓  Space  Enter Save  Esc Back")
            lines = ["  " + line[:width] for line in lines]
            if sys.stdout.isatty():
                lines[0] = "\x1b[1m" + lines[0] + "\x1b[0m"
                row = 3 + selected - start
                lines[row] = "\x1b[7m" + lines[row].ljust(width + 2) + "\x1b[0m"
                lines[4 + count] = "\x1b[1m" + lines[4 + count] + "\x1b[0m"
            print("\x1b[H\x1b[2J" + "\n".join(lines), end="", flush=True)
            pressed = key()
            if pressed in (b"", b"\x1b", b"q"):
                return None
            if pressed in (b"\n", b"\r"):
                return [r["when"] for r in rules if r["when"] in enabled]
            if pressed == b" ":
                enabled.symmetric_difference_update([rules[selected]["when"]])
            if pressed in (b"j", b"k"):
                selected = (selected + (1 if pressed == b"j" else -1)) % len(rules)
                page = 0
            if pressed in (b"[", b"]"):
                page = (page + (1 if pressed == b"]" else -1)) % pages


def popup(number, tab, pane):
    url = subprocess.check_output(["git", "remote", "get-url", "origin"], text=True).strip()
    match = re.search(r"[:/]([\w.-]+/[\w.-]+)$", url.removesuffix(".git"))
    if not match:
        raise ValueError("This checkout needs an origin remote for OWNER/NAME.")
    repo = match[1].lower()
    data = os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share"
    path = Path(data) / "gh-tui/herdr" / (quote(repo, safe="") + ".triggers.json")
    target = next((who for p, who in agents()
                   if p["pane_id"] == pane and p["tab_id"] == tab), None)
    if not target:
        raise ValueError("Focus a live agent reporting a session ID and reopen the popup.")
    target["number"] = number
    with locked(path) as state:
        if "error" in state:
            raise ValueError(state["error"])
        rules = state.get("rules")
        if not rules:
            raise ValueError("Set [[plugin.herdr.settings.triggers]] and run gh-tui for " + repo)
        if number not in state["prs"]:
            raise ValueError(f"Open gh-tui for {repo} and check that #{number} is an open PR.")
        current = next((w for w in state["watches"] if w["target"] == target), {})
    title = [f"PR triggers    {repo} #{number}", f"{target['agent']} · session …{target['id'][-8:]}"]
    enabled = choose(title, rules, set(current.get("enabled", [])), current.get("pending", []))
    if enabled is None:
        return
    with locked(path) as state:
        if rules != state.get("rules") or number not in state["prs"]:
            raise ValueError("The PR or triggers changed. Reopen the popup.")
        pending = [when for w in state["watches"] if w["target"] == target
                   for when in w["pending"] if when in enabled]
        state["watches"] = [w for w in state["watches"] if w["target"] != target]
        if enabled:
            state["watches"].append({"target": target, "enabled": enabled, "pending": pending})
        save(path, state)


if __name__ == "__main__":
    os.umask(0o077)
    try:
        if sys.argv[1] == "show":
            observe(Path(sys.argv[2]), json.load(sys.stdin), float(sys.argv[3]) + 4)
        else:
            popup(*sys.argv[2:])
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        sys.exit(f"PR triggers: {error}")
