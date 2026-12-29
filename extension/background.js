// Sidekick Browser Bridge: service worker.
// It registers with the local Sidekick app bridge (127.0.0.1:47820), long-polls
// for tab commands, runs them with the chrome.tabs / chrome.scripting APIs, and
// posts the result back. It never evaluates code sent over the bridge.

const BRIDGE = "http://127.0.0.1:47820";
const POLL_TIMEOUT_MS = 20000;
const BACKOFF_MIN_MS = 1000;
const BACKOFF_MAX_MS = 5000;
const READ_TEXT_LIMIT = 8000;

let connectionId = null;
let loopRunning = false;
let backoffMs = BACKOFF_MIN_MS;
let wakeTimer = null;

// ---------- status helpers ----------

async function setStatus(patch) {
  const status = {
    connected: false,
    connection_id: connectionId,
    last_error: null,
    last_seen: null,
    updated_at: new Date().toISOString(),
    ...patch,
  };
  try {
    await chrome.storage.local.set({ sidekick_status: status });
  } catch (e) {
    // Storage failure must never stop the loop.
  }
  try {
    await chrome.action.setBadgeText({ text: status.connected ? "on" : "" });
    if (status.connected) {
      await chrome.action.setBadgeBackgroundColor({ color: "#38BDF8" });
    }
  } catch (e) {
    // Badge is cosmetic.
  }
  return status;
}

function sleep(ms) {
  return new Promise((resolve) => {
    wakeTimer = setTimeout(resolve, ms);
  });
}

// ---------- bridge calls ----------

async function register() {
  const res = await fetch(`${BRIDGE}/extension/register`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      client: "chrome-extension",
      version: chrome.runtime.getManifest().version,
    }),
    signal: AbortSignal.timeout(8000),
  });
  if (!res.ok) throw new Error(`register failed: HTTP ${res.status}`);
  const data = await res.json();
  if (!data || typeof data.connection_id !== "string" || !data.connection_id) {
    throw new Error("register failed: no connection_id");
  }
  return data.connection_id;
}

async function poll() {
  const res = await fetch(
    `${BRIDGE}/extension/poll?connection_id=${encodeURIComponent(connectionId)}`,
    { signal: AbortSignal.timeout(POLL_TIMEOUT_MS) }
  );
  if (res.status === 404) {
    // The app forgot this connection (for example after a restart). Register again.
    const err = new Error("connection unknown");
    err.reconnect = true;
    throw err;
  }
  if (!res.ok) throw new Error(`poll failed: HTTP ${res.status}`);
  return res.json();
}

async function postResult(id, ok, data, error) {
  const res = await fetch(`${BRIDGE}/extension/result`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ id, ok, data: data ?? null, error: error ?? null }),
    signal: AbortSignal.timeout(8000),
  });
  if (!res.ok) throw new Error(`result failed: HTTP ${res.status}`);
}

// ---------- command handlers ----------

function checkHttpUrl(value) {
  if (typeof value !== "string" || value.length === 0 || value.length > 4096) {
    throw new Error("url must be a non-empty string");
  }
  let u;
  try {
    u = new URL(value);
  } catch (e) {
    throw new Error("url is not valid");
  }
  if (u.protocol !== "http:" && u.protocol !== "https:") {
    throw new Error("only http and https URLs are allowed");
  }
  return u.toString();
}

function checkTabId(value) {
  const n = Number(value);
  if (!Number.isInteger(n) || n < 0) throw new Error("tabId must be a number");
  return n;
}

const handlers = {
  async "tabs.list"() {
    const tabs = await chrome.tabs.query({});
    return {
      tabs: tabs.map((t) => ({
        id: t.id,
        title: t.title ?? "",
        url: t.url ?? "",
        active: Boolean(t.active),
        windowId: t.windowId,
      })),
    };
  },

  async "tabs.open"(args) {
    const url = checkHttpUrl(args.url);
    const tab = await chrome.tabs.create({ url, active: true });
    return { tabId: tab.id };
  },

  async "tabs.switch"(args) {
    const tabId = checkTabId(args.tabId);
    const tab = await chrome.tabs.update(tabId, { active: true });
    if (tab && tab.windowId != null) {
      await chrome.windows.update(tab.windowId, { focused: true }).catch(() => {});
    }
    return { ok: true };
  },

  async "tabs.navigate"(args) {
    const tabId = checkTabId(args.tabId);
    const url = checkHttpUrl(args.url);
    await chrome.tabs.update(tabId, { url });
    return { ok: true };
  },

  async "tabs.read"(args) {
    const tabId = checkTabId(args.tabId);
    const tab = await chrome.tabs.get(tabId);
    let page = { title: tab.title ?? "", url: tab.url ?? "", text: "" };
    try {
      const results = await chrome.scripting.executeScript({
        target: { tabId },
        func: () => ({
          title: document.title,
          url: location.href,
          text: (document.body && document.body.innerText) || "",
        }),
      });
      if (Array.isArray(results) && results[0] && results[0].result) {
        page = results[0].result;
      }
    } catch (e) {
      // Some pages cannot be scripted (chrome://, Web Store). Give a clear error.
      const msg = String((e && e.message) || e);
      if (!/cannot be scripted|Cannot access|chrome:\/\/|extension/i.test(msg)) {
        throw e;
      }
      throw new Error("this page cannot be read by the extension; use screen control for it");
    }
    const text = String(page.text ?? "").slice(0, READ_TEXT_LIMIT);
    return {
      title: String(page.title ?? ""),
      url: String(page.url ?? ""),
      text,
    };
  },

  async "tabs.close"(args) {
    const tabId = checkTabId(args.tabId);
    await chrome.tabs.remove(tabId);
    return { ok: true };
  },
};

async function runCommand(command) {
  const name = command && command.command;
  const args = (command && command.args) || {};
  const handler = Object.prototype.hasOwnProperty.call(handlers, name)
    ? handlers[name]
    : null;
  if (!handler) {
    throw new Error(`unknown command: ${String(name)}`);
  }
  return handler(args);
}

// ---------- main loop ----------

async function ensureRegistered() {
  if (!connectionId) {
    connectionId = await register();
  }
  return connectionId;
}

async function loop() {
  if (loopRunning) return;
  loopRunning = true;
  try {
    while (true) {
      try {
        await ensureRegistered();
        backoffMs = BACKOFF_MIN_MS;
        const msg = await poll();
        await setStatus({
          connected: true,
          last_error: null,
          last_seen: new Date().toISOString(),
        });
        if (msg && msg.command) {
          const cmd = msg.command;
          try {
            const data = await runCommand(cmd);
            await postResult(cmd.id, true, data, null);
          } catch (e) {
            await postResult(cmd.id, false, null, String((e && e.message) || e));
          }
        }
      } catch (e) {
        if (e && e.reconnect) connectionId = null;
        await setStatus({
          connected: false,
          last_error: String((e && e.message) || e),
        });
        await sleep(backoffMs);
        backoffMs = Math.min(backoffMs * 2, BACKOFF_MAX_MS);
      }
    }
  } finally {
    loopRunning = false;
  }
}

// ---------- wake-ups ----------

chrome.runtime.onInstalled.addListener(() => {
  chrome.alarms.create("sidekick-keepalive", { periodInMinutes: 0.5 });
  loop();
});

chrome.runtime.onStartup.addListener(() => {
  chrome.alarms.create("sidekick-keepalive", { periodInMinutes: 0.5 });
  loop();
});

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === "sidekick-keepalive") {
    loop();
  }
});

// A click on the toolbar icon opens the options/status page.
chrome.action.onClicked.addListener(() => {
  chrome.runtime.openOptionsPage();
});

// Wake immediately when the worker starts (service worker cold start).
loop();
