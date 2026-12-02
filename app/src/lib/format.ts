export const SOURCES: Record<string, { label: string; color: string }> = {
  claude_code: { label: 'Claude Code', color: '#3ee6d4' },
  codex: { label: 'Codex', color: '#a78bfa' },
  antigravity: { label: 'Gemini · Antigravity', color: '#60a5fa' },
  chatgpt_export: { label: 'ChatGPT', color: '#34d399' },
  claude_export: { label: 'Claude', color: '#f59e8b' },
  gemini_takeout: { label: 'Gemini', color: '#7dd3fc' },
  ai_export: { label: 'AI export', color: '#93c5fd' },
  chrome_bookmarks: { label: 'Bookmarks', color: '#fbbf24' },
  folder: { label: 'Files', color: '#f5c46b' },
  capture: { label: 'Capture', color: '#f472b6' },
}
export const source = (k: string) => SOURCES[k] || { label: k, color: '#94a3b8' }

export const KIND_LABEL: Record<string, string> = {
  decision: 'Decision', idea: 'Idea', task: 'Task', question: 'Question', goal: 'Goal', preference: 'Preference', plan: 'Plan', fact: 'Fact',
}
export const KIND_COLOR: Record<string, string> = {
  decision: '#3ee6d4', idea: '#a78bfa', task: '#fbbf24', question: '#60a5fa', goal: '#34d399', preference: '#f472b6', plan: '#7dd3fc', fact: '#cbd5e1',
}

export function fmtDate(ms: number | null | undefined, withTime = false) {
  if (!ms) return 'date unknown'
  const d = new Date(ms)
  return d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric', ...(withTime ? { hour: '2-digit', minute: '2-digit' } : {}) })
}

export function ago(ms: number | null | undefined) {
  if (!ms) return '—'
  const s = (Date.now() - ms) / 1000
  if (s < 60) return 'just now'
  if (s < 3600) return `${Math.floor(s / 60)}m ago`
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`
  if (s < 86400 * 30) return `${Math.floor(s / 86400)}d ago`
  if (s < 86400 * 365) return `${Math.floor(s / 86400 / 30)}mo ago`
  return `${(s / 86400 / 365).toFixed(1)}y ago`
}

export function num(n: number) {
  return n >= 1e6 ? (n / 1e6).toFixed(1) + 'M' : n >= 1e4 ? (n / 1e3).toFixed(0) + 'k' : n >= 1e3 ? (n / 1e3).toFixed(1) + 'k' : String(n)
}

export function hashHue(s: string) {
  let h = 0
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0
  // keep hues in the teal → violet → blue band, plus a few warm accents
  const band = [168, 176, 186, 196, 210, 225, 245, 260, 272, 285, 300, 330, 38, 150]
  return band[h % band.length]
}
