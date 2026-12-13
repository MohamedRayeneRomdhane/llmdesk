# LLMDesk

A light native cockpit for coding agents: Claude Code, Antigravity and plain terminals in one
window, with a live view of every agent and subagent on the computer. Windows first, written in Rust. Early development.

## Run

```powershell
cargo build --release
.\target\release\llmdesk.exe
```

Everything LLMDesk creates stays in this folder. Settings and open tabs are in `.local\data`.

## Keys

| | |
|---|---|
| Ctrl+K, Ctrl+Shift+P | Search sessions, folders and commands. Ctrl+Enter opens beside the current pane |
| Ctrl+Shift+T / Ctrl+Shift+W | New terminal / close pane |
| Ctrl+Tab, Ctrl+Shift+Tab | Next / previous tab |
| Alt+Shift+Plus / Alt+Shift+Minus | Split right / down |
| Alt+Arrows | Move between panes, only while a tab is split |
| Ctrl+Shift+B | Show or hide the sidebar: running agents, past sessions, usage limits |
| Ctrl+Shift+A | Show or hide the activity of the selected agent and its team |
| Ctrl+Plus, Ctrl+Minus, Ctrl+0 | Text size |

In a terminal: select and Ctrl+C or right-click to copy, right-click to paste, Ctrl+click to open a
link, Shift+drag to select while a program uses the mouse.

## What it reads

Everything is read-only, and login files are never opened.

- Claude Code: session status files, transcripts and the cached usage limits. About every ten minutes
  it runs `claude -p /usage`, which costs nothing and calls no model.
- Antigravity: the conversation list and transcripts, and `agy usage`. Only after you finished its
  first-run setup.

## Checks

```powershell
cargo test
cargo clippy --all-targets --features llmdesk/dev-tools
cargo build --release --features llmdesk/dev-tools
.\scripts\measure.ps1                                  # start-up, memory, CPU and latency
.\target\release\llmdesk.exe --script my-test.txt       # scripted input and screenshots
cargo run --release -p llmdesk-core --example live      # what it sees; compare with: claude agents --json
```

Script steps are listed in `crates/app/src/dev/script.rs`. Set `LLMDESK_DATA` to another folder first,
so a test does not touch your own tabs. Licence: MIT OR Apache-2.0.
