from __future__ import annotations

import json
import random
import shlex
import string
from dataclasses import dataclass
from pathlib import Path

BENCH = "/tmp/hcb"
WORKSPACE = 9
PORT = 47137
URL = f"http://127.0.0.1:{PORT}"
FIXTURE = Path(__file__).with_name("fixture.py").read_text()

SESSION = f"""
set -e
export XDG_RUNTIME_DIR=/run/user/$(id -u)
export WAYLAND_DISPLAY=${{WAYLAND_DISPLAY:-$(ls $XDG_RUNTIME_DIR | grep -m1 '^wayland-[0-9]*$')}}
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t $XDG_RUNTIME_DIR/hypr | head -1)
B={BENCH}
"""


def heredoc(path: str, content: str) -> str:
    return f"cat > {path} <<'HCB_EOF'\n{content}\nHCB_EOF\n"


# The bench's server (fixture.py), fresh for each task: the agent opens its pages, which record what they're
# sent. Nothing is put on a screen before the agent starts, since the Rust agent's screen exists only once
# it connects.
FIXTURES = f"""
pkill -f "$B/fixture.py serve" 2>/dev/null || true
rm -rf $B/out $B/www $B/fixture.ready $B/pids
mkdir -p $B/out $B/www
{heredoc("$B/fixture.py", FIXTURE)}
nohup python3 $B/fixture.py serve $B {PORT} </dev/null >$B/fixture.log 2>&1 & echo $! >> $B/pids
for i in $(seq 1 50); do [ -f $B/fixture.ready ] && break; sleep 0.1; done
[ -f $B/fixture.ready ] || {{ cat $B/fixture.log; exit 1; }}
"""

# v0.8 works on the user's screen: its tasks run on workspace 9, with a throwaway browser profile. The agent
# may also open windows on v0.8's agent display. Prep notes the windows already open, which are never closed.
WINDOWS = "hyprctl -j clients | python3 -c 'import json,sys;[print(c[\"pid\"]) for c in json.load(sys.stdin)]'"
DESKTOP_PREP = f"""
{WINDOWS} > $B/windows_before
hyprctl -j activeworkspace | python3 -c 'import json,sys;print(json.load(sys.stdin)["id"])' > $B/prev_ws
hyprctl dispatch 'hl.dsp.focus({{workspace = {WORKSPACE}}})' >/dev/null
"""

STOP_FIXTURES = """
for p in $(cat $B/pids 2>/dev/null); do kill $p 2>/dev/null || true; done
"""

# Closes the windows the agent opened on workspace 9 or the agent display, and removes the browser profile.
# A failure here stops the run (set -e), since the next task would start among this one's windows.
AGENTS_WINDOWS = ("hyprctl -j clients | python3 -c 'import json,sys;old=set(open(sys.argv[1]).read().split());"
                  "[print(c[\"pid\"]) for c in json.load(sys.stdin) if str(c[\"pid\"]) not in old and "
                  f"c[\"workspace\"].get(\"name\") in (\"{WORKSPACE}\",\"hypr-computer\",\"special:hypr-computer\")]' "
                  "$B/windows_before")
DESKTOP_TEARDOWN = f"""
new=$({AGENTS_WINDOWS})
for p in $new; do kill $p 2>/dev/null || true; done
pkill -f -- "--user-data-dir=$B/chrome" 2>/dev/null || true
for i in $(seq 1 50); do left=$({AGENTS_WINDOWS}); [ -z "$left" ] && break; sleep 0.1; done
[ -z "$left" ] || {{ echo "windows the agent opened are still open: pids $left" >&2; exit 1; }}
rm -rf $B/chrome
prev=$(cat $B/prev_ws 2>/dev/null || echo 1)
hyprctl dispatch "hl.dsp.focus({{workspace = $prev}})" >/dev/null
"""


def page(body: str, script: str = "") -> str:
    record = ("function record(o){return fetch('/record',{method:'POST',"
              "headers:{'Content-Type':'application/json'},body:JSON.stringify(o)})}")
    return f"""<!doctype html><html><head><meta charset=utf-8><title>Bench</title>
<style>body{{font:18px system-ui;margin:40px;max-width:800px}}input,select,button{{font:18px system-ui;margin:6px 0;padding:6px}}
label{{display:block;margin-top:12px}}</style></head><body>{body}<script>{record};{script}</script></body></html>"""


SENT = "document.body.insertAdjacentHTML('beforeend','<p><b>Sent.</b></p>')"


@dataclass
class Task:
    id: str
    prompt: str
    pages: dict[str, str]  # served at URL/<name>
    want: dict  # what a pass leaves behind, as fixture.py checks it
    max_turns: int = 30

    @property
    def setup(self) -> str:
        return "".join(heredoc(f"$B/www/{name}", html) for name, html in self.pages.items())

    @property
    def check(self) -> str:
        return f"python3 $B/fixture.py check $B {shlex.quote(json.dumps(self.want))}\n"

    @property
    def solve(self) -> str:
        return f"python3 $B/fixture.py solve $B {PORT} {shlex.quote(json.dumps(self.want))}\n"


def make_tasks(rng: random.Random) -> list[Task]:
    tasks: list[Task] = []

    token = "".join(rng.choices(string.ascii_lowercase, k=8))
    tasks.append(Task(
        id="navigate",
        prompt=f"Open {URL}/welcome.html?{token} in a web browser.",
        pages={"welcome.html": page("<h1>Welcome</h1>",
                                    "record({task:'navigate',token:location.search.slice(1)})")},
        want={"records": [{"task": "navigate", "token": token}]},
    ))

    name = "Ada " + rng.choice(["Lovelace", "Byron", "King", "Hopper"])
    email = "".join(rng.choices(string.ascii_lowercase, k=6)) + "@example.org"
    plan = rng.choice(["Basic", "Pro", "Team"])
    form = page(
        """<h1>Sign up</h1><form id=f>
<label>Full name <input id=name></label><label>Email <input id=email></label>
<label>Plan <select id=plan><option>Choose…</option><option>Basic</option><option>Pro</option><option>Team</option></select></label>
<label><input type=checkbox id=terms> I accept the terms</label><button type=submit>Submit</button></form>""",
        f"""document.getElementById('f').onsubmit=e=>{{e.preventDefault();
const v=id=>document.getElementById(id);
record({{task:'form',name:v('name').value,email:v('email').value,plan:v('plan').value,terms:v('terms').checked}}).then(()=>{SENT})}};""")
    tasks.append(Task(
        id="form",
        prompt=(f"Open the sign-up form at {URL}/form.html in a web browser. Fill it in with full name "
                f"\"{name}\", email \"{email}\", plan \"{plan}\", tick the terms checkbox, and submit it."),
        pages={"form.html": form},
        want={"records": [{"task": "form", "name": name, "email": email, "plan": plan, "terms": True}]},
    ))

    target = rng.randint(300, 470)
    codes = {i: "".join(rng.choices(string.ascii_uppercase + string.digits, k=6)) for i in range(1, 501)}
    rows = "".join(f"<tr><td>Item {i}</td><td>{codes[i]}</td></tr>" for i in range(1, 501))
    long_page = page(
        f"<h1>Inventory</h1><table>{rows}</table><h2>Check-in</h2><form id=f>"
        "<label>Code <input id=code></label><button type=submit>Check in</button></form>",
        "document.getElementById('f').onsubmit=e=>{e.preventDefault();"
        f"record({{task:'scroll-find',code:document.getElementById('code').value.trim()}}).then(()=>{SENT})}};")
    tasks.append(Task(
        id="scroll-find",
        prompt=(f"Open the inventory table at {URL}/inventory.html in a web browser. Find the code for "
                f"Item {target}, then type that code into the Check-in form at the bottom of the page and "
                "submit it."),
        pages={"inventory.html": long_page},
        want={"records": [{"task": "scroll-find", "code": codes[target]}]},
        max_turns=40,
    ))

    word = rng.choice(["amber", "cobalt", "saffron", "teal"]) + str(rng.randint(10, 99))
    tasks.append(Task(
        id="terminal",
        prompt=(f"Start a terminal (foot), and use it to create the file {BENCH}/out/hello.txt containing "
                f"exactly the text: hello {word}"),
        pages={},
        want={"file": ["out/hello.txt", f"hello {word}"]},
    ))

    secret = str(rng.randint(100000, 999999))
    card = page(f"<h1>Your verification code</h1><p style='font-size:48px;letter-spacing:6px'>{secret}</p>")
    tasks.append(Task(
        id="cross-app",
        prompt=(f"Open {URL}/code.html in a web browser: it shows a verification code. Then start a terminal "
                f"(foot) and use it to write that code into the file {BENCH}/out/code.txt (just the digits)."),
        pages={"code.html": card},
        want={"file": ["out/code.txt", secret]},
    ))

    # A private window has storage of its own: the banner page reports whether it sees the start page's mark.
    pick = rng.choice(["Accept all", "Reject all"])
    cookie = page(
        "<h1>Daily News</h1>" + "<p>Lorem ipsum dolor sit amet, consectetur adipiscing elit.</p>" * 12 +
        """<div id=banner style="position:fixed;left:0;right:0;bottom:0;background:#222;color:#fff;padding:24px">
We use cookies to improve your experience.
<button onclick="done('Accept all')">Accept all</button> <button onclick="done('Reject all')">Reject all</button>
<button onclick="alert('Settings')">Settings</button></div>""",
        "function done(v){document.getElementById('banner').remove();"
        "record({task:'private-cookie',page:'cookie',choice:v,marker:localStorage.getItem('hcb')})}")
    start = page("<h1>Start page</h1>",
                 "const id=Math.random().toString(36).slice(2);localStorage.setItem('hcb',id);"
                 "record({task:'private-cookie',page:'start',id})")
    tasks.append(Task(
        id="private-cookie",
        prompt=(f"Open {URL}/start.html in a web browser. Then open {URL}/news.html in a private (incognito) "
                f"window and answer its cookie banner with \"{pick}\"."),
        pages={"start.html": start, "news.html": cookie},
        want={"records": [{"task": "private-cookie", "page": "start"},
                          {"task": "private-cookie", "page": "cookie", "choice": pick, "marker": None}]},
    ))
    return tasks


SYSTEM_PROMPT = (
    "You are operating a Linux desktop (Hyprland) through the hypr-computer tools only. "
    "Take a screenshot to see the screen. Coordinates are pixels in the latest screenshot. "
    "Only interact with the windows on the current workspace. When the task is done, reply DONE."
)

GENERIC_SYSTEM_PROMPT = (
    "You are operating a Linux desktop (Hyprland) through the tools of the connected MCP server only. "
    "Only interact with the windows on the current workspace. When the task is done, reply DONE."
)

# For the Rust daemon, whose agent has a screen of its own: no desktop, no workspace, no tool named.
NEUTRAL_SYSTEM_PROMPT = (
    "You are operating a computer through the tools of the connected MCP server only. "
    "When the task is done, reply DONE."
)
