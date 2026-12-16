<p align="center">
<a href="https://saleem-hadad.github.io/nodus/"><img src=".github/assets/screenshot.webp" alt="The Nodus board for a storefront repo. Two session cards sit in a Checkout frame beside the archive pile, and a session started from both is open as a chat on the board. A Tests view lists a failing test circled in red ink, a goal tile shows checkout conversion two thirds of the way to its target, and a red ring marks a session that needs you."></a>
</p>

<h1 align="center">Agentic coding, on one board</h1>

<p align="center">
Every Claude Code session in a repo, as a live card you can chat with. <br>
See which ones need you, give Claude goals, and start new sessions from what the others already did.
</p>

<p align="center">
<a href="https://github.com/saleem-hadad/nodus/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/saleem-hadad/nodus/ci.yml?branch=main&label=build" alt="Build"></a>
<a href="https://github.com/saleem-hadad/nodus/releases"><img src="https://img.shields.io/github/v/release/saleem-hadad/nodus?label=release" alt="Latest release"></a>
<img src="https://img.shields.io/badge/macOS-Apple%20Silicon%20%7C%20Intel-blue" alt="macOS, Apple Silicon and Intel">
<img src="https://img.shields.io/badge/Windows-x64%20%7C%20Arm-blue" alt="Windows, x64 and Arm">
<a href="LICENSE"><img src="https://img.shields.io/github/license/saleem-hadad/nodus" alt="MIT license"></a>
</p>

<p align="center">
<a href="https://github.com/saleem-hadad/nodus/releases/latest/download/Nodus-arm64.dmg"><strong>Download for Mac</strong></a> ·
<a href="https://github.com/saleem-hadad/nodus/releases/latest/download/Nodus-x64.dmg">Intel</a> ·
<a href="https://github.com/saleem-hadad/nodus/releases/latest/download/Nodus-Setup-x64.exe"><strong>Windows</strong></a> ·
<a href="https://saleem-hadad.github.io/nodus/">Website</a>
</p>

---

## 🚀 Get started

1. Download Nodus for [Apple Silicon](https://github.com/saleem-hadad/nodus/releases/latest/download/Nodus-arm64.dmg) or [Intel](https://github.com/saleem-hadad/nodus/releases/latest/download/Nodus-x64.dmg) and drag it into Applications. On Windows, run the installer for [x64](https://github.com/saleem-hadad/nodus/releases/latest/download/Nodus-Setup-x64.exe) or [Arm](https://github.com/saleem-hadad/nodus/releases/latest/download/Nodus-Setup-arm64.exe).
2. Click **New Project** and pick a repo.
3. Press **N** to start your first session.

You need [Claude Code](https://code.claude.com/docs/en/overview) installed, with `claude` on your `PATH`.

## ✨ Features

- 🟠 working · 🔴 needs you · 🔵 done, on every session's card
- Chat with any session right on the board, typed or spoken, with the real `claude` terminal one click away
- Up to four sessions side by side, and **Fork from here** on any reply to try another way
- Start a session from what other sessions already did
- Goals: one session works toward an outcome over days, with how far along it is on a tile
- Buttons on the board: say what one does in a line, and it runs when pressed or on a schedule
- A coordinator that every session on the board reports to
- A worktree per session, with the pull requests and servers it started under its card
- A whiteboard Claude can see and draw on: ink, shapes, sticky notes, frames and links
- Views: ask Claude for a live table of your deploys or tickets
- ⌘K (Ctrl+K on Windows) searches everything every session said and did
- An archive of finished sessions. Drag one out to pick it back up
- Sessions keep running when you quit the app, and you can answer them from your phone
- Focus mode hides every project but this week's
- Double-tap ⇧ in any app to start a session, jot a note or reply to one

## 🖥️ Run a server

Put your team's projects on a Linux server you run. They show in everyone's grid beside their own, sessions keep going while laptops sleep, and each card works on a branch of its own. Members sign in with GitHub, and pushes go through the server's own GitHub App.

```sh
curl -fsSL https://github.com/saleem-hadad/nodus/releases/latest/download/install-server.sh | sudo bash -s -- --tailscale
```

Then choose **Connect to Server…** in the app. [Running a server](docs/server.md) covers setup and the security rules.

## 🔒 Private by design

Your boards, chats and code stay on your machine. With a server, its projects and sessions live on that server, which you run. Nodus reads transcripts where Claude Code keeps them and saves only the board layout. It counts which features get used (never what you type, your code or files) so we know what to improve. Turn it off in Settings › Privacy, or set `DO_NOT_TRACK=1`. [What Nodus counts](docs/usage.md) lists everything it sends. Spoken prompts use xAI's speech to text with your own key. Floating capture asks Claude where each capture goes when you send it, so what you send there reaches Anthropic. Answering from your phone uses Claude Code's own Remote Control, which stays off until you turn it on.

## 📖 Learn more

[How it works](docs/how-it-works.md) covers the architecture, every shortcut and the known limitations.

<details>
<summary>Build from source</summary>

You need macOS or Windows and [Rust](https://rustup.rs). Nodus is a native app, written in Rust.

```sh
cargo run -p nodus                    # build and run the app
cargo test --workspace
packaging/macos/bundle.sh arm64       # build the app into dist/
packaging/macos/dmg.sh arm64          # and its DMG (on Windows: packaging/windows/installer.sh x64)
```

More in [Development](docs/how-it-works.md#development).

</details>

## 📄 License

MIT. Made by [Saleem Hadad](https://github.com/saleem-hadad).

⭐ If Nodus saves you time, star the repo. It helps other people find it.

<sub>Nodus is an independent project, not affiliated with or endorsed by Anthropic. Claude is a trademark of Anthropic, PBC.</sub>
