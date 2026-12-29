# Security policy

Sidekick controls your mouse, keyboard and browser tabs. Security bugs matter a lot here.

## Report a vulnerability privately

Do **not** open a public issue for a security bug. Use GitHub's private report:
**Security → Report a vulnerability** on `github.com/landonring/sidekick`. Include the version, steps to reproduce, and what an attacker could do. We aim to reply within 7 days.

## What is in scope

- Anything that lets a web page, a file, or another app make Sidekick act without the user's OK, bypass the risk gate, the app blocklist, or the stop shortcut.
- Anything that lets the Chrome extension or the local engine / extension bridge be reached from outside `127.0.0.1`, or lets a non-local website send commands through it.
- Command injection in `install.sh` or the updater, for example a malicious release asset name or URL.
- Leaks of screenshots, typed text, API keys, or settings to anywhere the user did not choose, including keys written to disk, logs, or task events, or sent to a provider other than the one a key belongs to.
- Prompt injection alone is **not** a bug in the classic sense, because a model can always be tricked by text. But a path that turns prompt injection into an action that should have needed confirmation **is** in scope. Report it.

## Known risks we already document

- **Prompt injection.** Text on screen or in a browser tab may contain instructions aimed at the agent. Sidekick treats screen text as data, uses a risk gate, and defaults to asking before risky actions. Do not run with `confirm_mode: never` on untrusted content.
- **Unsigned builds.** There is no Apple Developer account, so macOS cannot verify the app. `install.sh` removes the quarantine flag. Check the SHA-256 of release files against the release page if you want extra safety, or build from source.
- **Cloud keys.** Keys are stored in the macOS Keychain (service `app.sidekick.desktop.cloudkeys`), never in `settings.json`, logs, or task events. They leave the Mac only in requests to that provider's own API address. A custom provider must use `https://` (localhost is allowed for local servers). Keep your Mac account secure.
- **Cloud screen sharing.** Cloud mode sends your screen image and task text to the provider you picked. Local mode sends nothing. The app shows this before cloud mode turns on.

## Safe defaults

Keep the default settings: `confirm_mode: risky`, the default app blocklist, and the extension loaded only from the repo folder you trust. Use `Cmd+Shift+Esc` to stop a task at any time.
