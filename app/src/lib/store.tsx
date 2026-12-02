import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react'
import { api } from './api'

export type Route =
  | { page: 'brain'; mode?: string }
  | { page: 'ask'; thread?: number; q?: string }
  | { page: 'timeline' }
  | { page: 'projects'; id?: number }
  | { page: 'conversations' }
  | { page: 'documents' }
  | { page: 'ideas'; kind?: string }
  | { page: 'inbox' }
  | { page: 'sources' }
  | { page: 'settings'; tab?: string }
  | { page: 'capture'; daily?: boolean }
  | { page: 'notes'; note?: string; record?: number }
  | { page: 'resume' }
  | { page: 'charts'; view?: string }

interface Ctx {
  route: Route
  go: (r: Route) => void
  openRecord: (id: number | null) => void
  recordId: number | null
  palette: boolean
  setPalette: (v: boolean) => void
  status: any
  stats: any
  refreshStats: () => void
  toast: (msg: string, kind?: 'ok' | 'err') => void
  toasts: { id: number; msg: string; kind: string }[]
}

const C = createContext<Ctx>(null as any)
export const useApp = () => useContext(C)

function parseHash(): Route {
  const h = location.hash.replace(/^#\/?/, '')
  const [page, arg] = h.split('/')
  switch (page) {
    case 'capture':
      return { page: 'capture', daily: arg === 'daily' }
    case 'projects':
      return { page: 'projects', id: arg ? Number(arg) : undefined }
    case 'ask':
      return { page: 'ask', thread: arg ? Number(arg) : undefined }
    case 'timeline':
    case 'conversations':
    case 'documents':
    case 'inbox':
    case 'sources':
      return { page } as Route
    case 'brain':
      return { page: 'brain', mode: arg }
    case 'ideas':
      return { page: 'ideas', kind: arg }
    case 'settings':
      return { page: 'settings', tab: arg }
    case 'notes':
      return { page: 'notes', note: arg ? decodeURIComponent(arg) : undefined }
    case 'resume':
      return { page: 'resume' }
    case 'charts':
      return { page: 'charts', view: arg }
    default:
      return { page: 'brain' }
  }
}

function toHash(r: Route) {
  if (r.page === 'projects' && r.id) return `#/projects/${r.id}`
  if (r.page === 'ask' && r.thread) return `#/ask/${r.thread}`
  if (r.page === 'ideas' && r.kind) return `#/ideas/${r.kind}`
  if (r.page === 'settings' && r.tab) return `#/settings/${r.tab}`
  if (r.page === 'notes' && r.note) return `#/notes/${encodeURIComponent(r.note)}`
  if (r.page === 'capture' && r.daily) return '#/capture/daily'
  if (r.page === 'charts' && r.view) return `#/charts/${r.view}`
  if (r.page === 'brain' && r.mode && r.mode !== 'brain') return `#/brain/${r.mode}`
  return `#/${r.page}`
}

export function AppProvider({ children }: { children: ReactNode }) {
  const [route, setRoute] = useState<Route>(parseHash)
  const [recordId, setRecordId] = useState<number | null>(null)
  const [palette, setPalette] = useState(false)
  const [status, setStatus] = useState<any>(null)
  const [stats, setStats] = useState<any>(null)
  const [toasts, setToasts] = useState<{ id: number; msg: string; kind: string }[]>([])
  const pendingRoute = useRef<Route | null>(null)

  useEffect(() => {
    const f = () => {
      const r = parseHash()
      if (pendingRoute.current && toHash(pendingRoute.current) === location.hash) setRoute(pendingRoute.current)
      else setRoute(r)
      pendingRoute.current = null
    }
    window.addEventListener('hashchange', f)
    return () => window.removeEventListener('hashchange', f)
  }, [])

  const go = useCallback((r: Route) => {
    pendingRoute.current = r
    const h = toHash(r)
    if (location.hash === h) setRoute(r)
    else location.hash = h
  }, [])

  const refreshStats = useCallback(() => {
    api('/stats').then(setStats).catch(() => {})
  }, [])

  useEffect(() => {
    let alive = true
    const tick = () => {
      api('/status').then((s) => alive && setStatus(s)).catch(() => alive && setStatus({ offline: true }))
    }
    tick()
    refreshStats()
    const a = setInterval(tick, 2500)
    const b = setInterval(refreshStats, 15000)
    return () => {
      alive = false
      clearInterval(a)
      clearInterval(b)
    }
  }, [refreshStats])

  const toast = useCallback((msg: string, kind: 'ok' | 'err' = 'ok') => {
    const id = Date.now() + Math.random()
    setToasts((t) => [...t, { id, msg, kind }])
    setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), 4200)
  }, [])

  return (
    <C.Provider value={{ route, go, openRecord: setRecordId, recordId, palette, setPalette, status, stats, refreshStats, toast, toasts }}>
      {children}
    </C.Provider>
  )
}

/** Small data hook with reload. */
export function useApi<T = any>(path: string | null, query?: Record<string, unknown>, deps: unknown[] = []) {
  const [data, setData] = useState<T | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [loading, setLoading] = useState(false)
  const [n, setN] = useState(0)
  const key = JSON.stringify(query || {})
  useEffect(() => {
    if (!path) return
    let alive = true
    setLoading(true)
    api<T>(path, { query })
      .then((d) => alive && (setData(d), setError(null)))
      .catch((e) => alive && setError(String(e.message || e)))
      .finally(() => alive && setLoading(false))
    return () => {
      alive = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, key, n, ...deps])
  return { data, error, loading, reload: () => setN((x) => x + 1), setData }
}
