# hypr-computer

[![CI](https://github.com/malik-na/hypr-computer/actions/workflows/ci.yml/badge.svg)](https://github.com/malik-na/hypr-computer/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/malik-na/hypr-computer)](https://github.com/malik-na/hypr-computer/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**Let your AI agent use your Hyprland desktop, privately.**

hypr-computer gives agents like Claude Code, Codex, Cursor and Gemini CLI the ability to see your screen and use your mouse and keyboard. It runs entirely on your machine, with no account, no cloud service and no telemetry.

## Install

```bash
curl -fsSL malik-na.github.io/hypr-computer | bash
```

You need Linux on x86-64 or ARM64, systemd's user manager, and Hyprland to watch your agents live (tested on 0.57.2). For `open_url` you also need a Chromium-family browser. The installer shows its plan and asks before it changes anything. It downloads prebuilt binaries, sets everything up, including your agents, and never uses `sudo`. If its self-check fails during an update, it puts the previous version back.

Then restart your agent and ask it something like *"Open github.com in a private window"*. The agent works on [a screen of its own](docs/reference.md#the-agents-screen), so you can keep using yours. To see what it's doing, press Super+0 or run `hypr-computer watch`.

Using another agent, such as VS Code, Zed or Cline? See [Connecting your agent](docs/clients.md).

## Everyday use

| Command | What it does |
| --- | --- |
| `hypr-computer watch` | Watch the agents at work on workspace 10. Super+0 shows it too. Click into a view to take over; press Escape twice to hand back |
| `hypr-computer stop` | Stop all agents from clicking, typing or taking screenshots, instantly |
| `hypr-computer resume` | Let them continue |
| `hypr-computer allow foot,browser --for 30m` | Keep agents to these apps for 30 minutes |
| `hypr-computer log <agent>` | See what an agent did |
| `hypr-computer update` | Install the latest release, then restart your agents |
| `hypr-computer check` | Check that everything works |
| `hypr-computer uninstall` | Remove hypr-computer. Your saved browser profiles stay |

Updates install tested releases only, and roll back on their own if something goes wrong. [The reference](docs/reference.md#the-hypr-computer-command) lists every command.

## Private and safe

- **Your screen stays yours.** Each agent opens apps and pages on a screen of its own, and your windows, workspace and keyboard focus are left alone. You watch it on workspace 10, and you can take over by clicking into it.
- **Nothing leaves your machine.** hypr-computer has no account, no telemetry and no network access of its own, apart from the proxy its browsers go through. Screenshots go only to your agent, which sends them to its own model provider.
- **You set the limits.** `hypr-computer allow foot,browser --for 30m` keeps agents to the apps you name, `--sites` keeps their browsers to the sites you name, and `--read-only` lets them only look.
- **You'll always know.** A notification appears when an agent starts working and says where to watch it. It stays until you press **OK** or **Stop agent**.
- **Password managers are off-limits.** Agents can't launch or see 1Password, Bitwarden, KeePassXC or system password prompts, and their windows are never shown.
- **Every action is logged**, for you only, and kept 3 days by default: `hypr-computer log <agent>`.

## Troubleshooting

| Problem | Fix |
| --- | --- |
| The agent has no hypr-computer tools | Restart the agent. Still missing? Run `hypr-computer check` |
| You can't see what the agent is doing | Press Super+0 or run `hypr-computer watch`. Still nothing? Run `hypr-computer check` |
| The agent can't see the screen | Your agent or model can't read images. See [Connecting your agent](docs/clients.md#requirements) |
| Actions say "Stopped by the user" | Run `hypr-computer resume` |
| `open_url` says there is no browser | Install Chromium, or point `HYPR_COMPUTER_BROWSER` at a Chromium-family browser. See [Settings](docs/reference.md#settings) |
| `hypr-computer: command not found` | Add `~/.local/bin` to your `PATH` |

## Learn more

- [Connecting your agent](docs/clients.md): setup for every supported agent
- [Reference](docs/reference.md): installing, updating, tools, commands, limits, profiles, the action log, settings and privacy in detail
- [How it works](docs/how-it-works.md): internals, limitations and credits
- [For AI agents and contributors](AGENTS.md): setup steps for agents, plus development notes

## License

[MIT](LICENSE)
