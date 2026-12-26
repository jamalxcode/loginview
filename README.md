<img src="assets/AppIcon.png" width="128" alt="Login Control icon">

# Login Control

A Mac app that shows what runs in the background, what starts at login and what just appeared. You can stop, pause,
turn off or uninstall any of it. It's written in Rust and uses Apple's own window controls.

**[Download Login Control for Mac](https://github.com/jamalxcode/loginview/releases/latest/download/LoginControl.zip)** (Apple silicon, macOS 14 or later)

macOS blocks it the first time you open it. [Install](#install) says what to do.

## What it does

- **Running Now:** everything running outside macOS itself, with who made it, its memory and its processor use. Helpers are grouped under their app.
- **Starts at Login:** login apps, background agents, system-wide services, scheduled commands and leftover helper files.
- **Just Appeared:** anything that wasn't there before. An eye in the menu bar counts new arrivals.
- **Off & Removed:** what you turned off or uninstalled, so you can undo it.

You can stop something, stop it and keep it off, pause and resume it, force it to stop, or uninstall it. Uninstalling
shows you the app's files first, then moves the ones you tick to the Trash.

It watches only while it's open. Closing the window keeps it running in the menu bar. It doesn't list browser extensions.

## Install

You need a Mac with Apple silicon and macOS 14 or later. It has been tested on macOS 27 only.

1. [Download LoginControl.zip](https://github.com/jamalxcode/loginview/releases/latest/download/LoginControl.zip) and open it. Older versions are on the [releases page](https://github.com/jamalxcode/loginview/releases).
2. Move **Login Control** to your Applications folder and open it.
3. The app has no Apple developer certificate, so macOS blocks it the first time. If you trust it, go to
   System Settings > Privacy & Security and choose **Open Anyway**. You can also build it yourself, as described below.

## Update

Choose **Login Control > Check for Updates…**. If there is a newer release, the app asks first, then downloads it,
checks it, replaces itself and reopens. The old version goes to the Trash. It never checks by itself.

The checks catch a damaged or mixed up download. They can't prove who made it, because the app isn't signed with a
developer certificate. In practice, you are trusting this GitHub repository. After an update, macOS may ask again for permissions you gave the
app before.

## Permissions

The app never asks for an administrator by itself. macOS asks for Touch ID or a password only when you:

- choose **Get Full List**, which reads the list behind Login Items in System Settings
- stop, turn off or remove a system-wide service
- remove files that belong to the system

Apple doesn't let one app flip another app's switches in Login Items, so for those the app opens the right page in System Settings.

## Privacy

What the app sees stays on your Mac. Its history is in `~/Library/Application Support/Login Control/history.json`.
It goes online only when you check for updates, and then it contacts only GitHub.

## Build it yourself

With [Homebrew](https://brew.sh) and Apple's command line tools installed:

```bash
brew install rustup
```

```bash
"$(brew --prefix rustup)/bin/rustup" default stable
```

```bash
./build.sh
```

This makes `build/release/Login Control.app`.

- `cargo test` runs the tests. Add `-- --include-ignored` to also turn a pretend agent off and on in launchd.
- `cargo run --bin lcscan` prints what the app sees and changes nothing.
- `./build.sh debug` makes a build that can be driven by a script, for testing. See `rehearse` in `src/ui.rs`.

## Publish a new version

1. Change `version` in `Cargo.toml`.
2. Run `./build.sh zip`, which makes `build/LoginControl.zip`.
3. Commit, push, and create a GitHub release tagged `v<version>` with that zip attached. Keep the file name, because the updater and the download link above look for it.

## Not tested yet

- **Get Full List** with a real approval
- Taking an app out of Open at Login
- Stopping, turning off or removing system-wide services and files owned by the system

## Where things are

| Path | What it holds |
|---|---|
| `src/procs.rs`, `src/grouping.rs`, `src/maker.rs` | What's running, which app it belongs to, who made it |
| `src/startup.rs` | What starts at login |
| `src/history.rs` | What was there before, and what can be undone |
| `src/actions.rs`, `src/leftovers.rs` | Stop, pause, turn off, uninstall, and which files may be touched |
| `src/update.rs` | Updates |
| `src/view.rs`, `src/ui.rs` | Wording and rules, then the AppKit window |
| [`docs/DESIGN.md`](docs/DESIGN.md) | Design ideas and the reasons behind them |
| [`docs/CONVERSATION.md`](docs/CONVERSATION.md) | The conversation that shaped the app |
