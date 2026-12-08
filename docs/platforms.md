# Platforms

## Linux

Ubuntu 24.04 or newer is what it is tested on; the release binary is built
against glibc 2.31, so older distributions run it too. `ideae --install`
(which the install script runs) lists it with the applications, where it can
be pinned to the dock.

## macOS

Apple Silicon and Intel. The build is signed ad hoc, without an Apple
Developer ID: installed with the script it opens as it is, but an `.app`
downloaded with a browser needs right click → Open the first time (or
`xattr -d com.apple.quarantine ideae.app`). Shortcuts use Cmd where Linux uses
Ctrl.

macOS gives permissions (Screen Recording, Accessibility, the microphone an
agent's voice input uses, Calendars, Reminders, Contacts, control of other
apps by AppleScript) to a signature, and an ad-hoc one changes with every
build, so they are asked for again after an update. A program in a terminal
asks for them as ideae, and the microphone, Calendars, Reminders, Contacts
and AppleScript are asked for only by an app whose `Info.plist` says what
each is for; without that the program is refused and nothing is asked. One
installed before these were added gets them from `install.sh` run again,
since an update from inside the app replaces the program, not the bundle
around it.

The terminals' daemon outlives the window, and a logout too: left from a
login that ended, it has no network and its new terminals cannot log in. A
window of the next login at the screen replaces it as it starts (its agents
go on when started again) and says so when terminals ended with it. A daemon
of the same login, or one started over ssh, stays; a window started over ssh,
or from a program left from a login that ended, replaces none.

Not there yet: clicks on notifications, the Kotlin language server install.

## Windows

Windows 10 1903 or newer, x64. The `.exe` needs only system DLLs. Terminals
run PowerShell (`pwsh` when installed). Git must be on PATH; Claude Code on
Windows brings Git Bash, which also runs the agent hooks. The headless
browser tab uses Chrome, or Edge when there is no Chrome. State and language
servers live in `%LOCALAPPDATA%\ideae`.

Not there yet: the Kotlin language server install.

## Updates

Release builds ask GitHub for this repository's latest release at start and
every six hours (Settings → General → Updates turns that off). A newer one
shows "↑ update" in the title bar: it downloads that release's build next to
the running one, puts it in its place and restarts. On Linux the agents
keep running through the restart.
