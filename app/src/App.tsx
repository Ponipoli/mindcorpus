import { useEffect, useState } from 'react'
import {
  Brain as BrainIcon, CalendarRange, ChartColumn, ChevronDown, FileCheck2, FileText, FolderKanban, HardDrive, Inbox as InboxIcon,
  Lightbulb, MessageSquareText, MessagesSquare, NotebookPen, Plus, Search, Settings as SettingsIcon, type LucideIcon,
} from 'lucide-react'
import { AnimatePresence, motion } from 'framer-motion'
import clsx from 'clsx'
import { AppProvider, useApp, type Route } from './lib/store'
import { api, inTauri } from './lib/api'
import { num } from './lib/format'
import { CommandPalette } from './components/CommandPalette'
import { RecordDrawer } from './components/RecordDrawer'
import { BrainPage } from './pages/BrainPage'
import { AskPage } from './pages/AskPage'
import { TimelinePage } from './pages/TimelinePage'
import { ProjectsPage } from './pages/ProjectsPage'
import { RecordsPage } from './pages/RecordsPage'
import { IdeasPage } from './pages/IdeasPage'
import { InboxPage, CapturePage } from './pages/InboxPage'
import { SourcesPage } from './pages/SourcesPage'
import { SettingsPage } from './pages/SettingsPage'
import { LockGate } from './components/LockGate'
import { applyTheme } from './lib/theme'
import { NotesPage } from './pages/NotesPage'
import { ChartsPage } from './pages/ChartsPage'
import { ResumePage } from './pages/ResumePage'

type NavItem = { page: Route['page']; label: string; icon: LucideIcon }
const NAV_TOP: NavItem[] = [
  { page: 'inbox', label: 'Inbox', icon: InboxIcon },
  { page: 'ask', label: 'Ask', icon: MessageSquareText },
]
const NAV_GROUPS: { key: string; label: string; items: NavItem[] }[] = [
  {
    key: 'explore', label: 'Explore', items: [
      { page: 'brain', label: 'Brain', icon: BrainIcon },
      { page: 'timeline', label: 'Timeline', icon: CalendarRange },
      { page: 'charts', label: 'Charts', icon: ChartColumn },
    ],
  },
  {
    key: 'library', label: 'Library', items: [
      { page: 'projects', label: 'Projects', icon: FolderKanban },
      { page: 'conversations', label: 'Conversations', icon: MessagesSquare },
      { page: 'documents', label: 'Documents', icon: FileText },
      { page: 'ideas', label: 'Ideas & decisions', icon: Lightbulb },
      { page: 'notes', label: 'Notes', icon: NotebookPen },
    ],
  },
  {
    key: 'tools', label: 'Tools', items: [
      { page: 'resume', label: 'Résumé check', icon: FileCheck2 },
      { page: 'sources', label: 'Sources', icon: HardDrive },
    ],
  },
]

function NavButton({ n, active, onClick }: { n: NavItem; active: boolean; onClick: () => void }) {
  const I = n.icon
  return (
    <button
      onClick={onClick}
      className={clsx(
        'w-full h-[30px] flex items-center gap-2.5 px-2 rounded-[6px] text-[13px] text-left transition-colors',
        active ? 'bg-ink-800 text-white font-medium' : 'text-mist-400 hover:bg-ink-900 hover:text-mist-100',
      )}
    >
      <I size={15} strokeWidth={1.75} className={active ? 'text-white' : 'text-mist-500'} />
      <span className="truncate">{n.label}</span>
    </button>
  )
}

function Sidebar() {
  const { route, go, setPalette, status, stats } = useApp()
  const [closed, setClosed] = useState<Record<string, boolean>>(() => {
    try {
      return JSON.parse(localStorage.getItem('mc-nav') || '{}')
    } catch {
      return {}
    }
  })
  const fold = (k: string) => setClosed((c) => {
    const n = { ...c, [k]: !c[k] }
    localStorage.setItem('mc-nav', JSON.stringify(n))
    return n
  })
  const indexing = status && Object.keys(status.progress || {}).length > 0
  const total = stats ? stats.chunks || 1 : 1
  const embPct = stats ? Math.round((100 * (stats.embedded || 0)) / total) : 0
  const noAi = status?.ai === 'no AI connected'
  const line = indexing ? (Object.values(status.progress)[0] as string) : embPct < 100 ? `Indexing ${embPct}%` : noAi ? 'No AI connected' : status?.ai === 'idle' || status?.ai === 'memory extraction is off' ? 'Up to date' : status?.ai || '…'
  return (
    <aside className="w-[216px] shrink-0 flex flex-col border-r border-ink-800 bg-black">
      <div className="px-4 pt-5 pb-4 flex items-center gap-2 text-[16px] tracking-[-0.02em] text-white select-none">
        <span className="h-6 w-6 rounded-[6px] bg-white text-black grid place-items-center"><BrainIcon size={14} strokeWidth={2.2} /></span>
        <span><span className="font-semibold">mind</span><span className="font-normal">corpus</span></span>
      </div>
      <button
        onClick={() => setPalette(true)}
        className="mx-3 mb-3 h-8 flex items-center gap-2 rounded-[6px] border border-ink-700 bg-ink-900/60 px-2.5 text-mist-400 hover:border-ink-500 hover:text-mist-200 transition-colors"
      >
        <Search size={14} strokeWidth={1.75} />
        <span className="flex-1 text-left text-[12.5px]">Ask or search</span>
        <kbd className="text-[10px] text-mist-500 font-sans border border-ink-700 rounded-[4px] px-1 leading-[16px]">Ctrl K</kbd>
      </button>
      <nav className="flex-1 overflow-y-auto px-2.5 pb-3">
        <div className="space-y-px">
          {NAV_TOP.map((n) => <NavButton key={n.page} n={n} active={route.page === n.page} onClick={() => go({ page: n.page } as Route)} />)}
        </div>
        {NAV_GROUPS.map((g) => (
          <div key={g.key} className="mt-4">
            <button onClick={() => fold(g.key)} className="group w-full flex items-center gap-1 px-2 h-6 text-[11px] font-medium text-mist-500 hover:text-mist-300">
              {g.label}
              <ChevronDown size={12} className={clsx('transition-transform', closed[g.key] && '-rotate-90')} />
            </button>
            {!closed[g.key] && (
              <div className="space-y-px mt-0.5">
                {g.items.map((n) => <NavButton key={n.page} n={n} active={route.page === n.page} onClick={() => go({ page: n.page } as Route)} />)}
              </div>
            )}
          </div>
        ))}
        <div className="mt-4 space-y-px">
          <NavButton n={{ page: 'settings', label: 'Settings', icon: SettingsIcon }} active={route.page === 'settings'} onClick={() => go({ page: 'settings' })} />
          <button onClick={() => go({ page: 'inbox' })} className="w-full h-[30px] flex items-center gap-2.5 px-2 rounded-[6px] text-[13px] text-mist-400 hover:bg-ink-900 hover:text-mist-100">
            <Plus size={15} strokeWidth={1.75} className="text-mist-500" /> Add
          </button>
        </div>
      </nav>
      <div className="px-4 py-3.5 space-y-1.5 text-[11px] text-mist-500 border-t border-ink-800">
        {status?.offline ? (
          <div className="text-bad-fg">Backend not reachable</div>
        ) : (
          <>
            <Row label="Items" value={stats ? num(stats.records) : '—'} />
            <Row label="Memories" value={stats ? num(stats.memories) : '—'} />
            <div className="h-px bg-ink-700 overflow-hidden"><div className="h-full bg-white/70 transition-all" style={{ width: `${embPct}%` }} /></div>
            <button className={clsx('block truncate text-left w-full', line === 'No AI connected' && 'text-mist-200 underline underline-offset-2 decoration-ink-400')} title={status?.ai} onClick={() => noAi && go({ page: 'settings' })}>
              {line}
            </button>
            {status?.dbHealth?.startsWith('damaged') && (
              <button className="block text-left w-full text-bad-fg" title={status.dbHealth} onClick={() => go({ page: 'settings', tab: 'data' })}>Database problem found. Automatic backups are in Backup & export</button>
            )}
          </>
        )}
      </div>
    </aside>
  )
}

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex justify-between">
      <span>{label}</span>
      <span className="tabular-nums text-mist-300">{value}</span>
    </div>
  )
}

function Toasts() {
  const { toasts } = useApp()
  return (
    <div className="fixed bottom-5 right-5 z-[80] space-y-2">
      <AnimatePresence>
        {toasts.map((t) => (
          <motion.div key={t.id} initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }}
            className={clsx('glass rounded-[5px] px-4 py-2.5 text-[13px] max-w-sm', t.kind === 'err' ? 'text-bad-fg' : 'text-mist-100')}>
            {t.msg}
          </motion.div>
        ))}
      </AnimatePresence>
    </div>
  )
}

/** Files dropped anywhere on the window go to the inbox (Tauri provides real paths). */
function useFileDrop() {
  const { toast, refreshStats } = useApp()
  const [over, setOver] = useState(false)
  useEffect(() => {
    if (!inTauri) return
    let un: (() => void) | undefined
    import('@tauri-apps/api/webview').then(({ getCurrentWebview }) =>
      getCurrentWebview()
        .onDragDropEvent(async (e) => {
          if (e.payload.type === 'over' || e.payload.type === 'enter') setOver(true)
          else if (e.payload.type === 'leave') setOver(false)
          else if (e.payload.type === 'drop') {
            setOver(false)
            for (const p of e.payload.paths) {
              try {
                const r = await api<any>('/capture/file', { body: { path: p } })
                toast(r.imported ? `Imported ${r.report.inserted} conversations (${r.imported})` : `Added ${p.split(/[\\/]/).pop()} to your inbox`)
              } catch (err: any) {
                toast(`${p.split(/[\\/]/).pop()}: ${err.message}`, 'err')
              }
            }
            refreshStats()
          }
        })
        .then((f) => (un = f)),
    )
    return () => un?.()
  }, [toast, refreshStats])
  return over
}

function Shell() {
  const { route, setPalette } = useApp()
  const dropping = useFileDrop()
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        setPalette(true)
      }
    }
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [setPalette])

  // theme from the app settings (every window, including quick capture)
  useEffect(() => {
    api<any>('/settings').then((s) => applyTheme(s.theme)).catch(() => {})
  }, [])

  if (route.page === 'capture') return <CapturePage />
  return (
    <LockGate>
    <div className="h-full flex bg-black">
      <Sidebar />
      <main className="flex-1 min-w-0 relative">
        <AnimatePresence mode="wait">
          <motion.div key={route.page + ('id' in route ? String(route.id ?? '') : '')} initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.15 }} className="absolute inset-0">
            {route.page === 'brain' && <BrainPage />}
            {route.page === 'ask' && <AskPage />}
            {route.page === 'timeline' && <TimelinePage />}
            {route.page === 'projects' && <ProjectsPage />}
            {route.page === 'conversations' && <RecordsPage kind="conversation" />}
            {route.page === 'documents' && <RecordsPage kind="document,code,note,bookmark,image,voice_memo,capture" />}
            {route.page === 'ideas' && <IdeasPage />}
            {route.page === 'inbox' && <InboxPage />}
            {route.page === 'sources' && <SourcesPage />}
            {route.page === 'settings' && <SettingsPage />}
            {route.page === 'notes' && <NotesPage />}
            {route.page === 'charts' && <ChartsPage />}
            {route.page === 'resume' && <ResumePage />}
          </motion.div>
        </AnimatePresence>
      </main>
      <RecordDrawer />
      <CommandPalette />
      <Toasts />
      {dropping && (
        <div className="fixed inset-0 z-[90] grid place-items-center bg-black/80 pointer-events-none">
          <div className="rounded-[6px] border border-dashed border-ink-300 px-14 py-10 text-center text-mist-100">
            <div className="text-[17px] font-medium">Drop to add to your brain</div>
            <div className="text-mist-400 mt-1">Files go to the Inbox. ChatGPT / Claude / Gemini exports are imported as conversations.</div>
          </div>
        </div>
      )}
    </div>
    </LockGate>
  )
}

export default function App() {
  return (
    <AppProvider>
      <Shell />
    </AppProvider>
  )
}
