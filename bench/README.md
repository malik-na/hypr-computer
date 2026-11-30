# Benchmark

Six fixed desktop tasks, each run by Claude Code in headless mode with **only**
the hypr-computer tools: no shell and no file access. For each task, the runner
records whether it passed, how many turns it took, how many screenshots, input
and output tokens, time and cost. It also splits the time: seconds per turn in
the model (`s_per_turn`), seconds the agent waited on tools (`tool_s`), and the
milliseconds the server itself spent (`server_ms`, summed from each step's
timing). `server_ms` is empty for v0.6.1 and older, which don't time their steps. Run those
with `--no-record`: while recording, their `click`, `key`, `scroll`, `move` and
`drag` act and then report an error. Use it to check whether a change actually
makes computer use better.

| Task | What the agent must do | Checked by |
| --- | --- | --- |
| `navigate` | Open a page | The page's record of its visit |
| `form` | Fill in a sign-up form (two text fields, a dropdown, a checkbox) and submit it | The form's record of what was sent |
| `scroll-find` | Find one code in a 500-row table, then enter it in a form at the bottom | The form's record of what was sent |
| `terminal` | Start a terminal and create a file with given contents by typing in it | File contents |
| `cross-app` | Read a code in the browser and write it to a file with a terminal | File contents |
| `private-cookie` | Open a start page, then a page in a private window, and answer its cookie banner | The banner's record of the answer, and of whether it saw the start page's mark in the browser's storage (a private window can't) |

The agent opens every page and app itself: nothing is on the screen when it
starts. The pages come from the bench's own server (`bench/fixture.py`), which
setup starts on the target at `http://127.0.0.1:47137` and teardown stops. A
page records what it is sent there, in `/tmp/hcb/out/records.jsonl`, and the
checks read that file and the agent's output files, never a window title.

Names, codes and target rows are random for each repetition, so a pass can't
come from guessing. Each run's values depend on `--seed`, so two versions see
identical tasks.

## Running

```bash
# against the server installed on the target
python3 bench/run.py --host <ssh-host> --label baseline

# against this working copy (copies the server's files to the target)
python3 bench/run.py --host <ssh-host> --sync . --label my-change --reps 3

# against the Rust daemon: copies rust/ to the target and builds it there,
# or use binaries already on the target with --rust-bin DIR
python3 bench/run.py --host <ssh-host> --target rust --sync . --label rust --reps 3

# v0.8 without some of its extra tools (--disallowedTools for each)
python3 bench/run.py --host <ssh-host> --without batch,wait_for --label v08-no-batch --reps 3

# check setup, teardown and every check, without an agent
python3 bench/run.py --host <ssh-host> --setup-only

python3 bench/compare.py bench/results/A.jsonl bench/results/B.jsonl
```

- `--host local` runs on the Hyprland machine itself. Otherwise the runner uses
  SSH, and the MCP server runs on the target over that SSH connection.
- Setup switches to **workspace 9**, where the agent's windows open; its browser
  uses a throwaway Chromium profile (`/tmp/hcb/chrome`). Teardown closes every
  window on workspace 9, deletes that profile, then returns to the workspace you
  were on. Keep nothing of yours on workspace 9, and don't use the machine while
  a run is going.
- With `--target rust`, the agent connects through `hypr-computer-shim` and works
  on a screen of its own; nothing on your desktop is touched, and teardown only
  stops the bench's server. The runner starts `hypr-computer-daemon` if nothing
  answers on `$XDG_RUNTIME_DIR/hypr-computer/daemon.sock`, and stops it at the
  end. If a daemon, or its systemd socket, is already there, that one is used,
  and the runner says so. The daemon it starts is headless: no live view or
  notice on your desktop. Its system prompt names no desktop or tool; give v0.8
  the same one with `--prompt neutral` to compare the two.
  `server_ms` there is each call's time from reaching the daemon (the action
  log's `time`) to its result reaching the runner, so it includes the trip back;
  the target's clock is matched to the runner's at the start.
- `--without` takes the tools from one configuration. Give each configuration its
  own `--label`; every row also records `target` and `without`.
- `--setup-only` runs each check on the untouched setup, where it must fail,
  then does the task's end state directly (`fixture.py solve`), where it must
  pass.
- The runner uses your Claude Code login, so runs count against your plan.
  One full run cost about $0.50 in notional API terms with `claude-opus-5-5`.
- Results go to `bench/results/` (git-ignored). Raw transcripts include
  screenshots of your screen.
- Use `--reps 3` or more when comparing versions. In single runs, the model's
  choices vary enough to swing the turn count by 30% on one task.
