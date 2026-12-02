importScripts("sites.js");

async function settings() {
  return chrome.storage.local.get({ port: "", token: "", paused: false, enabled: {}, counts: {} });
}

function today() {
  return new Date().toISOString().slice(0, 10);
}

// Content scripts are registered only for sites the user switched on (and granted) in the popup.
async function syncScripts() {
  const s = await settings();
  const existing = (await chrome.scripting.getRegisteredContentScripts()).map((c) => c.id);
  if (existing.length) await chrome.scripting.unregisterContentScripts({ ids: existing });
  for (const site of SITES) {
    if (!s.enabled[site.id]) continue;
    const granted = await chrome.permissions.contains({ origins: site.matches });
    if (!granted) continue;
    await chrome.scripting.registerContentScripts([{ id: site.id, matches: site.matches, js: ["capture.js"], runAt: "document_idle" }]);
  }
}

chrome.runtime.onInstalled.addListener(syncScripts);
chrome.runtime.onStartup.addListener(syncScripts);

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (msg.type === "sync-scripts") {
    syncScripts().then(() => reply({ ok: true }), (e) => reply({ ok: false, error: String(e) }));
    return true;
  }
  if (msg.type === "capture") {
    send(msg.payload).then(reply, (e) => reply({ ok: false, error: String(e) }));
    return true;
  }
});

async function send(payload) {
  const s = await settings();
  if (s.paused) return { ok: false, paused: true };
  if (!s.enabled[payload.source]) return { ok: false, error: "site not enabled" };
  if (!s.port || !s.token) return { ok: false, error: "not connected to Mindcorpus" };
  const r = await fetch(`http://127.0.0.1:${s.port}/api/ingest`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${s.token}` },
    body: JSON.stringify(payload),
  });
  const body = await r.json().catch(() => ({}));
  if (!r.ok) return { ok: false, error: body.error || `HTTP ${r.status}` };
  const counts = s.counts[today()] ? s.counts : { [today()]: 0 };
  counts[today()] = (counts[today()] || 0) + payload.messages.length;
  await chrome.storage.local.set({ counts, lastError: "" });
  return body;
}
