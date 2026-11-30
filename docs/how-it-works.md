# How it works

[The design](design.md) has the whole picture. In short:

- **One daemon per login session.** A systemd user socket starts `hypr-computer-daemon` when the first agent connects, and starts it again if it crashes.
- **A tiny shim per agent.** Each agent starts `hypr-computer-shim` as its MCP server. The shim only joins the agent's input and output to the daemon's socket, so a session ends the moment its agent does, however it died.
- **A screen of its own for each agent.** `hypr-computer-screen` is a small Wayland compositor built on [Smithay](https://github.com/Smithay/smithay). The agent's apps run on it, one at a time at full size, and the daemon reads its pixels and gives it input directly. Your windows, focus, workspace and pointer are never touched.
- **Live views.** Each screen also shows itself as a window on workspace 10 of your Hyprland desktop, watch-only until you click into it to take over.
- **One guard.** Every tool call passes through one check in the daemon for the stop switch, your limits and a take-over, and is written to your private action log.

## Benchmarks

The [`bench/`](../bench/README.md) folder runs real desktop tasks with Claude Code in headless mode, using only hypr-computer's tools. The tasks are navigating, filling in a form, finding a value in a long page, typing in a terminal, copying between apps, and accepting a cookie banner in a private window. Each answer is checked automatically on the machine.

**Batching and the extra tools.** MacBook Air M1, Hyprland 0.57.2, `claude-opus-5-5`, first five tasks, 3 repetitions:

| Per full run | Core tools only | All tools |
| --- | --- | --- |
| Tasks passed | 15/15 | 15/15 |
| Agent turns | 32.3 | **21.0** (−35%) |
| Cost (notional API) | $0.335 | **$0.324** |
| Time | **58 s** | 64 s |

**`open_url` (v0.6).** Same machine. Open a page in a private window and answer its cookie banner, 3 repetitions:

| Per task | v0.5 | v0.6 |
| --- | --- | --- |
| Passed | 3/3 | 3/3 |
| Agent turns | 4.3 | **3** |
| Time | 18 s | **12 s** |
| Cost (notional API) | $0.085 | **$0.063** |

**Compared with cua-driver 0.57.** Hyprland 0.56.2, first five tasks, 2 repetitions. [cua-driver](https://github.com/trycua/cua) ran as shipped, without its optional Hyprland plugin:

| Per task | hypr-computer v0.4 | cua-driver 0.57 |
| --- | --- | --- |
| Passed | **10/10** | 8/10 |
| Turns | **9.0** | 13.7 |
| Time | **17 s** | 53 s |
| Cost (notional API) | **$0.07** | $0.38 |

Without its plugin, cua-driver refuses mouse input to Chromium on Hyprland, so its agent fell back to the keyboard. Its plugin would likely change this result. cua-driver also has features hypr-computer lacks, such as accessibility trees and support for other operating systems.

These benchmarks are small: a handful of tasks on two machines. Run them yourself with `python3 bench/run.py`.

## Limitations

- Hyprland only, for the live views. Agents' screens work on any Linux session.
- Chromium-family browsers only, for `open_url`.
- X11-only apps don't run on an agent's screen.

## Acknowledgements

hypr-computer is a thin layer over these projects:

| Project | Used for | License |
| --- | --- | --- |
| [Hyprland](https://github.com/hyprwm/Hyprland) | Placing the live views | BSD-3-Clause |
| [Smithay](https://github.com/Smithay/smithay) | The agents' screens | MIT |
| [rmcp](https://github.com/modelcontextprotocol/rust-sdk) | The MCP server | Apache-2.0 |
| [Tokio](https://github.com/tokio-rs/tokio) | The daemon's runtime | MIT |
| [zbus](https://github.com/dbus2/zbus) | Notifications | MIT |
| [pixman](https://gitlab.freedesktop.org/pixman/pixman), [libxkbcommon](https://github.com/xkbcommon/libxkbcommon) | Software rendering and keymaps | MIT |

The ideas for batching, returning a screenshot with an action, `zoom`, window focus, app launching and recording came from [cua](https://github.com/trycua/cua)'s cua-driver (MIT). No code was copied. None of these projects are bundled or modified here; each keeps its own license.

Built and tested on [Omarchy](https://omarchy.org) with Hyprland 0.56 and 0.57, on Apple Silicon MacBooks running Arch Linux ARM.
