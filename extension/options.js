// Options / status page for the Sidekick Browser Bridge.

const BRIDGE = "http://127.0.0.1:47820";

const els = {
  dot: document.getElementById("dot"),
  statusText: document.getElementById("status-text"),
  lastSeen: document.getElementById("last-seen"),
  connectionId: document.getElementById("connection-id"),
  lastError: document.getElementById("last-error"),
  test: document.getElementById("test"),
  testResult: document.getElementById("test-result"),
};

function render(status) {
  const s = status || {};
  elDot(s.connected ? "ok" : s.last_error ? "bad" : "");
  els.statusText.textContent = s.connected
    ? "Connected to Sidekick"
    : "Not connected. Open the Sidekick app and keep this page open.";
  els.lastSeen.textContent = s.last_seen ? new Date(s.last_seen).toLocaleString() : "-";
  els.connectionId.textContent = s.connection_id ? String(s.connection_id) : "-";
  els.lastError.textContent = s.last_error ? String(s.last_error) : "-";
}

function elDot(kind) {
  els.dot.classList.remove("ok", "bad");
  if (kind) els.dot.classList.add(kind);
}

async function refresh() {
  try {
    const data = await chrome.storage.local.get("sidekick_status");
    render(data.sidekick_status);
  } catch (e) {
    els.statusText.textContent = "Could not read status.";
  }
}

els.test.addEventListener("click", async () => {
  els.test.disabled = true;
  els.testResult.textContent = "Testing...";
  try {
    const res = await fetch(`${BRIDGE}/extension/register`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        client: "chrome-extension-options",
        version: chrome.runtime.getManifest().version,
      }),
      signal: AbortSignal.timeout(6000),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (!data || !data.connection_id) throw new Error("Bad reply from bridge");
    els.testResult.textContent = "Bridge is reachable. The background worker keeps the real connection.";
  } catch (e) {
    els.testResult.textContent =
      "Bridge is not reachable. Open the Sidekick app on this Mac, then try again. (" +
      String((e && e.message) || e) +
      ")";
  } finally {
    els.test.disabled = false;
  }
});

chrome.storage.onChanged.addListener((changes, area) => {
  if (area === "local" && changes.sidekick_status) {
    render(changes.sidekick_status.newValue);
  }
});

refresh();
setInterval(refresh, 3000);
