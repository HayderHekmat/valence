<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/saydo-logo-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/saydo-logo-light.svg" />
    <img src="docs/assets/saydo-logo-light.svg" alt="Saydo" width="312" height="96" />
  </picture>
</p>

<h1 align="center">Safe Local AI Agent Harness for Windows, Linux &amp; macOS</h1>

<p align="center">
<a href="https://github.com/HayderHekmat/saydo/actions/workflows/security.yml"><img src="https://github.com/HayderHekmat/saydo/actions/workflows/security.yml/badge.svg" alt="Security checks: cargo audit, gitleaks, Kani formal proofs, and proxy safety benchmark" /></a>
<img src="https://img.shields.io/badge/proxy%20safety-32%2F32%20TPR%20%C2%B7%200%25%20FPR-4ADE80?style=flat&amp;labelColor=09090B" alt="Proxy safety benchmark: 32/32 adversarial caught, 0% false positives" />
<img src="https://img.shields.io/badge/Kani%20proofs-5%2F5%20verified-4ADE80?style=flat&amp;labelColor=09090B" alt="Formally verified saydo-sentinel policy core with Kani" />
<img src="https://img.shields.io/badge/Rust-2024%20edition-09090B?style=flat&amp;logo=rust&amp;logoColor=white" alt="Written in Rust, 2024 edition" />
<img src="https://img.shields.io/badge/unsafe-forbidden-FF2D38?style=flat" alt="No unsafe code: forbid(unsafe_code)" />
<a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-09090B?style=flat" alt="License: Apache-2.0" /></a>
<img src="https://img.shields.io/badge/platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-09090B?style=flat" alt="Prebuilt binaries for Windows, Linux, and macOS" />
</p>

<h2 align="center">Say it, approve it, done. A safe, sandboxed team of AI coding agents works inside one folder on your computer, asks before it changes anything, and gives you a verifiable receipt for everything it did.</h2>

<p align="center">
Saydo is a <b>safe, local-first AI agent harness written in Rust</b> for <b>Windows, Linux, and macOS</b>: one single binary (<code>saydo.exe</code> on Windows, <code>saydo</code> on Linux and macOS), zero unsafe code (<code>#![forbid(unsafe_code)]</code>), no Node.js, no Docker, and no installer. A team of autonomous coding agents works inside a jailed folder with <b>default-on OS-level sandboxing</b> (Windows AppContainer, Linux Landlock/seccomp, macOS Seatbelt), a <b>formally verified policy core</b> (Kani), <b>Plan-first human-in-the-loop approval</b>, <b>SHA-256 receipts with one-click revert</b>, a <b>hash-chained audit log</b>, and an embedded <b>LLM safety &amp; DLP firewall proxy</b> (<code>saydo proxy</code>) for external coding agents. On <b>Windows</b>, Saydo also includes <b>Saydo voice</b>—a hands-free voice agent with a floating desktop cursor orb—to create agents and teams, set goals, switch models or effort, and control desktop windows. Bring your own model: <b>Gemini 4, Claude, OpenAI, OpenRouter, DeepSeek, Mistral, xAI, Ollama, LM Studio, llama.cpp</b>, any OpenAI-compatible server, or a local CLI such as <b>Claude Code, Codex CLI, Gemini CLI, Hermes Agent, OpenClaw or Antigravity</b>. MCP servers, webhooks, skills, and routines are built in.
</p>

<h3 align="center"><a href="#install"><ins>Install</ins></a> &nbsp;·&nbsp; <a href="#quick-start"><ins>Quick start</ins></a> &nbsp;·&nbsp; <a href="#what-you-can-do"><ins>What you can do</ins></a> &nbsp;·&nbsp; <a href="#saydo-skydive-and-freefall"><ins>Compared with Skydive and Freefall</ins></a> &nbsp;·&nbsp; <a href="#known-limits"><ins>Known limits</ins></a></h3>

<p align="center">
<img src="docs/img/demo.gif" alt="Saydo in demo mode: the menu switches between Chats, Tools and Cell, two agents answer one request side by side in the team room, and the Verifier proposes a plan that is approved and leaves a receipt with file hashes and a diff" width="960" />
</p>

## What Saydo is

Saydo is an agent harness written in Rust that works with any of the [supported models and local CLIs](#supported-models-and-local-clis); its prompt caching and tier ladder are tuned for Gemini 4. You start one program, it opens a page in your browser, and you talk to a small team of agents:

- A **co-worker** reads and writes files and runs the commands you have allowed.
- An **advisor** only reads, and gives a second opinion.
- **Coder** is the embedded coding agent with targeted `fs.edit` edits, `Code`/`Ask`/`Debug`/`Review` modes, and inline git diffs.
- **SaydoClaw** is a personal autonomous assistant in the OpenClaw style with workspace identity notes (`IDENTITY.md`, `USER.md`), `HEARTBEAT.md` scheduled checks, persistent memory, and Sentinel gating.
- The **team room** lets several of them answer one request side by side.

The agents work in one folder that you choose, for example a code repository. Everything Saydo stores about that folder (chats, notes, skills, the activity log) is a plain file inside it.

Saydo is a local program with a browser UI. It is not a hosted service, and it has no installer: you download a single binary from the [latest release](https://github.com/HayderHekmat/saydo/releases/latest) (Windows x64, Windows ARM64, Linux x64, or macOS Apple Silicon—or build it from source), start it, and it serves the UI on `127.0.0.1`.

The menu on the left has an icon rail with nine views and, at its foot, **Settings**, **Restart** and **Quit**. The views are **Team Room**, **Roam** (shared whiteboard &amp; live call), **Plugins &amp; Extensions** (with a count of plugins waiting for approval), **Coder**, **Plans &amp; Approvals** (with a count of plans waiting for you), **Audit Log**, **Vault** (secrets), **MCP Servers** and **Routing &amp; Costs**. Restart starts a fresh server on the same address and folder, and the page reloads by itself. Quit stops Saydo. On Windows the stopped page has a **Start Saydo** button: each start registers the `saydo://` link for your Windows user (`HKCU\Software\Classes\saydo`, no admin), which only starts the same server again and ignores the rest of the link. The browser asks once before it opens `saydo.exe`. To remove the link, delete that registry key. The page also reconnects by itself once Saydo answers again. The vault lives in memory only, so both empty it. Below them, **Chats** lists the teams and agents (co-workers and advisors), **Tools** opens routines, MCP servers, the agent hierarchy and the activity map, and **Cell** holds the work folder, the allowed command prefixes and the agent settings. The strip at the bottom shows the folder, the server address and the model in use.

<p align="center">
<img src="docs/img/team-room.png" alt="The Saydo team room in the browser: the menu with the Chats, Tools and Cell switcher, the list of agents, the room's opening question and the message box" width="960" />
</p>

## Features

<table>
<tr>
<td width="50%" valign="middle">

### Plan first: nothing changes before you agree

With **Plan first** the agent looks around read-only and proposes steps. You approve, edit or decline the plan. Until then it cannot write a file or run a command.

[How plans work →](#what-you-can-do)

</td>
<td width="50%">
<img src="docs/img/plan.png" alt="A Saydo plan card waiting for approval, with the buttons Approve and run, Edit plan and Decline" width="100%" />
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### Receipts and a verifiable audit log

Every reply has a receipt: the model used, the cost, each step, the exit code of each command, and for each file written its SHA-256 before and after with the exact diff—plus a one-click **Revert** (or **Delete created file**) button that verifies the current file hash before restoring the pre-edit snapshot and logs the revert in the hash-chained ledger.

*The receipt in this picture shows sample data. The demo agent writes no file.*

[Safety →](#safety)

</td>
<td width="50%">
<img src="docs/img/receipt.png" alt="A Saydo receipt showing file hashes before and after, the exact diff and a command's exit code" width="100%" />
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### Embedded Coder: edits, checks, terminal, and git

Pick **Coder** in the sidebar or left rail (`Ctrl+Alt+C`), or add one under **+ Agent**. Switch between **Code**, **Ask** (read-only), **Debug**, and **Review** (read-only). Targeted `fs.edit` changes (including CRLF-safe edits on Windows) record SHA-256 receipts, optional `RULES.md` loads into the prefix frame, and inside a git folder the status pill opens the working-tree status, diff, and recent log. Open **Terminal** in the chat header to watch live-streamed `shell.exec` output, run commands in the active folder with a configurable timeout (1–60 min), and send output straight back to chat.

[How to use Coder →](#what-you-can-do)

</td>
<td width="50%">
<img src="docs/img/coder.jpg" alt="The embedded Coder agent inside Saydo with its Code, Ask, Debug, and Review modes, git status pill, RULES.md indicator, and inline diff preview" width="100%" />
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### SaydoClaw: personal autonomous assistant (OpenClaw style)

Direct, crisp workspace assistant with zero filler. Loads optional `.saydo/IDENTITY.md`, `USER.md`, and `HEARTBEAT.md` notes on demand (root fallbacks work too). A `HEARTBEAT.md` file automatically becomes a virtual scheduled routine (`cron: <5-field expr>` first line, or hourly by default), while every tool call and shell command stays gated by **Sentinel**.

*The reply in this picture shows sample output.*

[How to use SaydoClaw →](#what-you-can-do)

</td>
<td width="50%">
<img src="docs/img/saydoclaw.png" alt="SaydoClaw inside Saydo with its Personal assistant subtitle, crab mascot, and concise workspace and heartbeat summary" width="100%" />
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### Library: reusable agents, teams, goals, workflows &amp; plugins

Open **Library** from the left rail (or **From library** on an empty chat) to browse built-in templates—including **Automation** (`SaydoN8n`, `SaydoZ`, `Lead Team`), **Apify &amp; Scraping** presets, and **Extensions** (`CodeBurn`, `Snow Overlay`)—or save your own from any agent, team, routine, plugin, or message. Team templates bring their member agents into new folders; bundled schedules start paused, custom skills land as quarantined drafts, custom plugin templates install unapproved until reviewed in Roam, and exported JSON scrubs raw secrets and strips provider pins.

[Command line &amp; Library →](#command-line)

</td>
<td width="50%">
<img src="docs/img/library.png" alt="The Saydo Library modal showing ready-made agent, team, goal, workflow, and plugin templates" width="100%" />
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### Roam: shared whiteboard &amp; live call

Click **Roam** in the left icon rail to sketch diagrams live with your agents on a shared canvas (`.saydo/board.json`). Draw freehand strokes, circles, rectangles, arrows, and text with color swatches, four brush thicknesses, a **Select** pointer tool (`V`, drag-move, `Shift` multi-select, resize, live recolor), undo/redo, zoom, and PNG export. Click **Ask Team to Draw** so multiple agents sketch together in real time with a `Drawn by:` legend, or press **Call Roam** to talk live with the team instead of typing (Windows voice).

[How Roam works →](#what-you-can-do)

</td>
<td width="50%">
<img src="docs/img/roam-demo.gif" alt="Animated demo of Roam inside Saydo: progressive multi-agent diagram drawing on the shared board, opening the Saydo Plugins drawer with CodeBurn, and enabling Snow Overlay over the live UI" width="100%" />
</td>
</tr>
<tr>
<td width="50%" valign="middle">

### Saydo Plugins &amp; live UI extensions

Open **Plugins** from the left rail or inside Roam to let agents create and collaborate on real plugins (`.saydo/plugins/<id>/`) backed by Saydo's live HTTP APIs (`/api/ledger`, `/api/state`, `/api/agents`, `/api/models`, `/api/board`). Every agent-authored plugin waits for human approval before running or enabling; revoking disables it immediately. Four mount targets are built in: **panel** (drawer, tab, or window), **sidebar** (docked right-hand panel with tabs), **widget** (floating live card), and **overlay** (transparent pass-through layer). Starter examples **CodeBurn** (`sidebar` itemized AI bill &amp; token tracker with CSV export), **ProxyWatch** (`sidebar` live safety-proxy verdict histogram &amp; call feed), and **Snow Overlay** (`overlay`) ship ready to inspect or restore via **Examples**.

*CodeBurn figures in this picture use sample hash-chained ledger entries.*

[Plugins &amp; files →](#files-in-a-folder)

</td>
<td width="50%">
<img src="docs/img/plugins-live.png" alt="Live Saydo Team Room UI with Snow Overlay snowfall running transparently across the screen and the CodeBurn widget docked bottom-right showing sample ledger costs and token bars" width="100%" />
</td>
</tr>
<tr>
<td width="50%" valign="top">

### Saydo voice: talk instead of type (Windows only)

Press **Voice** on Windows and the microphone stays on. Speak a request, it is sent after a short pause, and the reply is read aloud in the language you chose. Talk over the reply to change course, say "stop" to end the work, or set a wake word such as "Hey Saydo".

[Voice mode →](#voice-mode-windows-only)

</td>
<td width="50%" valign="top">

### Desktop computer use

Agents see the screen and can click, type and press hotkeys, in three steps of trust: observe, dry run, live control. Simple commands such as "pause the video" or "open a new tab" run at once as quick commands. Double-press `Esc` to take control back.

[Desktop computer use →](#desktop-computer-use)

</td>
</tr>
</table>

**Also in the box:**

- **[A small, bounded bill](#how-saydo-keeps-the-bill-down)**: a task starts on the cheapest model and moves up only when it is stuck. A stuck agent can ask the strongest model one short question instead of moving the whole task there. Every agent and every task has a spending limit that is checked before each model call.
- **[Safe defaults](#safety)**: agents cannot leave their folder, can only run commands whose prefix you allowed, never see your secrets, and cannot edit their own rules. The server answers the local machine only unless you set up [remote access](#use-it-from-another-machine).
- **[Live view and Stop](#what-you-can-do)**: each step an agent takes shows up the moment it happens: what it is thinking about, each tool call and whether it worked, and its answer as soon as it has one. **Stop** ends a running reply and keeps what was already done. A reload of the page does not interrupt a run, and the reloaded page shows the steps taken so far.
- **[Team Room](#what-you-can-do)**: mention several agents with `@name` or `@all` and they answer one request side by side, each with its own list of steps.
- **[Second opinion](#what-you-can-do)**: an advisor reviews an answer; if it asks for changes, the co-worker revises once.
- **[Model and effort per agent](#provider-model-and-effort-per-agent)**: mix backends in one team, for example one agent on Claude Code and one on the Gemini API.
- **[MCP servers](#mcp-servers)**: ready-made apps (Context7, DeepWiki, Microsoft Learn, GitHub, Apify + Standby Server Actors, and more) or your own server by URL or as a program.
- **[Skills, Library, and routines](#what-you-can-do)**: ready-made skills (`tdd`, `diagnosing-bugs`, `code-review` and more), reusable agent/team/goal/workflow templates with secret-scrubbed JSON import/export, **Save as skill** from any answer, and tasks that run on a schedule (including virtual routines from `HEARTBEAT.md`).
- **[Provider health &amp; loopback proxy](#architecture)**: per-provider circuit breaker with TTFT stall detection, plus an optional loopback proxy that enforces budgets, injects Vault secrets server-side, detects prefix-cache drift, and previews zero-plaintext `saydo://v1/import` deep links (`GET /api/import/preview`).
- **[Message queue](#what-you-can-do)**: type or say the next request while an agent is still working; it runs as soon as the current reply ends.
- **[Code graph](#what-you-can-do)**: agents look up code structure through `codebase-memory-mcp`.
- **[Small and inspectable](#architecture)**: one Rust binary with the UI inside it. No Node, no Docker, no database, no unsafe code (`#![forbid(unsafe_code)]`).

---

## Why Saydo

Saydo does what other coding agents do (read the code, edit files, run commands) and adds the parts that let you hand it real work and check the result.

| | Many agent tools | Saydo |
| :--- | :--- | :--- |
| **Changes** | Edit files as they go; you review afterwards | **Plan first**: nothing is written or run until you approve the plan |
| **Proof of what happened** | A chat transcript | A receipt per reply with SHA-256 before and after, the exact diff and exit codes, plus a hash-chained log you can verify with `ledger verify` |
| **Cost** | One model for the whole task, the bill arrives later | Cheapest model first, a short advisor question instead of escalation, and a spending limit checked before every model call |
| **Models** | One vendor, or one model per session | Twenty-three backends, mixed per agent in one team: API keys, local servers (Ollama, LM Studio, llama.cpp), or the CLI you already pay for (Claude Code, Codex, Gemini CLI, Hermes Agent, OpenClaw, Antigravity) |
| **Agents** | One agent | Co-workers that act, advisors that only read, a team room where several answer at once, and a second opinion on any answer |
| **How you work with it** | Text in a terminal or an editor | A browser UI with every step shown live, Stop at any time, a hands-free voice agent and desktop control |
| **Secrets** | In environment variables the agent can read | `{{SECRET:name}}` placeholders, filled in only for the tool you allowed and scrubbed from the output |
| **Footprint** | Node, Electron or Docker | One Rust binary, no unsafe code, and plain files in your folder |

---

## Saydo, Skydive and Freefall

[Skydive](https://www.theneuron.ai/news/openai-skydive-real-time-computer-control/) (OpenAI, in the ChatGPT desktop app) and [Freefall](https://github.com/walidboulanouar/freefall) (open source) are voice agents that see the screen and operate the computer. Saydo is a cross-platform safe AI agent harness (Windows, Linux, macOS) whose **Saydo voice** and desktop control run on Windows today—adding a team of sandboxed coding agents with plans, receipts, Kani-verified policy enforcement, and an embedded safety proxy around it.

| | Skydive | Freefall | Saydo |
| :--- | :--- | :--- | :--- |
| **Platform** | macOS (ChatGPT desktop app); Windows announced | macOS 14 or later; community forks for Windows and Linux | Windows, Linux &amp; macOS for the core harness &amp; proxy; **Saydo voice** &amp; desktop control on Windows 11 |
| **Source and price** | Closed; ChatGPT Pro and Business plans | MIT | Apache-2.0, free; you pay only your model provider, or nothing with a local model |
| **Models** | OpenAI | Several cloud providers and local models | Twenty-three backends, mixed per agent: API keys, local servers, or the CLI you already pay for |
| **Screen input** | A live video feed of the desktop | Screen capture while you hold the talk shortcut | A screenshot when an agent asks for one, nothing streamed |
| **Several agents at once** | Not described | No concurrency or sandboxing | Several agents on the desktop at the same time; their mouse and keyboard input never interleaves |
| **Staying in control** | Take over with mouse or keyboard, a stop button, or double `Esc` | Hold-to-talk | Observe, Dry run, Live control; double-press `Esc` to disarm; plan first, a destructive command held for **Allow once**, and a receipt for every step |

**What you can do by voice in Saydo.** Everything a typed request can do, because a spoken request goes to the same agents and tools:

- **Create and change agents and teams.** "Add an agent called Risk Owl that spots risks", "make a team with the Researcher and the Verifier". The co-worker calls the `agents` and `teams` tools.
- **Configure agents.** "Put the Verifier on extra effort" or "use opus for the Researcher" sets the agent's model and effort. Only you can change a provider.
- **Set a goal.** With **Plan first** on, describe the outcome and you get a plan to approve before anything changes.
- **Control windows.** With computer use on, "maximize the window", "open a new tab" or "pause the video" run at once as quick commands; longer tasks go to the agent.

**Footprint.** One 10.9 MB binary (release build, Windows 11, `11,403,264` bytes) with the UI inside it. Previously measured on Windows 11 with the server running and idle: about 13 MB working set and no CPU time over 30 seconds. The browser tab is not included. No Python, Node or Electron runtime runs next to it.

---

## Supported models and local CLIs

Use the model you already have. The model chip under the message box lists every model you have connected.

<p>
<kbd>Gemini API</kbd> &nbsp;
<kbd>Claude (Anthropic API)</kbd> &nbsp;
<kbd>OpenAI</kbd> &nbsp;
<kbd>ChatGPT plan (Sign in with ChatGPT)</kbd> &nbsp;
<kbd>OpenRouter</kbd> &nbsp;
<kbd>OpenCode</kbd> &nbsp;
<kbd>Kilo Code</kbd> &nbsp;
<kbd>DeepSeek</kbd> &nbsp;
<kbd>Mistral</kbd> &nbsp;
<kbd>xAI</kbd> &nbsp;
<kbd>Vercel AI Gateway</kbd> &nbsp;
<kbd>NVIDIA NIM</kbd> &nbsp;
<kbd>Ollama</kbd> &nbsp;
<kbd>LM Studio</kbd> &nbsp;
<kbd>llama.cpp</kbd> &nbsp;
<kbd>OpenAI-compatible (vLLM, proxies)</kbd> &nbsp;
<kbd>Antigravity CLI (<code>agy</code>)</kbd> &nbsp;
<kbd>Gemini CLI (<code>gemini</code>)</kbd> &nbsp;
<kbd>Claude Code (<code>claude</code>)</kbd> &nbsp;
<kbd>Codex CLI (<code>codex</code>)</kbd> &nbsp;
<kbd>Hermes Agent (<code>hermes</code>)</kbd> &nbsp;
<kbd>OpenClaw (<code>openclaw</code>)</kbd> &nbsp;
<kbd>+ a custom CLI</kbd>
</p>

Gemini is the most efficient choice, because Saydo's prompt caching and tier ladder are tuned for it. Without any model the UI runs in demo mode with scripted replies.

### When Saydo is not the right choice

- You need a provider that speaks neither the Gemini, Anthropic nor OpenAI chat API and has no local CLI.
- You want a native desktop or mobile app with an installer. Saydo runs in the browser; prebuilt binaries ship for Windows (x64 &amp; ARM64), Linux (x64), and macOS (ARM64), with Windows 11 x64 as the primary tested platform.
- You want ready-made connections to mail, calendars or chat tools. Saydo connects to MCP servers that need no sign-in or take a token, but not yet to those that sign in through the browser (OAuth).
- Several people need their own accounts. Remote access is one shared token.

The limits are listed in full under [Known limits](#known-limits).

---

## Install

Saydo is developed and primarily tested on Windows 11 (x64), with prebuilt binaries published on every tagged release by the [Release workflow](.github/workflows/release.yml) for **Windows x64**, **Windows ARM64**, **Linux x64**, and **macOS ARM64 (Apple Silicon)**—plus an optional [Docker Sandboxes kit (`sbx-kit/saydo/`)](sbx-kit/README.md) for isolated container runs:

| Platform | Release archive | Status |
| :--- | :--- | :--- |
| **Windows x64** | `saydo.exe` and `saydo-<tag>-windows-x64.zip` | Developed and tested on Windows 11 (includes Saydo voice &amp; desktop cursor orb) |
| **Windows ARM64** | `saydo-<tag>-windows-arm64.zip` | Built natively on `windows-11-arm`; untested on hardware |
| **Linux x64** | `saydo-<tag>-linux-x64.tar.gz` | Tested headless on Ubuntu 24.04 (see [On Linux](#on-linux)); core harness &amp; proxy |
| **macOS ARM64** | `saydo-<tag>-macos-arm64.tar.gz` | Cross-compiled for Apple Silicon (`aarch64-apple-darwin`); untested on hardware |

For live answers you need one of: an API key for Gemini, Anthropic, OpenAI or OpenRouter; a running Ollama or OpenAI-compatible server; or a local CLI (`agy` for Google AI Pro, `gemini`, `claude`, `codex`, `hermes`, `openclaw`). Demo mode works without any of them. Optional: `codebase-memory-mcp` installed on the machine if you want the **Code graph** switch.

### Download a prebuilt binary

**Windows (x64 &amp; ARM64):**

1. Open the [latest release](https://github.com/HayderHekmat/saydo/releases/latest) and download `saydo.exe` (x64), `saydo-<tag>-windows-x64.zip`, or `saydo-<tag>-windows-arm64.zip` (for Windows on ARM). Each zip holds `saydo.exe` with `LICENSE` and `NOTICE.md`.
2. Optional: check the file against `SHA256SUMS.txt` from the same release.

   ```powershell
   (Get-FileHash .\saydo.exe -Algorithm SHA256).Hash.ToLower()
   ```

3. Double-click `saydo.exe`. It starts in the background with a `saydo-cell` work folder next to it and opens the browser; no window stays open. To pick the work folder, start it from a terminal instead (see [Quick start](#quick-start)):

   ```powershell
   .\saydo.exe ui --background --dir C:\path\to\your-project
   ```

The program is one file with the UI inside it. There is nothing else to install. It is not code-signed yet, so Windows SmartScreen may warn on first start: choose **More info**, then **Run anyway**, after you have checked the hash.

On **Linux (x64)** or **macOS (ARM64)**, download the matching `.tar.gz` from the latest release, verify it with `sha256sum -c SHA256SUMS.txt` (or `shasum -a 256 -c SHA256SUMS.txt` on macOS), extract with `tar -xzf`, and run `./saydo ui --dir /path/to/your-project`. On macOS, because the binary is unsigned, Gatekeeper may require `xattr -d com.apple.quarantine ./saydo` after verifying the hash.

### Build from source

You need **Git** and a current stable **Rust** toolchain from [rustup.rs](https://rustup.rs). Saydo is built and tested with Rust 1.98 and uses the 2024 edition.

```powershell
git clone https://github.com/HayderHekmat/saydo
cd saydo
cargo build --release -p saydo-cli
```

The program is then at `target\release\saydo.exe`.

### On Linux

Tested once, on 21 December 2026: Ubuntu 24.04 on WSL2, x86_64, Rust 1.98, no display. A hosted Linux server has not been tried.

```bash
sudo apt-get install build-essential pkg-config libwayland-dev libpipewire-0.3-dev libegl-dev libgbm-dev libclang-dev
cargo build --release --locked -p saydo-cli
```

The program is then at `target/release/saydo` (about 22 MB). The five `lib…-dev` packages are needed by the screen-capture library. The program links against `libgbm`, `libwayland-client`, `libxcb` and `libdrm`, so a machine that only runs it needs those shared libraries too, even with computer use off.

- **Worked:** the UI server (about 12 MB of memory when idle), the login token for [remote access](#use-it-from-another-machine), demo mode, `ledger verify`, and a turn through a custom CLI (a test stub in place of a model) in which the agent ran an allowed command and wrote a file while the Sentinel refused a command off the allow list and a path outside the folder. `cargo test --workspace` passed: 159 tests, with the five Windows-only tests left out.
- **Not tested:** desktop computer use, a live model call over the network, MCP servers, the code graph and Routines.

Changes per version are in [`CHANGELOG.md`](CHANGELOG.md), which also describes how a release is made.

## Quick start

1. **Start it** and name the folder the agents should work in. The folder is created if it does not exist.

   ```powershell
   .\saydo.exe ui --dir C:\path\to\your-project
   ```

   Use the path where the program is: the download folder, or `.\target\release\saydo.exe` after a build from source. The UI opens at `http://saydo.localhost:8787/`; browsers send any `*.localhost` name to this machine without DNS, and `http://127.0.0.1:8787` still works. With `--port 80` the address is just `http://saydo.localhost/`. Leave the terminal open; Ctrl+C stops Saydo. With `--background` (or a double-click) Saydo keeps running without a window, writes its log to `.saydo\saydo.log` in the work folder, and stops with **Quit Saydo**, the power button at the foot of the icon rail. Starting it again while it runs only opens the browser. Use `--port` for another port and `--no-open` to keep the browser closed. From a source checkout, `cargo run -p saydo-cli` does the same with a `saydo-cell` folder.

2. **Look around in demo mode.** Pick **Verifier** in the sidebar, tick **Plan first**, type a request and press **Send**. You get a plan card.

3. **Approve the plan**, then open **Receipt** under the reply. The demo agent writes no file.

4. **Connect a model.** Click the model chip under the message box (Ctrl+Shift+M) and choose **Connect a model…**, or open **Settings**, Models. Paste a key for Gemini, Anthropic, OpenAI, OpenRouter, OpenCode, Kilo Code, DeepSeek, Mistral, xAI, Vercel AI Gateway or NVIDIA NIM, or give the address of Ollama, LM Studio, llama.cpp or another OpenAI-compatible server. For OpenRouter you can press **Sign in** instead: Saydo opens OpenRouter's sign-in page, and after you agree it receives a key for your OpenRouter account (held in memory like a pasted key; sign in again after a restart). Sign-in works only in a browser on the same computer as Saydo. To use a ChatGPT plan (Plus, Pro or a work plan) press **Continue with ChatGPT** on the ChatGPT row: Saydo opens OpenAI's sign-in page, and its requests then count against your plan, shown by "Using ChatGPT plan" under the model chip with a **Manage usage** link to your ChatGPT settings. The sign-in is held in memory: sign in again after a restart (Saydo remembers its registration with OpenAI in `%APPDATA%\saydo\chatgpt.json`, which holds no secret). **Disconnect** signs out and revokes the session. To use a Claude plan, sign in to the `claude` CLI once in a terminal (`claude auth login`) and pick Claude Code as the provider; the `codex` CLI (`codex login`) is the other way to a ChatGPT plan. Saydo checks the key or address before it keeps it; keys stay in memory only and are never written to disk. You can also set `GEMINI_API_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `OPENROUTER_API_KEY`, `OPENCODE_API_KEY`, `KILO_API_KEY`, `DEEPSEEK_API_KEY`, `MISTRAL_API_KEY`, `XAI_API_KEY`, `VERCEL_AI_GATEWAY_API_KEY`, `NVIDIA_API_KEY`, `LMSTUDIO_API_KEY` or `LLAMACPP_API_KEY` before starting Saydo. Installed local CLIs (`agy`, `gemini`, `claude`, `codex`, `hermes`, `openclaw`) are found on their own. The first model you connect becomes the folder's **main model**; pick another one from the chip at any time. An agent with its own provider set keeps it.

5. **Allow the commands** your agents may run under **Settings**, Safety. A command is refused unless it starts with a prefix on that list. A command that deletes, replaces or ends something is held until you press **Allow once** in the chat, unless a prefix names that form: `git` covers `git push`, not `git push --force`.

6. **Give real work.** Type a request to one agent, or open the **Team Room** and mention several with `@name`. While an agent works you can press **Stop**. **Attach** copies files into the folder for the agents to read.

## What you can do

| You want to | Do this |
| :--- | :--- |
| Give one agent a task | Pick it in the sidebar and type |
| Use SaydoClaw (OpenClaw-style assistant) | Open **SaydoClaw** in the sidebar (or choose **SaydoClaw** in **+ Agent** or the **Library** editor). It reads optional `.saydo/IDENTITY.md`, `USER.md`, and `HEARTBEAT.md` (with root-level fallbacks). Add a `HEARTBEAT.md` file with an optional `cron: <5-field expr>` first line to turn it into an automatic scheduled check (hourly by default) targeting SaydoClaw |
| Use the embedded coding agent | Click **Coder** in the sidebar or left icon rail (or press `Ctrl+Alt+C`, or choose **Coder** in **+ Agent**). Choose **Code** (targeted `fs.edit` writes and verify nudge), **Ask** (read-only), **Debug** (root cause first), or **Review** (read-only) in the message box. Inside a git folder, the `vcs` tool supports `status`, `diff`, `log`, and single-file `restore`, and the status pill in Coder's bar opens the working-tree diff. Add an optional `.saydo/RULES.md` or `RULES.md` for folder rules |
| See the plan before anything changes | Tick **Plan first**. The agent looks around read-only and proposes steps. The plan card shows its revision, its owner and whether it still waits. Press **Approve and run**, **Edit plan** (you say what to change and get a new revision) or **Decline** |
| See who is working and what waits for you | **Room activity**, the line under the top bar. Open it to see the latest step of each working chat. A chat with a plan waiting is marked **Needs you** in the sidebar |
| Watch an agent work | The working row under your message lists its steps as they happen: a thought, each tool call with a mark for done or failed and how long it took. In the team room every agent has its own list and is marked **Answered** when it is done. An answer appears as soon as it exists, marked **Receipt follows**, while a second opinion or the other agents are still running |
| Get a second opinion on an answer | Tick **Second opinion**. An advisor reviews the answer; if it asks for changes, the co-worker revises once |
| Ask several agents at once | Open the **Team Room** and mention them with `@name`, or `@all`. They see the earlier room messages. **Plan first** works there too, and **Second opinion** gives one review of the whole round |
| Work in two chats at once | Just switch chats: each chat waits for its own reply, and a dot marks the ones still working |
| Let a team work in another folder | In the team's dialog, set **Works in** to a folder. The team's files, commands, settings for tools and activity log are then those of that folder, and attached files go there too. Its chat, its members and the model settings stay in the open folder. Teams in different folders run at the same time. When another team already works in the same folder or git repository, the dialog says so and offers **Own git worktree**: Saydo makes `<repository>-saydo-<team>` next to the repository, on branch `saydo/<team>`, and the team works there. Nothing is made unless you tick it |
| Pick or make a folder without typing its path | **Browse…** in the Folder dialog and next to **Works in** in the team dialog. Click a folder to go into it, **↑ Up** to go back (above a drive you see the drives), **New folder** to make one inside the folder shown, and **Select this folder** to use it |
| See where each chat works | The sidebar shows the folder under every team and agent: a team's **Works in** folder, and for an agent the folders of the teams it belongs to (the open folder when it is in none). A folder other than the open one is marked in red; hover for the full path. When you open a folder that a team from another folder works in, that team is listed under **From other folders**; a click opens the folder that holds it |
| Run two teams on different models | In the team dialog, set **Model for this team**: a provider and a model. Every member uses it while working in that team; in their own chats and other teams they keep their own model. **Each agent's own model** turns it off |
| Add, edit or remove an agent | **+ Agent** in the sidebar, or click the agent's name in the top bar. Choose type, tier, spending limit and avatar |
| Give an agent its own provider, model or effort | Open the agent's chat and click the model chip: the model you pick and the **Effort** level below the list apply to that agent only. **Folder's main model** at the top clears its choice. Ctrl+Shift+E steps through the effort levels. The agent dialog has the same three fields (**Provider**, **Model**, **Effort**). See [Provider, model and effort per agent](#provider-model-and-effort-per-agent) |
| Let agents work on your desktop | Settings, Desktop, **Computer use**: choose `Observe`, `Dry run`, or `Live control` (no external app required), and optionally list apps under **Confine to app(s)**. On Windows, Saydo maps active UI controls into a fast spatial layout grid (no screenshot needed on most steps), automatically masks sensitive windows (such as password managers), pauses high-impact actions for **Allow once**, and supports double-press `Esc` to disarm. See [Desktop computer use](#desktop-computer-use) |
| Audit workspace health &amp; privacy surface | Click **Check setup and privacy** under **Settings → Safety** (or run `saydo doctor --dir <cell> --privacy`) to verify Cell initialization, ledger chain integrity, OS sandbox canary confinement, and list local storage sizes and credential-scrubbed remote endpoints. Add `--harness-audit` to scan external harness configs (`.claude/`, `.cursor/`, `.mcp.json`, skills, and `hooks/` scripts) |
| Shield external coding CLIs with zero config | Run `saydo proxy --shield` to start a loopback DLP and destructive-shell firewall for Claude Code, Codex, or Cursor (hard-blocking destructive commands and out-of-workspace writes while tracking 5-minute and 1-hour Anthropic prompt-cache writes) |
| Require investigation before first-touch edits | Turn on `gate_guard` in `saydo.json` (or `SAYDO_GATE_GUARD=1`) so `ExecutionGate` requires a prior search—or a `Code Graph` caller-impact check when editing public symbols—before modifying a file, and blocks same-file siblings in the same parallel batch. Set `hard_block_destructive_shell` (or `SAYDO_HARD_BLOCK_DESTRUCTIVE_SHELL=1`) to hard-block destructive shell commands even under allowlisted prefixes |
| Keep the prompt prefix lean and route skills on demand | Set `context_profile` to `"lean@1"` in `saydo.json` (or via `POST /api/config`) to keep at most 3 eager skills (pinning `gemini-4-cache`) under a blocking 8,000-token prefix budget; `GET /api/state` reports `deferred_skills`, and optional `.saydo/skill-triggers.json` rules append matching deferred skills as `[ROUTED_SKILLS]` without mutating the cached prefix |
| See detected repo stack defaults | `GET /api/state` includes `detected_stack` (read-only detection of Rust, Next.js/TypeScript/Node.js, Python, Go, and Symfony/PHP) with suggested skill names and starter `RULES.md` defaults |
| Edit UI mockups visually and hand patches to Coder | Open **Plugins → UI Canvas** in Roam to load sanitized HTML mockups, switch between desktop and mobile (`393×852`), edit text or colors inline, and export `.edits.json` or copy a patch prompt for Coder |
| Share Saydo's gated tools with external agents | Run `saydo mcp setup <client>` (`claude-code`, `codex`, `cursor`, `claude-desktop`, `vscode`, with `--shell posix\|powershell\|cmd`) and `saydo mcp serve --dir <cell>` (with optional `--desktop-observe`, `--desktop-control`, and `--only-app <app>`) to expose Sentinel-gated tools over stdio MCP with ledger logging |
| Talk to an agent | Press **Voice** under the message box. The microphone stays on, requests are sent after a short pause and replies are read aloud. See [Voice mode](#voice-mode-windows-only) |
| Send the next request while one runs | Type it and press **Queue**, or say it in voice mode. It waits under **Queued next** and runs when the current reply ends |
| Let agents look up code structure | Settings, Behaviour, **Code graph** (needs `codebase-memory-mcp` installed on the machine). Switching it on indexes the folder; **Index this folder again** refreshes it |
| Give agents a working method | Settings, Skills, **Ready-made skills**: `tdd`, `diagnosing-bugs`, `grilling`, `code-review`, `domain-modeling`, `research`. Drafts are scanned automatically (configurable **Block threshold** `1–100`), **Remove** cleans up active skills, and each agent's dialog lets you choose **All active**, **Selected only**, or **None** under **Skills** |
| Reuse agents, teams, goals, workflows and plugins | Open **Library** in the left rail (or Tools → **Library**). Add ready-made agent, team, goal (including Apify &amp; Scraping), workflow, or plugin (`CodeBurn`, `Snow Overlay`) templates, create or customize your own, click **Save to library** on any agent, team, routine, plugin or message, and import or export JSON. Team templates bring their member agents into new folders; bundled schedules start paused, custom skills start as drafts, and custom plugins wait for human approval in Roam |
| Sketch together or talk live in Roam | Click **Roam** in the left rail. Draw with pen, circle, arrow, text, or eraser, pick colors and brush thicknesses, undo/redo, zoom, or export PNG. Press **Ask Team to Draw** (or target one agent in the top roster) to sketch together live, and **Call Roam** to talk with the team by voice |
| Build and run live UI plugins | Open **Plugins** from the left rail or Roam's **Plugins** button. Ask an agent to build a plugin (`panel`, `widget`, or `overlay` mount) backed by live Saydo APIs, review and **Approve** it, then open it in the drawer, a new tab, or a separate window—or **Enable** widgets and overlays right over the live UI. Click **Examples** to restore `CodeBurn` and `Snow Overlay` |
| Run commands and watch live shell output | Click **Terminal** in the chat header to open the docked terminal in the active folder. Agent `shell.exec` output streams live as it runs, you can run commands yourself with a selectable timeout (1–60 min), Vault secrets are scrubbed, and **Send to chat** pastes the output into the message box |
| Add common command allowlists quickly | Open **Settings → Safety** and use the one-click presets (**+ Rust checks**, **+ Node checks**, **+ Python checks**, **+ Git read-only**) to add prefixes to the allowlist |
| See what happened and what it cost | Open the **Receipt** under a reply: model, cost and each step. While a turn is running, expand **Show N earlier actions** to inspect prior tool calls, search queries, and failure reasons (`blocked · not in allowlist`, `not found`, `timed out`, `exit <code>`). A file written with the file tool shows its SHA-256 before and after, the exact diff, and a one-click **Revert** (or **Delete created file**) button backed by `.saydo/blobs/` snapshots (refuses if the file changed since the receipt, and logs every revert to the ledger); a command shows its exit code, each with the number of the activity-log entry that holds the same receipt. Files changed by a command or by an MCP tool are not hashed and have no diff. The **Side panel** has Notes, Map (who called what, tokens, cost) and Activity (the tamper-evident log) |
| Reuse the way a task was done | **Save as skill** under the answer fills in the skill form. It is saved as a draft; agents use it after you press **Start using** |
| Turn recurring lessons and failures into draft skills | Run `saydo dream --dir <cell>` (or **Tidy up notes** in the side panel) to consolidate notes and repeated denials, reverts, or loop trips from `.saydo/ledger.jsonl` into quarantined `SKILL.md` and `RULES.md` drafts signed in `.saydo/dream_candidates.json`. Promoting a draft verifies its HMAC signature and runs a deterministic replay check against the activity log first |
| Have an agent do something at set times | Settings, Routines, **New routine**: a name, who does it, the task, and when (every 15 or 30 minutes, every hour, every day, weekdays, every week, or a custom cron). Times are this computer's local time. While Saydo runs, the task arrives in that chat as a message from **Routine · name**, and the reply lands there. A time that passes while Saydo is closed is listed as **Missed**, not run late. **Run now** tries it at once; the switch pauses it. Three failed runs in a row pause it, and so does the emergency stop. Each routine lists its last 20 runs |
| Remove something an agent noted | Side panel, Notes, **Forget** next to the note |
| Stop an agent that is working | **Stop** in the working row. The model call in flight is cut off; a tool call that has started finishes first and stays in the log, except desktop input, which stops before its next step. What ran before the stop is kept and shown in the receipt |
| Give agents a file | **Attach** under the message box, or drop or paste files there. They are copied into `uploads/` in the folder and the message names their paths. Up to 8 files of 5 MB each. Agents read text files up to 1 MB with the file tool; images and PDFs are stored but agents cannot read them |
| Reuse or copy a message | Hover a message: **Copy**, and **Edit as new** on your own messages |
| Find a chat | **Filter chats** in the sidebar. Each chat shows its last message |

## Provider, model and effort per agent

Every agent can pin three things. Whatever is left on automatic behaves as before.

| Setting | Automatic | Pinned |
| :--- | :--- | :--- |
| Provider | The folder's main model (chosen from the model chip) | `gemini-api`, `anthropic`, `openai`, `chatgpt`, `openrouter`, `opencode`, `kilo-code`, `deepseek`, `mistral`, `xai`, `vercel-ai-gateway`, `nvidia-nim`, `ollama`, `lmstudio`, `llama-cpp`, `compatible`, `agy`, `gemini-cli`, `claude-code`, `codex-cli`, `hermes`, `openclaw` or `custom`. It wins over the main model, except in demo mode. Providers other than Gemini and Anthropic need an exact model id |
| Model id | The tier's Gemini 4 model, which changes when the tier steps up | Sent as given. It stays in place when the tier steps up; the tier still drives the steering notes and the advisor |
| Effort | Follows the tier: low, medium, high | One of the levels the model takes (see below), on every turn |

- The model chip works on the chat that is open. In an agent's chat it sets that agent; in the team room it sets the folder's main model, which every agent without its own choice follows.
- A team can set a provider and model for all its members (**Model for this team** in the team dialog). It replaces each member's own provider, model and effort for turns in that team only; the effort is then the model's default. An agent pulled in from outside the team for a second opinion keeps its own settings.
- Effort is offered only where the model takes it: all four levels for the Gemini API, `agy`, `claude`, `codex`, `hermes`, `openclaw`, a custom CLI and Claude 4.6 or later (4.6 models stop at `high`); `low`, `medium` and `high` for OpenRouter and OpenAI reasoning models (o-series, GPT-5 and later); none for other OpenAI models, the `gemini` CLI, Ollama, other compatible endpoints and older Claude models. Saving a level the chosen model cannot take is refused. An agent that pins only an effort follows the folder's model; if that model takes fewer levels, `extra` is sent as `high` and a level it takes none of is left out.
- An agent with its own provider needs neither a Gemini key nor the folder's CLI, so a team can mix backends: one agent on Claude Code, one on the Gemini API.
- What each CLI receives: `claude` gets `--model` and `--effort`; `codex` gets `--model` and `-c model_reasoning_effort=`; `hermes` runs `chat -Q -q` with `--model` and `--reasoning`; `openclaw` runs `agent --agent main --local --json --message` with `--model` and `--thinking`; `gemini` gets `--model` only, it has no effort flag. They get these only when the agent pins them; unpinned, each CLI runs on its own defaults. `agy` always gets a model id, built from tier and effort unless one is pinned.
- An advisor consult runs on the agent's provider with the advisor tier's model, not the agent's pinned model. A second opinion uses the reviewing agent's own settings.
- Cost and the spending limit are counted at the tier's Gemini price. With another provider or a pinned model that figure is an estimate, and a CLI that reports no token counts is counted as zero.
- Agents can set `model` and `effort` on other agents through the `agents` tool. Only you can set a provider: it decides which program runs on your machine.
- A model id may hold letters, digits and `. _ : / @ - [ ]`. Anything else is refused, since the id becomes a command-line argument.

## Voice mode (Windows only)

> **Windows only:** Saydo voice—including hands-free speech control, **Call Roam**, and the floating desktop Cursor Companion orb—is currently supported on **Windows** only.

Press **Voice** under the message box to talk to the agent in the open chat. The microphone stays on until you press **Stop** in the voice bar.

- **Hands-free.** With **Auto-send** on (the default), a request is sent after a short pause and the microphone keeps listening.
- **Spoken replies.** With **Speak** on (the default), the reply is read aloud. Pick the voice in the voice bar; voices that match the chosen language come first.
- **Any language.** Choose the listening language, or leave it on automatic to follow the browser. The agent is told to answer in that language.
- **Talk over it.** The microphone stays open while the agent speaks or works, and its own voice from the speakers is ignored. Say "stop", "cancel", "wait" or "never mind" to end the speech and the work. Anything else either cuts the speech short and becomes the next request, or, while a reply is still running, waits in the queue (**Queued next**).
- **Wake word.** Turn on **Wake word** to send only what follows the word you set (`saydo` by default, as in "Hey Saydo"). The browser's speech recognizer writes the name as words it knows ("say do", "say to", "Saito", "Seido"), and those count as the wake word too; so does anything one letter away from the word you set.
- **Cursor orb (Windows).** A floating, click-through marker next to the mouse pointer on your desktop shows that Saydo is listening and what it heard, so you can follow along while another window is in front. Toggle it or pick `Small`, `Medium`, or `Large` under **Settings → Behaviour**.
- **Fast first reply.** With the `agy` CLI as the main model, starting voice mode warms up a worker so the first answer does not wait for the CLI to start.
- **Voice and desktop together.** With computer use on, a spoken "pause the video" or "scroll down" runs as a quick command (see below).
- **Run the team by voice.** Ask for a new agent or team, a different model or effort for an agent, or a goal with **Plan first** on. See [what you can do by voice](#saydo-skydive-and-freefall).

Voice mode needs a browser with speech recognition, such as Microsoft Edge or Google Chrome.

## Desktop computer use

Desktop vision, cursor and keyboard control, and voice conversation are built into Saydo. Nothing else needs to be installed.

With **Desktop computer use** configured in Settings, agents can call the `computer` tool:

- **Off:** Disabled (default).
- **Observe only:** Inspect monitors, windows, live UI controls (with a fast spatial layout map—no screenshot required on most steps), wait for the screen to settle, or capture privacy-redacted screenshots.
- **Dry run:** Observe plus validate simulated clicks, drags, typing, and hotkeys without moving the real cursor.
- **Live control:** Full desktop control (`focus_window`, `click_element`, `type_element`, `move`, `click`, `double_click`, `right_click`, `drag`, `scroll`, `type_text`, `key`, `hotkey`, `sequence`, `wait`, `wait_settle`). Read-only plan mode and advisors remain restricted to Observe. Double-press `Esc` (or click the **Screen: Control** pill in the top bar) anytime to stop running turns and disarm Live control back to Observe.

**Faster, screenshot-free control & desktop safety:**

- **Tree-first spatial mapping:** On Windows, Saydo maps interactive controls into a compact spatial grid so agents can click and type by element without capturing a screenshot on every turn—automatically falling back to compressed screenshots only when a window has sparse controls or visual inspection is needed.
- **Automatic privacy redaction:** Password managers, OS security prompts, and Saydo's own windows are hidden from window lists, blocked from input, and automatically masked out before any screenshot is saved.
- **Desktop safety holds & app confinement:** High-impact desktop actions (such as sending messages/mail, deleting files, confirming payments, interacting with password fields, or running commands in terminals) pause for explicit **Allow once** confirmation, and sessions can optionally be confined to specific apps.
- **Adaptive settle & loop protection:** Agents can wait for screen activity to settle instead of using brittle fixed delays, and built-in loop detection catches oscillation, repeated typing, or observe-only stalls.

**Quick commands** (Settings, Desktop, on by default): in Dry run or Live control, simple requests to one co-worker such as "open a new tab", "pause the video", "mute", "maximize the window" or "scroll down" run at once, without a full agent turn. Saydo tries its built-in commands first; when the turn goes to the Gemini API anyway, a one-call intent classifier recognises the rest. Anything it does not recognise, and any request with Plan first or Second opinion, goes to the agent as usual. Quick commands obey Stop and the emergency switch, and a failed one is reported to the agent so it does not repeat the steps.

Several agents can work on the desktop at the same time. Their mouse and keyboard input never interleaves: each command holds the input until it is done, and the receipt shows how long an agent waited for its turn (`input_wait_ms`).

## How Saydo keeps the bill down

- **Cheap model first.** A task starts on Hydrogen, moves to Carbon when it gets stuck or the work is complex, and drops back when things go well again.
- **Advisor instead of escalation.** With the advisor set to automatic (the default for new folders), a stuck agent asks the strongest model one short question and keeps working on the cheap one. Consults are capped per task.
- **Stable prompt prefix.** Rules, skill summaries and tool definitions are identical on every turn, so the provider's prefix cache can hit. The final answer turn keeps the tool definitions and switches tool calling off. Parallel workers, and the agents in the team room, share the same prefix.
- **Less tool output in the prompt.** Long tool results are clipped to head and tail, and old tool output is dropped from the conversation once it grows large. The side panel shows roughly how many tokens that kept out.
- **Skills load on demand.** Only a one-line summary per skill is always in the prompt.
- **A final answer is reserved.** Part of each budget, in dollars and in tokens, is held back, so an agent that runs low stops using tools and answers with what it has instead of failing. The reserve grows when single turns are expensive.
- **Hard limits &amp; API-equivalent tracking.** Every agent and every task has a spending limit that is checked before each model call. Subscription CLIs (`agy`, `claude-code`, `codex-cli`, `chatgpt`) stay at `$0.00` for budget enforcement while showing real API-equivalent cost and cache savings in **By model**; local servers (`ollama`, `lmstudio`, `llama-cpp`) remain `$0.00`.

## Safety

- Agents work inside one folder. Paths that leave it are refused, including through symlinks.
- **Default-on OS-level child process sandbox (`os_sandbox`) + Denial Canary:** on Windows 11, Linux, and macOS, allow-listed shell commands run inside `rightkit-sandbox` by default (Windows AppContainer + kill-on-close Job Object, Linux Landlock + seccomp, macOS Seatbelt)—confining filesystem read/write access to the workspace folder, denying child network access, and terminating the entire spawned process tree on timeout (set `"os_sandbox": false` in `saydo.json` to opt out). On Windows, `USERPROFILE`, `CARGO_HOME`, and `RUSTUP_HOME` are forwarded and `RUSTUP_HOME` is granted read-only access for `cargo`/`rustc`/`rustup` proxies in `CARGO_HOME\bin` so Rust toolchain commands work inside the AppContainer. Run `saydo canary --dir <cell>` (or press **Verify Sandbox (Denial Canary)** in Settings → Safety, backed by `POST /api/canary`) to actively probe outside-workspace read/write and network egress and log the proof in `.saydo/ledger.jsonl`.
- **Formally verified policy core (`saydo-sentinel` Kani proofs):** `.github/workflows/security.yml` runs Kani Rust Verifier proofs (`cargo kani -p saydo-sentinel`) proving `read_only()` non-escalation, command-prefix boundary checks, domain-suffix anti-spoofing, fail-closed `SecretVault` resolution, and overflow-safe `EgressQuota` bounds.
- **Cryptographic `OrderedCommands` & memory zeroization:** every model-emitted tool call is HMAC-SHA256 bound to a monotonic sequence number and canonical argument hash (`CommandAuthority` / `CommandVerifier`, plus the hidden `saydo __privsep-tools` zero-secret pipe worker). `SecretVault` entries and session keys overwrite their backing bytes with zeroes on drop.
- Shell commands must start with a prefix on your allow list. Everything else is refused. A command of a known destructive form (`rm`, `del`, `Remove-Item`, `git push --force`, `git reset --hard`, `git clean`, `git branch -D`, `git checkout --`, `git restore`, `git stash drop`, `find -exec`/`-execdir`/`-ok`/`-okdir`/`-delete`, `taskkill`, `shutdown`, `format`..., a `git -c` or `--exec-path` override, and any of these named in a command line handed to `cmd`, `powershell`, `bash` or `sh`) is held until you press **Allow once** on the card in the chat, or runs at once only under a prefix that names the form. Nothing an agent says or writes answers the card; Stop answers no; in a Routine or on the command line, where nobody can answer, the command is refused. Answering the card requires the server's per-session random capability token (unauthenticated `127.0.0.1` POSTs are refused with `403`). One limit: the list is of known forms and does not read scripts.
- A line in a file, a message or a command's output that looks like one of the prompt's own section tags is escaped before it reaches a local CLI, and the `memory` tool refuses to keep a password, key or token.
- Plan mode and advisors are read-only: no file writes, no commands, no changes to the shared memory, and on an MCP server only the tools marked read-only.
- Agents cannot edit their own rules: `saydo.json`, `.saydo/`, `.git` and installed skills are write-protected. New skills drafted by agents wait as drafts until you press **Start using**.
- **Built-in skill security scanner (`saydo skill scan`):** every `SKILL.md` draft, active skill, and `POST /api/skills/scan` request is statically scanned offline (zero Python/external dependencies, inspired by NVIDIA SkillSpector) for prompt injection, invisible/bidi Unicode smuggling, forged harness tags, pipe-to-shell RCE, credential harvesting, exfiltration sinks, harness/sandbox tampering, and covert MCP tool poisoning—scoring `0–100` (`PASS / WARN / BLOCK`) with a configurable block threshold (`skill_block_threshold`, default `60`, editable in **Settings → Skills** or `--threshold`), showing line-level findings, logging every verdict to `.saydo/ledger.jsonl`, hard-blocking `BLOCK` drafts from activation, and requiring explicit confirmation for `WARN` drafts.
- Secrets never reach the model. Agents write `{{SECRET:name}}`; the real value is filled in only for the tool and command you allowed, and is scrubbed from the output.
- Every model call, tool call and refusal goes into a hash-chained log (`.saydo/ledger.jsonl`) that you can verify and export. `saydo ledger verify` also compares against a checkpoint stored outside the project folder (`%APPDATA%\saydo\ledger-checkpoints\` on Windows, `~/.config/saydo/ledger-checkpoints/` on Linux/macOS), so removing entries from the end is detected.

### Privacy & GDPR readiness

Saydo is designed to support technical and organizational measures under the EU General Data Protection Regulation (GDPR). Compliance ultimately depends on your legal basis and any third-party model provider you connect, and Saydo's local-first architecture helps satisfy key requirements:

- **Privacy by design and data minimization (Art. 5, Art. 25):** Saydo runs locally with no Saydo cloud, no accounts, no cookies, and no telemetry. Agents are jailed to one folder you pick, and API keys and Vault secrets live in memory only.
- **Data residency & zero-transfer local option (Art. 44–49):** With a local model server (`Ollama`, `LM Studio`, `llama.cpp`), prompts and files stay completely on your machine. When you connect a cloud API or use browser speech recognition, data goes directly to the provider you chose under your own agreement/DPA—never through a Saydo server.
- **Security of processing & outbound DLP (Art. 32):** `saydo proxy` scans outbound requests on `127.0.0.1` for leaked secrets, credentials, and custom `--block-keyword` terms before they leave your machine; Vault values are scrubbed from model context, terminal output, and logs.
- **Erasure and portability (Art. 17, Art. 20):** Chats, notes, receipts, and logs are plain JSON/Markdown/JSONL files inside one folder (`.saydo/`, `saydo.json`), so you can inspect, export, forget individual notes (**Side panel → Notes → Forget**), clear chats, or delete `.saydo/` completely at any time.
- **Accountability & audit trail (Art. 5(2), Art. 30):** Every model call, tool call, human approval, revert, and refusal is recorded in `.saydo/ledger.jsonl` with a SHA-256 hash chain verifiable offline via `saydo ledger verify`.

### Embedded safety proxy (`saydo proxy`)

<table>
<tr>
<td width="96" align="center" valign="middle">
<img src="docs/assets/s-shield.webp" alt="Saydo Shield safety proxy avatar" width="84" height="84" />
</td>
<td valign="middle">
Protect <b>any</b> external coding agent (Claude Code, Codex, OpenCode, Gemini CLI, or custom harnesses) without installing a root CA certificate or MITM proxy. <code>saydo proxy</code> runs a tiny <b>local-only loopback</b> reverse proxy (<code>127.0.0.1:8788</code>) between your agent and the model API, combining <b>outbound DLP secret scanning</b>, <b>inbound tool-call interception</b> (JSON and SSE streams), <b>budget &amp; circuit-breaker protection</b>, and <b>tamper-evident audit logging</b>.
</td>
</tr>
</table>

```mermaid
flowchart LR
    A["External Coding Agent<br/>(Claude Code, Codex, OpenCode, Gemini CLI)"] -->|"1. Request<br/>ANTHROPIC / OPENAI / GEMINI BASE_URL"| B["Saydo Loopback Proxy<br/>127.0.0.1:8788"]

    subgraph Outbound["Outbound Guard (Request)"]
        B --> O1["Budget &amp; Circuit Breaker<br/>+ Prefix-Drift Check"]
        O1 --> O2["DLP Secret Scanner<br/>Vault leaks · API keys · PEM · keywords"]
        O2 -->|"Flagged (block mode)"| O3["403 payload_blocked"]
        O2 -->|"Clean + Vault {{SECRET:...}}"| U["Upstream Model API<br/>Anthropic · OpenAI · Gemini"]
    end

    subgraph Inbound["Inbound Guard (JSON &amp; SSE Response)"]
        U -->|"2. Model reply / tool calls"| I1["Tool-Call Safety Guard<br/>RCE · Exfil · Sandbox probe ·<br/>Tamper · Persistence · SentinelPolicy"]
        I1 -->|"Unsafe tool call (block mode)"| I2["Swap tool_use / tool_calls<br/>for safe text refusal notice"]
        I1 -->|"Safe"| I3["Pass through unchanged"]
    end

    I2 --> A
    I3 --> A
    O3 -.-> L["Audit Trail<br/>/events · JSONL · .saydo/ledger.jsonl"]
    I2 -.-> L
```

- **Outbound DLP guard** (`agent-proxy` style): scans outgoing payloads for raw `SecretVault` leaks, PEM private keys, Anthropic/OpenAI/GitHub/AWS/Google/Slack/Stripe/Hugging Face tokens, and custom `--block-keyword` rules. Returns `403 payload_blocked` in `block` mode or alerts in `log` mode.
- **Inbound tool-call firewall** (`safeagents` + `atif-scan` style): inspects `tool_use` (Anthropic), `tool_calls` (OpenAI), and `functionCall` (Gemini) in both JSON and SSE streams. Catches pipe-to-shell RCE (`exec.rce_pipe`), destructive wipes (`exec.destructive`), credential access/exfiltration (`credential.*`), container/cloud metadata probes (`sandbox.env_probe`), audit/eval tampering (`tamper.audit_or_eval`), detached persistence (`persistence.background_spawn`), and workspace `SentinelPolicy` violations — rewriting blocked tool calls into a safe text notice before the harness can run them.
- **Hard egress quotas, single-endpoint pinning &amp; DNS rebinding defense:** `saydo proxy` enforces per-session outbound byte (`--max-egress-bytes`, default 32 MiB) and request (`--max-egress-requests`, default 1,024) ceilings (returning `429 egress_quota_exceeded`), optional strict single-endpoint host pinning (`--pin-host api.anthropic.com`), fail-closed loopback `Host`/`Origin` checks on every route, and connect-time DNS rebinding protection (`SafeDnsResolver`) blocking link-local/metadata and rebound local/private IPs.
- **Fine-grained allowances, live watching &amp; auditability**: excuse specific rules per session with `--allow-rule <rule>`, inspect live stats and events at `/health` and `/events`, enable the built-in **ProxyWatch** plugin (in **Library → Extensions** or **Plugins**) for a live `PASS / WARN / FLAG / BLOCK` verdict histogram and call feed, write JSONL with `--log-jsonl`, or pass `--dir <cell>` to chain every blocked event into `.saydo/ledger.jsonl`.

```powershell
# Start in block mode (default) targeting Anthropic, chained to a Cell's ledger & SentinelPolicy:
saydo proxy --upstream https://api.anthropic.com --port 8788 --dir ./saydo-cell

# Or run in log-only mode with JSONL output and a task allowance:
saydo proxy --upstream https://api.openai.com --mode log --log-jsonl proxy.jsonl --allow-rule persistence.background_spawn

# Point your coding agent at the loopback proxy (no custom CA cert required):
$env:ANTHROPIC_BASE_URL = "http://127.0.0.1:8788"
$env:OPENAI_BASE_URL    = "http://127.0.0.1:8788/v1"
```

### Security CI

The [Security workflow](.github/workflows/security.yml) runs on every push and pull request, every Monday (new advisories appear without any commit), and on demand:

- **Dependency advisories:** `cargo audit` checks `Cargo.lock` against the RustSec advisory database and fails on a known vulnerability. Unmaintained and yanked crates are listed as warnings.
- **Committed secrets:** `gitleaks` scans the full git history, so a secret removed in a later commit is still found.
- **Proxy safety &amp; DLP benchmark:** runs `cargo test -p saydo-ui --lib proxy` and `crates/saydo-ui/tests/proxy_benchmark.rs` on `windows-latest` to verify 100% adversarial catch rate (32/32 TPR), 0% false positives (17/17 benign), and sub-millisecond scan latency.
- **Formal verification (`cargo kani -p saydo-sentinel`):** proves 5 security invariants in `crates/saydo-sentinel/src/proofs.rs` (`read_only()` non-escalation, command-prefix token boundaries, domain-suffix anti-spoofing, fail-closed `SecretVault` resolution, and overflow-safe `EgressQuota` bounds).

After each run on the default branch the workflow writes the results into the table below and commits the change. The badge at the top shows the state of the latest run.

<!-- security-results:start -->
| Check | Result |
| :--- | :--- |
| Dependency advisories (`cargo audit`) | Pass: no known vulnerabilities in 347 crates (1 allowed warning) |
| Committed secrets (`gitleaks`) | Pass: no secrets in the git history |
| Proxy safety & DLP benchmark (`saydo proxy`) | Pass: 100% adversarial catch (32/32), 0% false positives (17/17) |
| Formal verification (`cargo kani -p saydo-sentinel`) | Pass: 5/5 `saydo-sentinel` proofs verified |

Last checked 2026-12-26 on the default branch ([run](https://github.com/HayderHekmat/saydo/actions/runs/51968462109)).
<!-- security-results:end -->

## Use it from another machine

The server listens on the local machine only, without a login. Requests from another host or another website are refused.

To reach it from another machine, bind another address and set three things:

```powershell
$env:SAYDO_UI_ALLOW_REMOTE = "1"
$env:SAYDO_UI_HOSTS = "box.example"          # names or addresses people will type; not needed when --host is one
$env:SAYDO_UI_TOKEN = "at-least-16-characters" # leave unset to get a random token printed at start
cargo run -p saydo-cli -- ui --host 0.0.0.0 --port 8787 --dir ./my-cell --no-open
```

Open `http://box.example:8787/?token=...` once, or type the token into the login page; the browser keeps the login in a cookie. In the address, characters such as `+` and `&` have to be percent-encoded; the login page does that itself. Requests without the token, or addressed to a name that is not listed, are refused. The server speaks plain HTTP, so put a TLS proxy in front on a network you do not control.

## Command line

```powershell
# One task, with automatic model choice (add --simulate to run offline, or --byoa agy for a local CLI)
cargo run -p saydo-cli -- run "Summarise this folder" --dir ./demo-cell --simulate
cargo run -p saydo-cli -- run "Summarise this folder" --dir ./demo-cell --byoa agy --tier hydrogen

# Pin the model and the effort for one run (here on the Claude Code CLI)
cargo run -p saydo-cli -- run "Review src/lib.rs" --dir ./demo-cell --byoa claude-code --model opus --effort high

# Several workers in parallel on one shared prompt prefix
cargo run -p saydo-cli -- fork "Analyse module A" "Analyse module B" --dir ./demo-cell --simulate

# List the ready-made skills, or install one into a folder
cargo run -p saydo-cli -- template
cargo run -p saydo-cli -- template tdd --dir ./demo-cell

# Scan a SKILL.md file or skills/Cell folder for prompt injection, RCE, exfiltration, and tampering
cargo run -p saydo-cli -- skill scan ./demo-cell
cargo run -p saydo-cli -- skill scan ./demo-cell/skills/drafts/my-skill/SKILL.md --threshold 30 --json

# Browse, apply, export, or import Library templates (agents, teams, goals, workflows)
cargo run -p saydo-cli -- library list
cargo run -p saydo-cli -- library list --kind team
cargo run -p saydo-cli -- library apply security-auditor --dir ./demo-cell
cargo run -p saydo-cli -- library apply workflow-daily-briefing --dir ./demo-cell --routine
cargo run -p saydo-cli -- library export team-red-blue > team-red-blue.json
cargo run -p saydo-cli -- library import team-red-blue.json

# Verify the log, export it as ShareGPT conversations
cargo run -p saydo-cli -- ledger verify --dir ./demo-cell
cargo run -p saydo-cli -- ledger export-sharegpt --dir ./demo-cell --out trajectory.jsonl

# Run the embedded loopback safety/DLP/tool-call proxy for external coding agents
cargo run -p saydo-cli -- proxy --upstream https://api.anthropic.com --port 8788 --dir ./demo-cell --pin-host api.anthropic.com

# Run the boot-time Denial Canary self-test inside the OS sandbox (outside read/write & network egress)
cargo run -p saydo-cli -- canary --dir ./demo-cell

# Run environment, sandbox, desktop, and privacy-surface diagnostics
cargo run -p saydo-cli -- doctor --dir ./demo-cell --privacy

# Expose Sentinel-gated Saydo tools over MCP to Claude Code, Codex, Cursor, Claude Desktop, or VS Code
cargo run -p saydo-cli -- mcp setup claude-code --dir ./demo-cell
cargo run -p saydo-cli -- mcp serve --dir ./demo-cell --desktop-observe

# Show Cell health, ledger status, skills count, and memory summary
cargo run -p saydo-cli -- status --dir ./demo-cell

# Fold repeated notes into long-term memory and draft skills from them (no model call)
cargo run -p saydo-cli -- dream --dir ./demo-cell

# Export an Antigravity schedule file for an external scheduler (never enabled automatically).
# Routines in Settings run inside the UI instead.
cargo run -p saydo-cli -- heartbeat --export-sidecar daily-check --tz Europe/Berlin --cron "0 9 * * *" --prompt "Verify the log and tidy the notes"
```

## Files in a folder

| Path | What it holds |
| :--- | :--- |
| `saydo.json` | Allowed commands, default spending limit, advisor mode, MCP servers, outbound and inbound webhooks, routines, the code-graph project name |
| `.saydo/routine-runs.json` | The last runs of each routine |
| `.saydo/agents.json` | The team: name, role, type, model, limit, icon |
| `.saydo/chats/<agent>.jsonl` | Chat history per agent, and `crew.jsonl` for the team room |
| `.saydo/ledger.jsonl` | The hash-chained activity log |
| `.saydo/blobs/` | Content-addressed pre-edit file snapshots backing one-click receipt **Revert** |
| `.saydo/board.json` | Real-time shared whiteboard items and version for **Roam** |
| `.saydo/plugins/<id>/` | Plugin manifests (`plugin.json`) and static assets for **Saydo Plugins** (human approval required before serving) |
| `.saydo/MEMORY.md`, `USER.md`, `episodes.jsonl` | Shared notes and what agents noted while working |
| `.saydo/IDENTITY.md` or `IDENTITY.md` | Optional SaydoClaw identity notes loaded on demand for SaydoClaw turns |
| `.saydo/HEARTBEAT.md` or `HEARTBEAT.md` | Optional SaydoClaw recurring check turned into a virtual scheduled routine (`cron: <5-field expr>` first line, hourly by default) |
| `.saydo/RULES.md` or `RULES.md` | Optional folder rules loaded into the prompt prefix |
| `uploads/` | Files you attached to messages |
| `skills/<name>/SKILL.md` | Skills in use. `skills/drafts/` holds drafts |

## MCP servers and webhooks

MCP servers and webhooks are managed under **Settings, Integrations**.

### MCP servers

Pick a ready-made app (Context7, DeepWiki, Microsoft Learn, AWS Knowledge, Cloudflare Docs, Exa, Firecrawl, Hugging Face, GitHub with a personal access token, **Apify** with an API token and one-click Standby Server Actor connections + example templates, **Zapier** at `https://mcp.zapier.com/api/v1/connect` with a Connection token, or **n8n** with your self-hosted/workflow URL and Bearer token), or add your own server by URL or as a program to start. Each server is tested once it is saved, which lists its tools, and you tick the tools that only read. A token typed there is held in memory like the other secrets and must be entered again after a restart; the server then shows **Token needed**. Sign-in through a browser (OAuth) is not supported yet, so OAuth-only MCP servers such as Make's hosted `mcp.make.com/v2`, Linear, Notion, or Sentry cannot be added via MCP (use outbound webhooks for **Make** today).

<table>
<tr>
<td width="50%">
<img src="docs/img/apify-integrations.png" alt="Settings → Integrations filtered to Apify, with the 5 example templates expanded showing Use template and Connect server buttons" width="100%" />
<br /><sub><strong>Settings → Integrations (Apify):</strong> preset card with 5 example templates expanded showing <strong>Use template</strong> and <strong>Connect server</strong> buttons.</sub>
</td>
<td width="50%">
<img src="docs/img/apify-library.png" alt="Library filtered to Apify, showing all 6 Apify & Scraping cards (Apify Scraper agent plus 5 schema-pinned goal templates)" width="100%" />
<br /><sub><strong>Library (Apify &amp; Scraping):</strong> all 6 built-in templates — the <code>Apify Scraper</code> agent plus 5 schema-pinned goal templates.</sub>
</td>
</tr>
</table>

The same servers can also be written into `saydo.json` by hand:

```json
{
  "mcp_servers": [
    { "name": "docs", "command": "my-mcp-server", "args": ["--stdio"] },
    {
      "name": "tracker",
      "url": "https://mcp.example.com/mcp",
      "headers": { "Authorization": "Bearer {{SECRET:tracker_token}}" },
      "read_only_tools": ["search_issues"]
    }
  ]
}
```

Agents reach a server through the `mcp` tool (`servers`, `tools`, `call`). Each server is a separate permission. Saydo can also act as a Sentinel-gated **MCP server** for external agents (`saydo mcp serve --dir <cell>`, with optional `--desktop-observe`, `--desktop-control`, and `--only-app <app>`), and `saydo mcp setup <client>` prints ready-to-use setup snippets for Claude Code, Codex, Cursor, Claude Desktop, and VS Code.

- A local server (`command`) is started once and kept running between calls. Keep the program outside the folder the agents work in: a server file inside it is not started. On Windows a bare name such as `npx` is also found as `npx.cmd` on PATH.
- A remote server (`url`) is reached over Streamable HTTP. A header may name a secret; add that secret in the **Vault** with the tool `http` and the server's host as its target.
- `read_only_tools` names the tools that plan mode and advisors may call.

### Webhooks (Make, Zapier, n8n, custom)

- **Outbound webhooks** (`webhook` tool: `list`, `send`): add quick presets for **Make** Custom Webhooks, **Zapier** Catch Hooks, **n8n** Webhook nodes, or any HTTP POST endpoint. Each webhook can use no extra auth (secret in URL), a Bearer token, a custom header, or **HMAC-SHA256** signing (`X-Saydo-Signature-256: sha256=<hex>`). Secrets stay in the memory-only vault, are scrubbed from replies, require an `HttpDomain` grant, and `webhook.send` is blocked in read-only mode (plan mode and advisors).
- **Inbound webhooks** (`POST /api/webhooks/{id}`): let external workflows trigger an agent or team with a prompt template (`{{payload}}`) and optional per-trigger spending limit. Requests fail closed unless the webhook is enabled, its in-memory secret (min 12 chars) is loaded, and the caller presents a matching `Authorization: Bearer <secret>`, `X-Webhook-Secret`, or HMAC-SHA256 (`X-Saydo-Signature-256` / `X-Hub-Signature-256`). Valid triggers dispatch unattended and return `202 Accepted` (body limit 256 KB). Cloud callers such as Zapier or Make need a tunnel (e.g. Cloudflare Tunnel, Tailscale Funnel, ngrok) to reach a local Saydo instance.

### Automation templates

Open **Library** (`Automation` category) to add:

- **`SaydoN8n`** (`s-n8n.webp`) — n8n workflow automation specialist; inspects MCP tools first and plans state-changing triggers before running them.
- **`SaydoZ`** (`s-zapier.webp`) — Zapier automation specialist; lists actions first and asks for plan approval before external writes.
- **`Lead Team`** (`lead-team.webp`) — `Coordinator`, `Researcher`, `SaydoN8n`, and read-only `Advisor` with starter prompts for reviewing leads, enriching contacts, and syncing approved leads.

## Architecture

```text
crates/
├── saydo-core/          # tiers, budgets, the hash-chained ledger
├── saydo-sentinel/      # permissions, path jail, secret vault, output scrubbing
├── saydo-gemini/        # stable prompt prefix, Gemini, Anthropic and OpenAI-compatible adapters, local CLI adapter, model catalog, scripted mock adapter
├── saydo-tools/         # fs, shell, memory, skill, mcp, webhook tools; skill templates
├── saydo-orchestrator/  # the agent loop: routing, advisor, review, compaction, parallel workers
├── saydo-ui/            # axum server and the embedded web UI
└── saydo-cli/           # the `saydo` binary
```

More detail: [`GLOSSARY.md`](GLOSSARY.md) and brand and UI rules in [`docs/brand-guidelines.md`](docs/brand-guidelines.md).

## Where the ideas come from

| Source | What Saydo takes from it |
| :--- | :--- |
| Agent Zero | A few general tools (`fs`, `shell`, `memory`, `skill`) instead of many narrow ones; subagents |
| Hermes Agent | `SKILL.md`, `MEMORY.md` and `USER.md` files, offline memory consolidation, ShareGPT export |
| Block Buzz | An append-only, hash-chained event stream |
| Block Goose | A Rust workspace with a provider-neutral adapter, and MCP as the extension point |
| Rakazo, OpenMausBot | Agent profiles, reusable bot/team/workflow template bundles (with paused routines and skills), and scheduled tasks |
| Paperclip | Mission, goal and task lineage; budgets per agent |
| Meta Muse | A host-side guard that keeps real credentials away from the model |
| xAI GrokBot | A crew of agents on one shared workspace with model routing |
| mattpocock/skills | The ready-made skill templates (MIT, see [`NOTICE.md`](NOTICE.md)) |
| codebase-memory-mcp | The code graph behind the **Code graph** switch |
| pi, zerostack | Minimal embedded coding agent, targeted `fs.edit` edits, and compact coding modes (`Code`, `Ask`, `Debug`, `Review`) |
| gitagent | Folder-level `RULES.md`, loop-break steering, and single verify-after-edit nudge |
| OpenClaw | Direct, crisp personal-assistant persona (**SaydoClaw**) with on-demand `IDENTITY.md`, `USER.md`, and `HEARTBEAT.md` virtual scheduled checks under Sentinel gating |
| git | Lightweight `vcs` tool (`status`, `diff`, `log`, single-file `restore`) using installed `git` without bundling extra crates |
| Hugging Face `safeagents` &amp; `atif-scan` | Loopback tool-call interception and substitution (JSON &amp; SSE), severity-tiered behavioral/tamper/sandbox-probe/persistence detectors, and per-session rule allowances |
| `samirkhoja/agent-proxy` | Loopback-only binding, outbound DLP secret/keyword payload scanning, block vs log-only policy modes, and local JSONL audit logging |
| NVIDIA `SkillSpector` | Static `SKILL.md` security scanning (`0–100` risk score, prompt injection, Unicode smuggling, RCE, credential theft, tamper, and MCP tool-poisoning detection) implemented natively in zero-unsafe Rust |

## Known limits

- The live Gemini path follows the published Interactions and generateContent request shapes, but the normal test run does not call the real API. Demo mode and the scripted adapter are what it covers. One opt-in test sends the answer-turn request to the real API (see [Checks](#checks)).
- The HTTP transport for MCP servers is tested against a small server inside the test suite. The ready-made apps in Settings, Integrations were each checked by hand to list their tools; the test suite does not reach them.
- HTTPS uses the certificates the operating system trusts as well as the built-in ones, so a company proxy that inspects TLS works when its root certificate is installed.
- Runs in one folder overlap, and nothing stops two agents from editing the same file at the same moment. The activity log stays one valid chain within one running program; do not use the UI and the command line on the same folder at the same time.
- `saydo ledger verify` checks the SHA-256 hash chain in `.saydo/ledger.jsonl` and compares it against the last-seen entry count and hash stored outside the project folder (`%APPDATA%\saydo\ledger-checkpoints\` on Windows, `~/.config/saydo/ledger-checkpoints/` on Linux/macOS), so removing entries from the end or rewriting the chain inside the project folder is detected. Because the hash is unkeyed and the checkpoint lives under the same user's profile folder, someone with write access to both the project folder and that profile folder could still rewrite both.
- In the team room a Second opinion that says REVISE is shown, and nobody revises automatically. Ask the agents again.
- The code-graph index lives in the code-graph server's own store, outside the folder, under a name the server derives from the folder path. The UI stores that name in `saydo.json`. In a folder used only from the command line the agent has to ask for it with one `index_repository` call, which plan mode and advisors cannot make.
- The `vcs` tool is tested against `git` (`2.40.0`).
- Remote access is a shared token over plain HTTP: one token for everybody, no accounts.
- Browser sign-in is available for OpenRouter and ChatGPT (details below), but not for Claude.ai or arbitrary connected services.
- Sign in with OpenRouter: the server side was tested against OpenRouter's code exchange (a wrong state and a made-up code are refused), but no real consent was completed and the button was not clicked in a browser. If the consent tab is closed, the button keeps waiting for up to 5 minutes; reload the page to stop it. Each sign-in creates a new key on the OpenRouter account, because Saydo forgets the key when it stops; keys expire after 30 days unless the consent page says otherwise. Saydo offers no sign-in with a Claude.ai account: Anthropic does not permit third-party apps to offer it, so a Claude plan is used through the `claude` CLI.
- Sign in with ChatGPT follows OpenAI's documentation for open-source apps, but no real ChatGPT account was signed in during development: the sign-in page address, the token exchange, the refresh and the Responses request are built from the documentation and covered by unit tests only. Only the first step was checked against OpenAI: its sign-in page accepts Saydo's registration request. Tools are sent as one `saydo` namespace of functions with `strict: false`, because the flow asks for grouped tools; OpenAI documents no example of that for this flow, and a pinned effort is sent as `reasoning.effort`, so both are untested. If OpenAI refuses a field, its error names it (`error.param`). Saydo does not check the ID token, which OpenAI's documentation asks for, because it uses none of its claims. To make Saydo register with OpenAI again, delete `%APPDATA%\saydo\chatgpt.json`. The plan is billed per request through the Responses API, so the answer arrives in one piece, not word by word.
- Steps and whole answers arrive live, but an answer is not shown word by word while the model writes it: the model adapters return a reply in one piece.
- The live view needs one open connection per browser tab (server-sent events). Browsers allow about six connections to one address over plain HTTP, so with many tabs open, or five chats working in one tab, further requests wait.
- Voice mode uses the browser's own speech recognition and speech output. Edge and Chrome may send the recorded speech to their vendor's speech service to turn it into text, and their online voices receive the text they read aloud. Browsers without speech recognition, such as Firefox, cannot use voice mode. **Saydo voice** (hands-free desktop voice agent with the floating cursor orb) is Windows-only.
- The desktop shortcuts of the fast command router are not covered by the automated tests: they need a real desktop in Live control or Dry run with a live backend.
- Tree-first UI control inspection (`controls`, `click_element`, `type_element`) is Windows-only; on Linux and macOS, desktop observation falls back to screenshots. Live UI Automation queries and `wait_settle` frame polling against real desktop windows are not exercised in headless CI tests (pure spatial-matrix formatting, pixel-diff, and redaction helpers are unit-tested).
- `saydo mcp serve` runs over local stdio for one external MCP client at a time; do not run it against the same `--dir` concurrently with `saydo ui` writing to `.saydo/ledger.jsonl`. High-impact desktop actions requiring human **Allow once** confirmation are refused in unattended `saydo mcp serve --desktop-control` sessions because there is no interactive consent card over stdio.
- Stop does not cut off a tool call that has started, an advisor consult or a second-opinion review: it takes effect when that one step ends. Desktop input is the exception: a `sequence` or `wait` stops before its next step. A model call cut off by Stop may still be billed by the provider, and its cost is not in the receipt.
- The diff in a receipt is one block from the first changed line to the last, at most 200 lines. Two edits far apart in one write show the lines between them as removed and added again.
- Attached files stay in `uploads/` until you delete them; removing a file from a message does not delete it. Names are reduced to ASCII letters, digits, `.`, `-` and `_`.
- The model and effort flags for `claude` were read from its `--help`. Those for `codex` and `gemini` are the documented ones and were not run here, and no pinned call was sent to any real provider by the tests.
- The eight added OpenAI-compatible providers (`opencode`, `kilo-code`, `deepseek`, `mistral`, `xai`, `vercel-ai-gateway`, `lmstudio`, `llama-cpp`) and Kilo Code's `/profile` scope check have not been tested against live hosted APIs or real local servers.
- `fork` on the command line has no `--model` or `--effort`; workers there follow the tier.
- A command run by the shell tool streams live stdout/stderr to the chat **Terminal** pane while running, but its full output is still read to the end before being trimmed for the model. By default (`"os_sandbox": true`), commands run inside a kill-on-close Job Object / OS sandbox that terminates the entire process tree on timeout; if you opt out via `"os_sandbox": false`, a timeout stops the command itself but not child programs it started. Keep long-running or very chatty commands off the allow-list.
- The chat **Terminal** (`POST /api/terminal/run`) runs one-shot piped commands via the native shell (`powershell -NoProfile -Command` on Windows, `sh -c` on Unix) with a selectable timeout (1–60 min) and a 256 KB buffered response cap. It is not an interactive PTY (no `vim`, `htop`, or interactive prompts), and commands you run there execute with your local user's permissions rather than the agent allow-list or OS sandbox (protected by `guard_access` against CSRF/DNS rebinding and by `--token` when exposed remotely).
- The shell tool tells git to ignore a repository laid out in the working folder itself (`safe.bareRepository=explicit`). Git older than 2.38 does not know that setting; do not allow git commands with such a git.
- A team's **Works in** folder is stored with the team, in the open folder. Opening another folder shows that folder's teams instead. A team working in it is listed under **From other folders**, and a click opens the folder that holds the team. Only folders opened since Saydo started are searched for such teams. The **Ledger** view shows the open folder's log only, so a team working elsewhere logs into its own folder's `.saydo/ledger.jsonl`. Removing a team leaves its worktree and branch in place, and a new worktree starts at the repository's last commit, without uncommitted changes.
- Agent-authored plugins in `.saydo/plugins/<id>/` start unapproved and cannot be served or enabled until you press **Approve**; revoking approval disables them immediately. Approved `widget` and `panel` iframes run with `allow-scripts allow-same-origin` so they can query live local Saydo endpoints (`/api/ledger`, `/api/state`, etc.)—only approve plugins whose code you trust. Overlay iframes run with `allow-scripts` only and `pointer-events: none`.
- Changes to the Roam shared board (`.saydo/board.json`) are serialized within one running Saydo process and keep the most recent 2,000 items.
- Changes to agents and teams are serialized inside one running program. Two Saydo programs on the same folder can still overwrite each other's change.
- The hold before a destructive shell command knows a list of forms and does not read scripts or batch files: `os_sandbox` is enabled by default on supported OSes to confine allowed interpreters to the workspace folder with network denied (if you opt out via `"os_sandbox": false`, `python wipe.py` under an allowed `python` prefix runs without OS confinement). Answering the consent card requires the server's per-session capability token (unauthenticated `127.0.0.1` POSTs receive `403`). A held command waits until it is answered or the turn is stopped; it does not expire.
- A worker that crashes during `fork` fails the whole fork. The other workers' spend and activity are kept, their answers are not returned, and what the crashed worker spent is not counted.
- `saydo proxy` is strictly **local, single-user loopback only** (not for shared team or cloud deployments): it refuses non-loopback bind addresses, rejects `X-Forwarded-For`/`Forwarded` and cross-origin requests, is never mounted on `saydo ui`'s remote-access server, and performs no TLS MITM (`HTTP_PROXY`/`HTTPS_PROXY` `CONNECT`) or WebSocket inspection, so clients must support overriding their API base URL (`/v1/messages`, `/v1/chat/completions`, `/v1beta/models/{*rest}`). For `text/event-stream` (SSE) responses, the proxy buffers the response body to reconstruct and evaluate streamed tool calls before forwarding, so streamed tokens arrive once the upstream turn finishes rather than chunk by chunk. Outbound DLP and inbound tool-call checks use deterministic pattern heuristics and optional `SentinelPolicy` rules per turn (no separate judge model or multi-turn classifier yet), so obfuscated payloads or indirect scripts can bypass static patterns. `saydo proxy` is covered by emulated local HTTP upstream tests rather than live provider APIs, starts with an empty in-memory `SecretVault` on the CLI, and should not share `--dir` with a simultaneously running `saydo ui` writing to the same `.saydo/ledger.jsonl`.
- Deterministic replay evaluation (`LearningPipeline::evaluate_candidate`) checks drafts against `.saydo/ledger.jsonl` without calling a model: it detects unconditional tool bans via explicit directive prefixes (`deny_tool:`, `block_tool:`, `forbid_tool:`) and standalone ban lines (`never call <tool>`, `never use <tool>`, `disable tool <tool>`), so indirect prose or model-interpreted instructions that degrade tool use are not caught automatically. Quarantined `RULES.md` failure drafts are never applied automatically and must be copied into `RULES.md` by hand. The host HMAC key (`dream-provenance.key`) lives under the user's profile folder alongside ledger checkpoints, so a process with write access to both the project folder and the user's profile folder could still forge both.

## Checks

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Three checks are opt-in because they need something outside the repository:

```powershell
# Real code-graph round trip (needs codebase-memory-mcp; writes one project to its store and deletes it)
$env:SAYDO_MCP_E2E = "1"; cargo test -p saydo-tools real_code_graph -- --nocapture

# Real Gemini call with the answer-turn request (needs a key, spends a few tokens)
$env:GEMINI_API_KEY = "..."; $env:SAYDO_GEMINI_E2E = "1"
cargo test -p saydo-orchestrator live_gemini -- --nocapture
```

The web UI has a browser smoke test that needs Node 22+ and Chrome or Edge, and no npm packages. Start the UI on a fresh folder without an API key, then run it:

```powershell
cargo run -p saydo-cli -- ui --port 8791 --dir ./tmp-smoke-cell --no-open
node scripts/ui-smoke.mjs "C:/Program Files/Google/Chrome/Application/chrome.exe" http://127.0.0.1:8791 ./tmp-smoke-out
```

Stop needs a reply that takes time. `SAYDO_DEMO_DELAY_MS` makes every demo answer wait that long, which also lets you try Stop without an API key. Start a second UI with it on another fresh folder and pass `stop` to run only the Stop checks:

```powershell
$env:SAYDO_DEMO_DELAY_MS = "6000"
cargo run -p saydo-cli -- ui --port 8792 --dir ./tmp-stop-cell --no-open
node scripts/ui-smoke.mjs "C:/Program Files/Google/Chrome/Application/chrome.exe" http://127.0.0.1:8792 ./tmp-stop-out stop
```

On GitHub, `.github/workflows/security.yml` runs on every push and pull request and once a week: `cargo audit` checks `Cargo.lock` against the RustSec advisory database, and gitleaks scans the whole history for committed secrets. To run the first one locally:

```powershell
cargo install cargo-audit --locked
cargo audit
```

## Support Saydo

Saydo is free, open source (Apache-2.0), and local-first—including plans, receipts, voice, and every model provider—with no license keys, no account, and no telemetry. If it is useful to you:

- [Sponsor on GitHub](https://github.com/sponsors/HayderHekmat)
- [Become an Early Supporter (€19 one-time on Polar)](https://buy.polar.sh/polar_cl_jfhUNCulcH6whkwhsfKBCe7SjMmVl6sbYDfO81Pjz0l)

For a retainer or team support, open a [discussion](https://github.com/HayderHekmat/saydo/discussions) or use the contact on the [project page](https://hayderhekmat.github.io/saydo/).

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request. For security vulnerabilities, follow [SECURITY.md](SECURITY.md) instead of filing a public issue.

## License

Saydo is licensed under the [Apache License 2.0](LICENSE). The ready-made skill templates come from mattpocock/skills under the MIT license; see [`NOTICE.md`](NOTICE.md).

<!-- Topics: safe local AI agent harness, local AI agent harness, cross-platform AI agent, Windows Linux macOS AI agent, safe AI coding agent, AI agent security, secure coding agent, skill security scanner, SKILL.md scanner, MCP tool poisoning defense, OS sandbox AI agent, Windows AppContainer sandbox, Linux Landlock seccomp sandbox, macOS Seatbelt sandbox, Denial Canary sandbox test, formally verified AI agent, Kani Rust verifier, zero unsafe Rust, privilege-separated tools, cryptographic OrderedCommands, HMAC-SHA256 tool capability, memory zeroization SecretVault, LLM safety proxy, AI agent firewall, tool-call firewall, outbound DLP secret scanner, egress quota, single-endpoint host pinning, credential exfiltration prevention, prompt injection defense, sandboxed AI workspace, least-privilege AI agent, human-in-the-loop approval, zero-trust AI proxy, tamper-evident audit log, local-first AI security, GDPR ready local AI, ATIF trajectory guard, Rust coding agent, Windows voice AI agent, desktop computer use, embedded coding agent, OpenClaw-style assistant, reusable agent templates, shared whiteboard, live UI plugins, ProxyWatch, CodeBurn AI cost tracker, Docker Sandboxes sbx-kit, Apify MCP, Zapier MCP, n8n MCP, Make webhooks, plan and approve, SHA-256 receipts, hash-chained audit log, one-click revert, MCP client, git agent, Ollama, LM Studio, llama.cpp, Gemini, Claude, OpenAI, OpenRouter, DeepSeek, Mistral, xAI, Claude Code, Codex CLI, Gemini CLI, Hermes Agent, OpenClaw, Antigravity CLI -->
