// Reads the chat on the page and sends finished messages to Mindcorpus (through the extension's
// background worker). A message is sent once its text has stopped changing (streaming finished).
(() => {
  if (window.__mindcorpusCapture) return;
  window.__mindcorpusCapture = true;
  const host = location.hostname;
  const source = host.includes("claude") ? "claude" : host.includes("gemini") ? "gemini" : "chatgpt";

  function conversationId() {
    const m = location.pathname.match(/\/(?:c|chat|app)\/([A-Za-z0-9_-]{6,})/);
    return m ? m[1] : null;
  }

  function text(el) {
    return (el.innerText || "").replace(/\n{3,}/g, "\n\n").trim();
  }

  // Messages on the page, in order: [{role, text}]
  function readMessages() {
    const out = [];
    if (source === "chatgpt") {
      document.querySelectorAll("[data-message-author-role]").forEach((el) => {
        const role = el.getAttribute("data-message-author-role");
        if (role === "user" || role === "assistant") out.push({ role, text: text(el) });
      });
    } else if (source === "claude") {
      document.querySelectorAll('[data-testid="user-message"], .font-claude-response, [data-testid="assistant-message"]').forEach((el) => {
        if (el.parentElement && el.parentElement.closest('[data-testid="user-message"], .font-claude-response, [data-testid="assistant-message"]')) return;
        out.push({ role: el.matches('[data-testid="user-message"]') ? "user" : "assistant", text: text(el) });
      });
    } else {
      document.querySelectorAll("user-query, model-response").forEach((el) => {
        out.push({ role: el.tagName.toLowerCase() === "user-query" ? "user" : "assistant", text: text(el) });
      });
    }
    return out.filter((m) => m.text);
  }

  let convo = null;
  let sent = 0;
  let last = [];

  function tick() {
    const id = conversationId();
    if (!id) return;
    if (id !== convo) {
      convo = id;
      sent = 0;
      last = [];
      // Already-shown messages of a conversation opened later are sent once; the server ignores repeats.
    }
    const now = readMessages();
    const ready = [];
    for (let i = sent; i < now.length; i++) {
      const stable = last[i] && last[i].text === now[i].text && last[i].role === now[i].role;
      if (!stable) break;
      ready.push({ ...now[i], ts: Date.now() });
    }
    last = now;
    if (!ready.length) return;
    const title = document.title.replace(/\s*[-|]\s*(Claude|ChatGPT|Gemini).*$/i, "").trim();
    chrome.runtime.sendMessage(
      { type: "capture", payload: { source, conversation_id: id, title, url: location.href.split("?")[0], messages: ready } },
      (r) => {
        if (r && r.ok) sent += ready.length;
      }
    );
  }

  setInterval(tick, 1000);
})();
