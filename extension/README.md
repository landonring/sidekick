# Sidekick Browser Bridge (Chrome extension)

This small Chrome extension lets the Sidekick app list, open, switch, navigate, read and close browser tabs. It talks only to the Sidekick app on this Mac at `http://127.0.0.1:47820`. It does not send data to the internet.

The extension is optional. Without it, Sidekick can still use Chrome through normal screen control.

## Load the extension (unpacked)

1. Open Chrome.
2. Go to `chrome://extensions`.
3. Turn on **Developer mode** (top right).
4. Click **Load unpacked**.
5. Pick the `extension/` folder in this repository.
6. Pin **Sidekick Browser Bridge** to the toolbar if you want to see its status badge.
7. Open the Sidekick app. Click the extension icon to see the status page. It should say **Connected to Sidekick**.

If it says not connected, make sure the Sidekick app is open, then click **Test connection**.

## What it can do

- List open tabs (id, title, URL, active state).
- Open an `http` or `https` URL in a new tab.
- Switch to a tab and focus its window.
- Navigate an existing tab to an `http` or `https` URL.
- Read the title, URL and visible text of a tab (first 8000 characters).
- Close a tab.

It never runs code sent from the Sidekick app. It only accepts the fixed commands above.

Some pages cannot be read by extensions: `chrome://` pages, the Chrome Web Store and other browser-internal pages. For those pages, Sidekick falls back to screen control.

## Remove it

Go to `chrome://extensions`, then click **Remove** on **Sidekick Browser Bridge**. Nothing else on your Mac changes.
