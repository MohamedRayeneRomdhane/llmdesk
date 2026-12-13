# LLMDesk

A light native app to talk to and manage AI agents: Claude (through Claude Code), Gemini (through
Antigravity) and local models (through Ollama) in one conversation layout. Projects, workspaces and an overview show
who works, who needs you and what is done. In the office, the same agents are small people whose work you can watch. Files open beside the conversation, and one page manages skills, MCP
servers and agent definitions. Windows first, written in Rust. Early development.

## Run

```powershell
cargo build --release
.\target\release\llmdesk.exe
```

Everything LLMDesk creates stays in this folder. Settings and open tabs are in `.local\data`.

## Keys

| | |
|---|---|
| Enter / Shift+Enter | Send / new line. `/` lists commands, `@` finds files |
| Esc | Stop the answer |
| Alt+Y, Alt+A, Alt+N | Allow once, always allow, refuse |
| Ctrl+M | Model and effort |
| Ctrl+N / Ctrl+Shift+W | New conversation / close it. Work goes on after closing |
| Ctrl+K | Search conversations, folders and commands. Ctrl+Enter opens beside the current one |
| Ctrl+Shift+O | Overview |
| Ctrl+Shift+F | Office |
| Ctrl+Shift+E | Files of the project. Drag one onto a conversation to add it, Ctrl+click opens it in its own tab |
| Ctrl+S / Ctrl+F | In a file: save / find |
| Ctrl+Shift+T | New terminal |
| Ctrl+Tab, Ctrl+1 to 9 | Change tabs |
| Alt+Shift+Plus / Alt+Shift+Minus, Alt+Arrows | Split right / down, move between panes |
| Ctrl+Shift+B / Ctrl+Shift+A | Show or hide the project list / what the agents are doing |
| Ctrl+Plus, Ctrl+Minus, Ctrl+0 | Text size |

In a terminal: select and Ctrl+C or right-click to copy, right-click to paste, Ctrl+click to open a
link, Shift+drag to select while a program uses the mouse.

## The office

Every conversation and session is a person at a desk, and subagents are small robots beside them. What they do is what
really happens: someone at the servers runs a command, at the shelves reads files, in a phone booth looks something up
on the web. A raised hand means that they need you. Those with nothing to do have a coffee.

- Click someone to open the conversation. Rest the pointer on them for the model, the task and the size.
- Drag someone to a desk to give it to them, or onto someone else to hand over the work. LLMDesk writes the message,
  and you send it. Drag them to the door to stop.
- The lamps and windows work, and the sky follows your clock. The door starts a new conversation.

Turn off animations in the settings if you prefer everyone to stay in place.

## What it reads

These files are only read, and login files are never opened. Conversations run through the programs'
own command lines, which use their own sign-in and keep their own records.

- Claude Code: session status files, transcripts and the cached usage limits. About every ten minutes
  it runs `claude -p /usage`, which costs nothing and calls no model.
- Antigravity: the conversation list and transcripts, and `agy usage`. Only after you finished its
  first-run setup.

- Ollama: its local address, 127.0.0.1:11434 or `OLLAMA_HOST`.

It changes these only when you ask it to: skills and agent definitions in `.claude` and `.agents` of a project or your
home folder, and MCP servers, through `claude mcp` and `agy mcp`. What you delete goes to the recycle bin.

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
