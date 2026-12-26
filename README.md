<img src="assets/AppIcon.png" width="128" alt="Login Control icon">

# Login Control

A Mac app that shows what runs in the background, what starts at login and what just appeared. You can stop, pause,
turn off or uninstall any of it. It's written in Rust and uses Apple's own window controls.

**[Download Login Control for Mac](https://github.com/jamalxcode/loginview/releases/latest/download/LoginControl.zip)** (Apple silicon, macOS 14 or later)

macOS blocks it the first time you open it. [Install](#install) says what to do.

## What it does

- **A verdict for everything:** Trusted, Unknown or Suspicious, with the reasons. Suspicious and unknown items come first, and every item always stays in the list. **I Know This** adds a label to the ones you've checked.
- **Running Now:** everything running outside macOS itself, with who made it, its memory and its processor use. Helpers are grouped under their app.
- **Starts at Login:** login apps, background agents, system-wide services, scheduled commands and leftover helper files.
- **Just Appeared:** anything that wasn't there before. An eye in the menu bar counts new arrivals, and a notification lets you Keep, Stop or Remove them.
- **What's no longer useful:** when each app was last opened, when it was installed and how much space it takes. Sort by **Last Opened** to see the oldest first. Apps you haven't opened for two months are marked **Not opened lately**.
- **Worth Removing:** a short list of suggestions, each with its reason: apps you haven't opened for two months, apps with no sign of use for half a year, leftovers, and anything suspicious. Nothing is removed until you say so.
- **All Apps:** every app in your Applications folders, running or not.
- **Leftovers:** files in your Library whose app is gone. **Get App List** helps it recognise more of them.
- **Several at once:** Command-click items, or press Command-A, then stop, turn off or remove them together. The list of files shows how much space the ticked ones take.
- **Browser Extensions:** what's added to Safari, Firefox, Chrome and browsers built on it, and what each one can read. A new one is announced. Turning one off or removing it happens in its browser.
- **Past Week:** average and peak memory, average processor use, and how much of the time each app was running. It covers the time Login Control was open.
- **Keep it off:** a switch that stops something whenever it comes back, and tells you.
- **Off & Removed:** what you turned off, uninstalled or keep off, so you can undo it.

Each item has an **Open at login** switch and **Stop**, **Pause** and **Force Stop** buttons. All of them keep the app
installed. **Uninstall** is separate. It shows you the app's files first, then moves the ones you tick to the Trash.

It watches only while it's open. Closing the window keeps it running in the menu bar, and **Settings** has an option to
open it at login.

## What it can tell you about an app

| | Where it comes from |
|---|---|
| Apple's check: scanned by Apple, signature intact, changed or revoked | This Mac. macOS may ask Apple whether a certificate was revoked. |
| Where it came from and when | This Mac. macOS seldom records the website. |
| Which app a helper or leftover belongs to, and whether it looks safe to remove | This Mac, and more reliably after **Check Online** |
| Hidden folders, restarting by itself, using Apple's name, random-looking names | This Mac |
| When it was last opened, installed, and its size | This Mac. macOS doesn't record every app, and its dates can miss apps that open by themselves. |
| When it last wrote its own settings, if macOS has no date | This Mac. Not for sandboxed apps, whose files are closed to others. |
| Whether its maker or what it starts has changed | This Mac |
| What you let it access, such as the camera or keystrokes | This Mac, after you give Login Control Full Disk Access |
| The servers it's connected to | This Mac. System-wide services stay hidden. |
| What it does, and who runs those servers | **Check Online** |
| Whether virus scanners know it | **Check Online**, with your own free VirusTotal key |
| A plain explanation and a suggestion | **Ask Claude**, with your own Claude key |

Parts of macOS itself are left out unless you choose **Show Parts of macOS**.

A verdict is an opinion based on these checks. No app can prove that another one is safe.

## Install

You need a Mac with Apple silicon and macOS 14 or later. It has been tested on macOS 27 only.

1. [Download LoginControl.zip](https://github.com/jamalxcode/loginview/releases/latest/download/LoginControl.zip) and open it. Older versions are on the [releases page](https://github.com/jamalxcode/loginview/releases).
2. Move **Login Control** to your Applications folder and open it.
3. The app has no Apple developer certificate, so macOS blocks it the first time. If you trust it, go to
   System Settings > Privacy & Security and choose **Open Anyway**. You can also build it yourself, as described below.

## Update

Choose **Login Control > Check for Updates…**. If there is a newer release, the app asks first, then downloads it,
checks it, replaces itself and reopens. It never checks by itself.
One old version is kept as `Previous Version.zip` in `~/Library/Application Support/Login Control`.

The checks catch a damaged or mixed up download. They can't prove who made it, because the app isn't signed with a
developer certificate. In practice, you are trusting this GitHub repository. After an update, macOS may ask again for permissions you gave the
app before.

## Permissions

The app never asks for an administrator by itself. macOS asks for Touch ID or a password only when you:

- choose **Get Full List**, which reads the list behind Login Items in System Settings
- stop, turn off or remove a system-wide service
- remove files that belong to the system
- choose Stop in a notification about a system-wide service you keep off
- choose **Read Its Maker** for a file only administrators may read

macOS asks once whether Login Control may send notifications. Full Disk Access is optional.

Apple doesn't let one app flip another app's switches in Login Items, so for those the app opens the right page in System Settings.

## Privacy

What the app sees stays on your Mac. Its history is in `~/Library/Application Support/Login Control/history.json`.
It goes online only when you choose one of these:

| You choose | What is sent, and where |
|---|---|
| **Check for Updates** | A request to GitHub |
| **Check Online** | A request for Homebrew's whole public app list, so nobody learns which app you look up. The addresses of servers the app is connected to go to rdap.org and the public internet registries. With a VirusTotal key, the app's fingerprint goes to VirusTotal. The app itself is never uploaded. |
| **Ask Claude** | The findings go to Anthropic. You see the exact text first. Your home folder's name is left out. |

Your keys are kept in your Mac's keychain.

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
- **Read Its Maker** with a real approval
- VirusTotal and Claude with a real key. Wrong keys and a pretend Claude server were tested.
- What an app can access, with Full Disk Access given
- Notifications on screen. What their buttons do was tested.
- Taking an app out of Open at Login
- Stopping, turning off or removing system-wide services and files owned by the system

## Where things are

| Path | What it holds |
|---|---|
| `src/procs.rs`, `src/grouping.rs`, `src/maker.rs` | What's running, which app it belongs to, who made it |
| `src/startup.rs` | What starts at login |
| `src/history.rs` | What was there before, and what can be undone |
| `src/actions.rs`, `src/leftovers.rs` | Stop, pause, turn off, uninstall, and which files may be touched |
| `src/insight.rs` | The checks on this Mac, and the verdict |
| `src/online.rs` | Check Online, Ask Claude and the keys |
| `src/notice.rs` | Notifications, and opening at login |
| `src/update.rs` | Updates |
| `src/view.rs`, `src/ui.rs` | Wording and rules, then the AppKit window |
| [`docs/DESIGN.md`](docs/DESIGN.md) | Design ideas and the reasons behind them |
| [`docs/CONVERSATION.md`](docs/CONVERSATION.md) | The conversation that shaped the app |
