const $ = (id) => document.getElementById(id);
const today = () => new Date().toISOString().slice(0, 10);

async function load() {
  const s = await chrome.storage.local.get({ port: "", token: "", paused: false, enabled: {}, counts: {} });
  $("code").value = s.port && s.token ? `${s.port}:${s.token}` : "";
  $("paused").checked = s.paused;
  $("count").textContent = s.counts[today()] || 0;
  await check(s);
  const box = $("sites");
  box.innerHTML = "";
  for (const site of SITES) {
    const granted = await chrome.permissions.contains({ origins: site.matches });
    const on = !!s.enabled[site.id] && granted;
    const row = document.createElement("div");
    row.className = "row";
    row.innerHTML = `<span>${site.name} <span class="muted">${on ? "on" : "off"}</span></span>`;
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = on;
    cb.onchange = () => toggle(site, cb.checked);
    row.appendChild(cb);
    box.appendChild(row);
  }
}

async function check(s) {
  if (!s.port || !s.token) return ($("cstate").textContent = "not connected");
  try {
    const r = await fetch(`http://127.0.0.1:${s.port}/api/status`, { headers: { Authorization: `Bearer ${s.token}` } });
    $("cstate").innerHTML = r.ok ? '<span class="ok">connected</span>' : `wrong code (HTTP ${r.status})`;
  } catch {
    $("cstate").textContent = "Mindcorpus is not running";
  }
}

async function toggle(site, on) {
  $("err").textContent = "";
  const s = await chrome.storage.local.get({ enabled: {} });
  if (on) {
    // Chrome asks the user to allow this one site; nothing runs on a site that isn't allowed.
    const ok = await chrome.permissions.request({ origins: site.matches });
    if (!ok) return load();
  } else {
    await chrome.permissions.remove({ origins: site.matches }).catch(() => {});
  }
  s.enabled[site.id] = on;
  await chrome.storage.local.set({ enabled: s.enabled });
  await chrome.runtime.sendMessage({ type: "sync-scripts" });
  load();
}

$("save").onclick = async () => {
  const m = $("code").value.trim().match(/^(\d{2,5}):([A-Za-z0-9_-]{8,})$/);
  if (!m) return ($("err").textContent = "That doesn't look like a connection code.");
  await chrome.storage.local.set({ port: m[1], token: m[2] });
  load();
};
$("paused").onchange = () => chrome.storage.local.set({ paused: $("paused").checked });
load();
