# The conversation behind Login Control

This is how the app came about on 26 December 2026. The owner's words are quoted as written. Claude's replies are summarised.

This repository is public, so the parts that describe the owner's own Mac are left out: which apps and services run on it,
what the first check found, screenshots, and user names and folders.

## 1. The idea

> i want to control what gets loaded and runs in the background on my mac, the standard apple mac settings , i also want to kill things running in the background that i might not know about or slipped it by sneaky apps. i also want to be able to remove them permanently if they are a nuissance , similar applcleaner.app does

Claude checked the Mac without changing anything, explained what macOS lets an app control, and suggested an app that can
see, stop and remove background items. *(The findings are left out.)*

## 2. Awareness first

> first , i want full awareness of what is running in the background, what has been started up at login, what sudennly apeared. then i would have the option to kill it, to pause it, or to completely uninstall it

This set the order of the app: three lists to look at, then the actions. "Just Appeared" and "Pause" come from this message.

## 3. The language and the look

> develop in rust

> have the interface follow macos gui standards

Claude had begun a draft in Swift. It was replaced by a Rust version that uses Apple's own controls.

> give me the brew commands need to paste it in terminal, one block

The owner installed Rust with Homebrew and said yes to downloading the open-source libraries from crates.io.

## 4. Working alone

> i will be afk, follow best practice if a decision is needed

Claude tested only on pretend apps and left the owner's own apps alone.

## 5. Too many Touch ID prompts

> i keep geting admin touch id, i wont be here to respond

The scan was using an Apple tool that needs an administrator, so every test raised a prompt. The app was changed so that
nothing automatic can ask for one. The parts that need an administrator were left untested.

## 6. The first version

Version 0.1 had the four lists, stop, pause, turn off, uninstall and undo. Pausing, resuming, force stopping,
uninstalling, putting back, and turning an agent off and on had all been tried on pretend items.

## 7. This repository, updates and the icon

> put the code here, update readme,, and an update function to the app, save convo and design ideas here too

> use this as the app icon

> put a download link for the app inside readme

"An update function" was read as the app being able to update itself, which became **Check for Updates…** in version 0.2.0.
The picture became the app icon, with faint specks outside its edge cleaned up and the artwork itself unchanged.

## 8. More insight

> can we have more insight about the app, especially if it is harmful or useful, or there are suspicions about it ? give me 10 ways to make this happen

Claude listed ten: a verdict with reasons, what the app does, Apple's check, a virus scan by fingerprint, where it came
from, what it can access, the servers it talks to, sneaky behaviour, warnings about changes, and asking Claude.

> do it all , but have it presented in compact form

> can i get more info about apps like this ?

This was about a leftover helper file. Helpers and leftovers got the same panel, which also says which app they belonged to
and whether they look safe to remove.

> i might want to stop the app from running at login like this one, but i dont want to remove it, add a button, or make it clear if a button exists on doing that

> also i want to kill the process but not remove it also

This became the **Open at login** switch, and Stop buttons that say the app stays installed.

The owner also noticed a cleaning app popping up. The updater had put the old version in the Trash, and the cleaning app
offered to remove this app's settings along with it. Old versions are now kept as a zip file instead.

## 9. From a list to a guard

Asked for a critique, Claude named nine gaps and suggested five of them: opening at login, notifications, a note while the
login list is incomplete, suspicious items first, and an "I know this" mark.

> do 1, 2, 3, 5 and 6

All of this is in version 0.3.0.

## 10. Nothing hidden

> when starting login control app, i get a full list, that gets reduced, is that correct ?

It was meant to: trusted items were tucked away once their verdicts were ready.

> i want to see them all, i might have Oked them once, but now they are no longier useful, i dont want anything hidden, its more about cleaning up what was once useful and no longer

Version 0.3.1 keeps every item in the list and adds when each app was last opened, when it was installed and its size.

## 11. Better at cleaning up

> critique the app, how can it be done better ?

Claude named eight gaps: apps that aren't running never appear, neither do files of deleted apps, only one item can be
removed at a time, nothing is suggested, there is no history, stopped things can come back, the parts that need an
administrator haven't been tried for real, and browser extensions are missing.

> do all

Version 0.4.0 covers the first four with All Apps, Leftovers, selecting several items and Worth Removing.
Version 0.5.0 adds **Keep it off**, Past Week and Browser Extensions.

The reasons behind these choices are in [DESIGN.md](DESIGN.md).
