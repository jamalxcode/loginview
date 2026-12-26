# Design ideas

Why Login Control works the way it does, and what could come next.

## Goals, in order

1. **Awareness first.** Show what is running, what started at login and what suddenly appeared, before offering any action.
2. **Then control.** Kill it, pause it or completely uninstall it.
3. **Clean up what was once useful.** Something can be trusted and still no longer be needed, so trust is never a reason to hide it.
4. **Always a way back.** Turned off items can be turned on again, and uninstalled files can be put back from the Trash.

## Look and feel

- It follows the usual Mac layout: a sidebar for the lists, a sortable table in the middle, an inspector on the right, and a unified toolbar with search.
- It uses real AppKit controls instead of lookalikes, so light and dark mode, text selection and keyboard shortcuts come from macOS.
- Stopping, opening at login and uninstalling are three separate things, and the first two say that the app stays installed. When nothing is running, Stop is greyed out with the reason instead of missing.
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

## Telling good from bad

- Every program gets one of three verdicts, with its reasons next to it. The panel stays compact: one short value per line, and the longer story in a tooltip.
- **Suspicious** needs a strong sign: Apple revoked it, it was changed after signing, it uses Apple's name, three or more virus scanners flag it, or nobody vouches for it and it starts by itself from a hidden folder or has a random-looking name.
- **Trusted** means Apple made it, reviewed it or scanned it, and nothing speaks against it. Everything else is **Unknown**, which is normal for home-made tools.
- One or two virus scanners flagging something is often a false alarm, so that alone gives Unknown.
- Changed files next to an intact program are only a note, because some apps change themselves.
- Things that need a look come first, but nothing is hidden or folded away. Version 0.3.0 tucked trusted and known items away, and that was wrong: something approved once can still be worth removing later.
- Rows show "Checking…" until every verdict is ready, then settle once. Last time's verdicts are kept, so later launches start settled.
- **I Know This** is only a label. If the maker, the signature, what it starts or the reason for a second look changes, the label goes.

## Spotting what's no longer useful

- Each app shows when it was last opened, when it was installed and how much space it takes. All of these can be sorted.
- **Not opened lately** means more than two months, and only when macOS has a date. A missing date is shown as "Not recorded" and always sorts last, because a guess could cost someone an app they need.
- A helper counts as used when its app is used.
- The hint never stops or removes anything.
- **Worth Removing** repeats what the other lists show, with a reason that can be checked. It never replaces them.
- When macOS has no date for an app, the newest of the app's own files stands in, after half a year of silence. Sandboxed apps are left out, because their files can't be seen and silence would mean nothing.

## Leftovers

- A file counts as a leftover only if it's named after an app identifier, or after an app in Homebrew's public list, and that app isn't on this Mac. Spotlight is asked too, so apps outside the Applications folders count as installed. Anything else can't be told apart from the person's own files and isn't listed.
- Files start unticked when the same maker still has an app here, when they belong to a building block many apps share, or when something changed them in the last month.
- macOS asks before one app looks inside another's container, so those are listed without a size unless Full Disk Access is on.
- They go to the Trash like everything else, and can be put back.

## Going online

- Nothing goes online without a click, and the first click says what is sent.
- The app catalog is downloaded whole, so looking something up tells nobody what is installed.
- VirusTotal gets a fingerprint, never a file. Ask Claude shows its exact text before sending it.
- Keys live in the keychain. Without them, everything else still works.

## Staying on guard

- Opening at login is off until the person turns it on. It then waits in the menu bar without a window.
- A notification comes for anything new that starts by itself, that nobody vouches for, or that changed. A trusted app that was simply opened stays quiet.
- Remove in a notification only opens the list of files. Nothing moves without a second yes.

## Acting safely

- A process is identified by its number and its start time. macOS reuses numbers, so a number alone could hit the wrong program.
- Parts of macOS are shown but can't be stopped.
- Uninstall turns off auto-start first, then stops the app, then moves files. In any other order macOS could restart it halfway through.
- If the app is still running, nothing is moved.
- Only files in a short list of known folders can go to the Trash. Files that only might belong to the app start unticked.
- `tests/pretend-service.sh` installs a harmless system-wide service, for trying removal with a real approval.
- System tools are run directly, not through a shell. The exceptions are actions that need an administrator, and reopening after an update.

## Keeping things off

- The rule works by itself, so it never raises a prompt. A system-wide service that comes back is announced with a Stop button instead, and only that click asks for approval.
- It asks politely, never by force, and leaves the same process alone for a minute, because it may be asking about unsaved work.
- It also switches off whatever was set to start it again. Something that keeps returning is announced once every ten minutes at most.
- A helper inside an app has no rule of its own, because keeping it off would mean keeping the whole app off.
- It works only while Login Control is open. There is no hidden helper, since that's the kind of thing this app is about.

## A week of history

- Use is added up by the hour and forgotten after seven days. It stays on this Mac.
- Processor use is averaged over all the time watched, so something that is busy for one minute a day doesn't look heavy.

## Browser extensions

- They are read from the browsers' own files. Safari doesn't let others see which ones are on, and the list says so.
- Login Control doesn't remove them. Browsers check their own files and would put an extension back or report damage, so it opens the browser's own page instead.
- "Reads every website" is a fact about what was allowed, not a verdict. Ad blockers and password managers need it too.

## Administrator requests

The first version read the list behind Login Items on every scan, and that made macOS ask for Touch ID again and again.
The rule since then is that nothing automatic may raise a prompt. That list now loads only when someone chooses **Get Full List**.

## Updates

- The app checks only when asked. An app about unwanted background activity shouldn't go online by itself.
- It reads the newest release of this repository, compares version numbers and asks before doing anything.
- The download must come from this repository's releases and match GitHub's checksum. The app inside must have the right identity and version, and an intact signature.
- The new and old app trade places in a single step, so there is never a moment without an app. One old version is kept as a zip file. It used to go to the Trash, but there it made cleaning apps offer to remove this app's settings.
- **Known limit:** the app has an ad hoc signature, which doesn't say who made it. Anyone who could publish to this repository could publish an update.

## Why Rust with AppKit

Rust was the choice for the whole app. The `objc2` libraries let it use Apple's own controls directly, so the app stays
small and needs no web view.

## Ideas for later

- Sign with an Apple Developer ID and have Apple notarize it. This would remove the first-open warning and let updates prove who made them.
- A build that also runs on Intel Macs.
