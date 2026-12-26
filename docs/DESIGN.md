# Design ideas

Why Login Control works the way it does, and what could come next.

## Goals, in order

1. **Awareness first.** Show what is running, what started at login and what suddenly appeared, before offering any action.
2. **Then control.** Kill it, pause it or completely uninstall it.
3. **Always a way back.** Turned off items can be turned on again, and uninstalled files can be put back from the Trash.

## Look and feel

- It follows the usual Mac layout: a sidebar for the four lists, a sortable table in the middle, an inspector on the right, and a unified toolbar with search.
- It uses real AppKit controls instead of lookalikes, so light and dark mode, text selection and keyboard shortcuts come from macOS.
- Every action is available from the inspector, the right-click menu and the menu bar.
- Risky actions ask first in a sheet. For those, Return does nothing, so a stray key press can't lose work.
- A menu bar eye shows a number only when something is new.
- The icon is a magnifying glass over a power button: looking closely at what switches itself on.

## Seeing what runs

- Helpers are grouped under the app that contains them, so one app is one row.
- An app started by another maker's app gets its own row. Otherwise something unwanted could hide inside a trusted app's group.
- A script is judged by its own file, not by the tool that runs it. A script run by `node` is not "made by" the makers of Node.
- The maker's name comes from the code signature, and counts only if the certificate leads back to Apple. Anyone can write a name in a certificate.
- The first look is the starting point. After that, anything new is a new arrival, and so is something whose maker changed.

## Acting safely

- A process is identified by its number and its start time. macOS reuses numbers, so a number alone could hit the wrong program.
- Parts of macOS are shown but can't be stopped.
- Uninstall turns off auto-start first, then stops the app, then moves files. In any other order macOS could restart it halfway through.
- If the app is still running, nothing is moved.
- Only files in a short list of known folders can go to the Trash. Files that only might belong to the app start unticked.
- System tools are run directly, not through a shell. The exceptions are actions that need an administrator, and reopening after an update.

## Administrator requests

The first version read the list behind Login Items on every scan, and that made macOS ask for Touch ID again and again.
The rule since then is that nothing automatic may raise a prompt. That list now loads only when someone chooses **Get Full List**.

## Updates

- The app checks only when asked. An app about unwanted background activity shouldn't go online by itself.
- It reads the newest release of this repository, compares version numbers and asks before doing anything.
- The download must come from this repository's releases and match GitHub's checksum. The app inside must have the right identity and version, and an intact signature.
- The new and old app trade places in a single step, so there is never a moment without an app. The old one goes to the Trash.
- **Known limit:** the app has an ad hoc signature, which doesn't say who made it. Anyone who could publish to this repository could publish an update.

## Why Rust with AppKit

Rust was the choice for the whole app. The `objc2` libraries let it use Apple's own controls directly, so the app stays
under 2 MB of code and needs no web view.

## Ideas for later

- Sign with an Apple Developer ID and have Apple notarize it. This would remove the first-open warning and let updates prove who made them.
- An optional notification when something new appears.
- An option to open the app itself at login, so it keeps watching.
- List browser extensions and other add-ons.
- A build that also runs on Intel Macs.
