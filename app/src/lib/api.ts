// Client for the local Mindcorpus API (127.0.0.1, token-protected).
declare const __DEV_API_PORT__: string
declare const __DEV_API_TOKEN__: string

export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

let conn: { base: string; token: string } | null = null
let connecting: Promise<{ base: string; token: string }> | null = null

async function connection() {
  if (conn) return conn
  if (!connecting) {
    connecting = (async () => {
      if (inTauri) {
        const { invoke } = await import('@tauri-apps/api/core')
        conn = await invoke<{ base: string; token: string }>('api_info')
      } else {
        const params = new URLSearchParams(location.search)
        const port = params.get('port') || __DEV_API_PORT__ || '47821'
        conn = { base: `http://127.0.0.1:${port}`, token: params.get('token') || __DEV_API_TOKEN__ }
      }
      return conn!
    })()
  }
  return connecting
}

export async function api<T = any>(path: string, opts: { method?: string; body?: unknown; query?: Record<string, unknown> } = {}): Promise<T> {
  const c = await connection()
  const q = opts.query
    ? '?' + Object.entries(opts.query).filter(([, v]) => v !== undefined && v !== null && v !== '').map(([k, v]) => `${k}=${encodeURIComponent(String(v))}`).join('&')
    : ''
  const res = await fetch(`${c.base}/api${path}${q}`, {
    method: opts.method || (opts.body !== undefined ? 'POST' : 'GET'),
    headers: { 'x-mc-token': c.token, ...(opts.body !== undefined ? { 'content-type': 'application/json' } : {}) },
    body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined,
  })
  const data = await res.json().catch(() => ({}))
  if (!res.ok) throw new Error((data as any).error || `HTTP ${res.status}`)
  return data as T
}

export type ChatEvent =
  | { type: 'meta'; data: { thread_id: number; citations: Citation[]; query: string; provider: string; model: string; external: boolean } }
  | { type: 'token'; data: { t: string } }
  | { type: 'tool'; data: ToolStep }
  | { type: 'citations'; data: Citation[] }
  | { type: 'done' }
  | { type: 'error'; message: string }

/** One thing the assistant did with a tool. `audit` ids can be undone (newest first). */
export interface ToolStep {
  name: string
  label: string
  ok: boolean
  audit: number[]
  undone?: boolean
}

export const CHANGING_TOOLS = new Set(['remember', 'update_note', 'set_memory_status', 'move_items', 'create_project', 'rename_project', 'set_project_status', 'merge_projects'])

export async function undoStep(step: ToolStep) {
  for (const id of [...step.audit].reverse()) await api(`/audit/${id}/undo`, { body: {} })
}

export async function chatStream(body: { thread_id?: number | null; message: string; filters?: unknown }, on: (e: ChatEvent) => void, signal?: AbortSignal) {
  const c = await connection()
  const res = await fetch(`${c.base}/api/chat`, {
    method: 'POST',
    headers: { 'x-mc-token': c.token, 'content-type': 'application/json' },
    body: JSON.stringify(body),
    signal,
  })
  if (!res.ok || !res.body) throw new Error(`HTTP ${res.status}`)
  const reader = res.body.getReader()
  const dec = new TextDecoder()
  let buf = ''
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    buf += dec.decode(value, { stream: true })
    let i
    while ((i = buf.indexOf('\n\n')) >= 0) {
      const block = buf.slice(0, i)
      buf = buf.slice(i + 2)
      let ev = 'message'
      const data: string[] = []
      for (const line of block.split('\n')) {
        if (line.startsWith('event:')) ev = line.slice(6).trim()
        else if (line.startsWith('data:')) data.push(line.slice(5).replace(/^ /, ''))
      }
      const d = data.join('\n')
      if (ev === 'meta') on({ type: 'meta', data: JSON.parse(d) })
      else if (ev === 'token') on({ type: 'token', data: JSON.parse(d) })
      else if (ev === 'tool') on({ type: 'tool', data: JSON.parse(d) })
      else if (ev === 'citations') on({ type: 'citations', data: JSON.parse(d) })
      else if (ev === 'done') on({ type: 'done' })
      else if (ev === 'error') on({ type: 'error', message: d })
    }
  }
}

export async function pickFolder(): Promise<string | null> {
  if (!inTauri) return window.prompt('Folder path to index')
  const { open } = await import('@tauri-apps/plugin-dialog')
  const r = await open({ directory: true, multiple: false })
  return typeof r === 'string' ? r : null
}

export async function pickFile(filters?: { name: string; extensions: string[] }[]): Promise<string | null> {
  if (!inTauri) return window.prompt('File path')
  const { open } = await import('@tauri-apps/plugin-dialog')
  const r = await open({ directory: false, multiple: false, filters })
  return typeof r === 'string' ? r : null
}

export async function openExternal(url: string) {
  if (inTauri) {
    const { openUrl } = await import('@tauri-apps/plugin-opener')
    await openUrl(url)
  } else window.open(url, '_blank')
}

export async function openPath(path: string) {
  if (inTauri) {
    const { openPath } = await import('@tauri-apps/plugin-opener')
    await openPath(path)
  } else await api('/reveal', { body: { path } })
}

export async function revealPath(path: string) {
  await api('/reveal', { body: { path } })
}

// ---------- types ----------
export interface RecordRow {
  id: number
  title: string
  kind: string
  source_kind: string
  path: string | null
  url: string | null
  created_at: number | null
  updated_at: number | null
  project_id: number | null
  project: string | null
  project_origin: string | null
  summary: string | null
  word_count: number
  status: string
  ai_status: string
  indexed_at: number
}
export interface Memory {
  id: number
  kind: string
  text: string
  evidence: string | null
  evidence_role: string | null
  origin: 'user_stated' | 'ai_inferred'
  confidence: number
  status: string
  ts: number | null
  model: string | null
  record_id?: number
  record_title?: string
  source_kind?: string
  project?: string | null
  project_id?: number | null
}
export interface Citation {
  n: number
  record_id: number
  title: string
  date: number | null
  source_kind: string
  project: string | null
  snippet: string
  path: string | null
  url: string | null
}
export interface Hit {
  record_id: number
  chunk_id: number
  title: string
  kind: string
  source_kind: string
  path: string | null
  url: string | null
  date: number | null
  project: string | null
  project_id: number | null
  snippet: string
  role: string | null
  score: number
  matched: string[]
}
export interface Project {
  id: number
  name: string
  status: string
  origin: string
  summary: string | null
  aliases: string[]
  count: number
  first: number | null
  last: number | null
  conversations: number
  files: number
  open: number
  decisions: number
}
