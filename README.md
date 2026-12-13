# LLMDesk

A light native Windows app to talk to and manage AI agents in one place: Claude (through Claude Code), Gemini (through
the Antigravity CLI) and local models (through Ollama).

![A conversation between the files of its project and what its agents are doing](docs/images/conversation.png)

- **One layout for everything.** Switch between Claude, Gemini and a local model in the middle of a conversation.
  Markdown, code colours, formulas, pictures and file attachments work with all of them.
- **Organised.** Projects, workspaces, tabs and splits. The overview shows who works, who needs you and what is done.
- **You keep control.** See every file an assistant changed and keep or undo it one by one. Let a conversation work in a
  copy of the project and merge the result when you like it.
- **Several opinions.** Ask up to four models the same thing, with the answers side by side.
- **Less typing.** Saved prompts with blanks to fill in, and tasks that start on their own.
- **Everything beside the conversation.** Files with an editor, terminals, and one page for skills, MCP servers and
  agent definitions. What the agents are doing, step by step.
- **No surprises with limits.** LLMDesk warns you at 80%, or when the pace is too high. Click the usage ring at the
  bottom left to see what is left of each plan, whether it will last at this pace, and which models and projects used
  the tokens.
- **An office.** The same agents as small people whose real work you can watch.
- **Light.** Opens in about a quarter of a second, uses about 115 MB and next to no processor time while idle.
  There is no browser inside.

![Usage limits, and where the tokens went](docs/images/usage.png)

![The office](docs/images/office.png)

*All pictures show sample data.*

## Install

You need 64-bit Windows (made and tested on Windows 11, not tried on 10) and at least one of these, installed from its maker:
[Claude Code](https://code.claude.com/docs/en/quickstart),
[Antigravity CLI](https://antigravity.google/docs/cli), [Ollama](https://ollama.com/download).
LLMDesk shows what it finds, and opens the programs for you to sign in. It never sees your sign-in.

Download the zip from the [releases](https://github.com/MohamedRayeneRomdhane/llmdesk/releases), unpack it anywhere and
start `llmdesk.exe`. Settings and conversations are kept in the folder `data` beside it, so
deleting the folder removes everything. Or run `install.cmd` for an entry in the Start menu, and `uninstall.cmd` to
remove it again. Neither needs an administrator or touches the registry.

The program is not signed yet, so Windows may warn at the first start: *More info*, then *Run anyway*. Compare the
checksum beside the zip first.

## Keys

| | |
|---|---|
| Enter / Shift+Enter | Send / new line. `/` lists your prompts and commands, `@` finds files |
| Esc | Stop the answer |
| Alt+Y, Alt+A, Alt+N | Allow once, always allow, refuse |
| Tab | In a saved prompt: go to the next blank |
| Ctrl+M | Model and effort. Ctrl+click asks several models at once |
| Ctrl+N / Ctrl+Shift+W | New conversation / close it. Work goes on after closing |
| Ctrl+K | Search conversations and what was said in them, folders and commands. Ctrl+Enter opens beside the current one |
| Ctrl+Shift+O | Overview |
| Ctrl+Shift+F | Office |
| Ctrl+Shift+E | Files of the project. Drag one onto a conversation to add it, Ctrl+click opens it in its own tab |
| Ctrl+S / Ctrl+F / Ctrl+W | In a file: save / find / close |
| Ctrl+Shift+T | New terminal |
| Ctrl+Tab, Ctrl+1 to 9 | Change tabs |
| Alt+Shift+Plus / Alt+Shift+Minus, Alt+Arrows | Split right / down, move between panes |
| Ctrl+Shift+B / Ctrl+Shift+A | Show or hide the project list / what the agents are doing |
| Ctrl+Plus, Ctrl+Minus, Ctrl+0 | Text size |

Right-click anything for what can be done with it: conversations, tabs, messages, selected text, code, formulas,
files, terminals, people in the office. Drag tabs to sort them.

In a terminal: select and Ctrl+C to copy, Ctrl+V to paste, Ctrl+click to open a link. Hold Shift to select or to open
the menu while a program uses the mouse.

## Changes, copies and tasks

- **Review.** When an assistant is done, a line above the message box tells how many files it changed. *Undo* takes back
  only what the assistant wrote, so your own edits elsewhere in the file stay. If the same lines changed since, the file
  is left alone. Changes made by commands, such as a formatter, are not listed.
- **Copies.** In the folder menu of a new conversation, choose *Work in a copy of the project*. That is a Git worktree
  with a branch of its own, made from your last commit. *Merge into the project* commits the work and merges it into the
  branch you are on. Nothing is merged if both sides changed the same lines. Removing a copy never loses work: what is not merged
  stays in its branch.
- **Scheduled tasks** are on the Tools page. They only run while LLMDesk is open, and catch up on the same day.

## The office

Every conversation and session is a person at a desk, and subagents are small robots beside them. What they do is what
really happens: someone at the servers runs a command, at the shelves reads files, in a phone booth looks something up
on the web. A raised hand means that they need you. Those with nothing to do have a coffee.

- Click someone to open the conversation. Rest the pointer on them for the model, the task and the size.
- Drag someone to a desk to give it to them, or onto someone else to hand over the work. LLMDesk writes the message,
  and you send it. Drag them to the door to stop.
- The lamps and windows work, and the sky follows your clock. The door starts a new conversation.

Turn off animations in the settings if you prefer everyone to stay in place.

## Build it

```powershell
cargo build --release
.\target\release\llmdesk.exe
```

In a checkout, everything LLMDesk creates stays in this folder, with settings and open tabs in `.local\data`.
`scripts\package.ps1` builds the zip, and needs Python for the list of licences. With `-Sign <thumbprint>` it signs the
program with your own certificate.

## What it reads

These files are only read, and login files are never opened. Conversations run through the programs'
own command lines, which use their own sign-in and keep their own records.

- Claude Code: session status files, transcripts and the cached usage limits. About every ten minutes
  it runs `claude -p /usage`, which costs nothing and calls no model.
- Antigravity: the conversation list and transcripts, and `agy usage`. Only after you finished its
  first-run setup.
- Ollama: its local address, 127.0.0.1:11434 or `OLLAMA_HOST`.

- GitHub: only if you turn on the look for new versions in the settings, or press *Look now*. It asks for the number of
  the latest release. GitHub sees your IP address, and nothing about you or your work is sent.

It changes these only when you ask it to: files that you undo, Git branches and worktrees for copies of a project, skills and agent definitions in `.claude` and `.agents` of a project or your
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
so a test does not touch your own tabs.

## Licence

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you prefer. The libraries inside have their own licences, listed
in `THIRD-PARTY-LICENSES.txt` in the zip. The file icons are from
[vscode-icons](https://github.com/yusifaliyevpro/vscode-icons) by Mhammed Talhaouy and Yusif Aliyev, under the
[MIT licence](crates/app/file-icons/LICENSE), with lighter folders and without the Claude logo.

LLMDesk is an independent project. It is not made, endorsed or supported by Anthropic, Google or Ollama. It starts their
unmodified programs with your own accounts, and their terms apply to what you do with them.
