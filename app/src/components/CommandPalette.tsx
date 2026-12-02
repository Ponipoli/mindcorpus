import { useEffect, useRef, useState } from 'react'
import { AnimatePresence, motion } from 'framer-motion'
import { Search, MessageCircle, FolderKanban, CornerDownLeft, Zap } from 'lucide-react'
import { api, type Hit } from '../lib/api'
import { useApp, type Route } from '../lib/store'
import { fmtDate } from '../lib/format'
import { SourceBadge, Spinner } from './ui'

const VIEWS: [string, Route][] = [
  ['brain', { page: 'brain' }], ['ask', { page: 'ask' }], ['timeline', { page: 'timeline' }], ['projects', { page: 'projects' }], ['folders', { page: 'projects' }],
  ['conversations', { page: 'conversations' }], ['documents', { page: 'documents' }], ['ideas', { page: 'ideas' }], ['notes', { page: 'notes' }],
  ['charts', { page: 'charts' }], ['table', { page: 'charts', view: 'table' }], ['waves', { page: 'charts', view: 'waves' }], ['resume', { page: 'resume' }],
  ['inbox', { page: 'inbox' }], ['sources', { page: 'sources' }], ['settings', { page: 'settings' }],
]

/** Commands typed in the search field: ">view", "new note Title", "make a table of …", "@folder words", "#tag". */
function commandsFor(q: string): { label: string; route: Route }[] {
  const t = q.trim()
  const low = t.toLowerCase()
  if (low.startsWith('>')) {
    const v = low.slice(1).trim()
    return VIEWS.filter(([k]) => k.startsWith(v)).map(([k, r]) => ({ label: `Open ${k}`, route: r }))
  }
  const nn = t.match(/^new note\s+(.+)$/i)
  if (nn) return [{ label: `Create note “${nn[1]}”`, route: { page: 'notes', note: nn[1] } }]
  if (/^new note$/i.test(t)) return [{ label: 'Open notes', route: { page: 'notes' } }]
  if (/^(make|build) a (table|chart)/i.test(t)) return [{ label: 'Open the table builder', route: { page: 'charts', view: 'table' } }]
  if (/^(waves|show waves)/i.test(t)) return [{ label: 'Open waves', route: { page: 'charts', view: 'waves' } }]
  if (/^(check|résumé|resume)/i.test(t) && /r[ée]sum[ée]/i.test(t)) return [{ label: 'Open the résumé check', route: { page: 'resume' } }]
  return []
}

export function CommandPalette() {
  const { palette, setPalette, openRecord, go } = useApp()
  const [q, setQ] = useState('')
  const [res, setRes] = useState<{ hits: Hit[]; projects: { id: number; name: string }[]; ms: number } | null>(null)
  const [busy, setBusy] = useState(false)
  const [sel, setSel] = useState(0)
  const inp = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (palette) setTimeout(() => inp.current?.focus(), 30)
    else (setQ(''), setRes(null))
  }, [palette])

  const { projects } = usePalData(palette)
  const cmds = commandsFor(q)
  // "@folder rest" limits the search to one folder; "#tag" lists entries with that tag.
  const at = q.match(/^@(\S+)\s*(.*)$/)
  const folder = at ? projects.find((p) => p.name.toLowerCase().replace(/\s+/g, '') === at[1].toLowerCase() || p.name.toLowerCase().startsWith(at[1].toLowerCase())) : undefined
  const tagQ = q.match(/^#(\S+)/)?.[1]
  useEffect(() => {
    if (!q.trim() || q.trim().startsWith('>') || commandsFor(q).length) return setRes(null)
    const t = setTimeout(async () => {
      setBusy(true)
      try {
        if (tagQ) {
          const tags: any[] = await api('/tags')
          const m = tags.find((x) => x.tag.toLowerCase() === tagQ.toLowerCase()) || tags.find((x) => x.tag.toLowerCase().startsWith(tagQ.toLowerCase()))
          const tl: any[] = m ? await api('/tags/entries', { query: { tag: m.tag } }) : []
          setRes({ hits: tl.map((e: any) => ({ record_id: e.item_id, title: e.title, snippet: e.snippet, source_kind: e.source, date: e.date, project: e.folder })) as any, projects: [], ms: 0 })
        } else if (at) {
          const rest = at[2].trim()
          setRes(folder && rest ? await api('/search', { body: { q: rest, limit: 12, filters: { project_id: folder.id } } }) : { hits: [], projects: folder ? [folder] : [], ms: 0 })
        } else setRes(await api('/search', { body: { q, limit: 12 } }))
        setSel(0)
      } finally {
        setBusy(false)
      }
    }, 220)
    return () => clearTimeout(t)
  }, [q])

  const items = [
    ...cmds.map((c) => ({ type: 'cmd' as const, c })),
    ...(q.trim() && !cmds.length && !q.trim().startsWith('>') && !tagQ && !at ? [{ type: 'ask' as const }] : []),
    ...(res?.projects || []).map((p) => ({ type: 'project' as const, p })),
    ...(res?.hits || []).map((h) => ({ type: 'hit' as const, h })),
  ]
  const run = (i: number) => {
    const it = items[i]
    if (!it) return
    setPalette(false)
    if (it.type === 'cmd') return go(it.c.route)
    if (it.type === 'ask') go({ page: 'ask', q })
    else if (it.type === 'project') go({ page: 'projects', id: it.p.id })
    else openRecord(it.h.record_id)
    if (it.type === 'ask') sessionStorage.setItem('mc-ask', q)
  }

  return (
    <AnimatePresence>
      {palette && (
        <motion.div className="fixed inset-0 z-[70] bg-black/70 flex justify-center pt-[12vh]" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} onMouseDown={() => setPalette(false)}>
          <motion.div initial={{ y: -8, scale: 0.98 }} animate={{ y: 0, scale: 1 }} className="glass w-[720px] max-h-[70vh] rounded-[8px] overflow-hidden flex flex-col" onMouseDown={(e) => e.stopPropagation()}>
            <div className="flex items-center gap-3 px-4 h-13 border-b hairline">
              <Search size={17} className="text-teal-glow" />
              <input
                ref={inp}
                value={q}
                onChange={(e) => setQ(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Escape') setPalette(false)
                  if (e.key === 'ArrowDown') (e.preventDefault(), setSel((s) => Math.min(s + 1, items.length - 1)))
                  if (e.key === 'ArrowUp') (e.preventDefault(), setSel((s) => Math.max(s - 1, 0)))
                  if (e.key === 'Enter') run(sel)
                }}
                placeholder="Search everything you've thought, written and discussed…"
                className="flex-1 bg-transparent outline-none text-[15px] text-mist-100 placeholder:text-mist-400"
              />
              {busy && <Spinner />}
              {res && !busy && <span className="text-[11px] text-mist-400">{res.ms} ms</span>}
            </div>
            <div className="overflow-y-auto p-2">
              {items.map((it, i) => (
                <div key={i} onMouseEnter={() => setSel(i)} onClick={() => run(i)}
                  className={`rounded-[5px] px-3 py-2.5 cursor-pointer ${sel === i ? 'bg-white/[0.06]' : ''}`}>
                  {it.type === 'cmd' && (
                    <div className="flex items-center gap-2.5 text-mist-100"><Zap size={15} className="text-violet-glow" /> {it.c.label}<CornerDownLeft size={13} className="ml-auto text-mist-400" /></div>
                  )}
                  {it.type === 'ask' && (
                    <div className="flex items-center gap-2.5 text-mist-100">
                      <MessageCircle size={15} className="text-violet-glow" /> Ask your brain: <span className="text-mist-300 truncate">“{q}”</span>
                      <CornerDownLeft size={13} className="ml-auto text-mist-400" />
                    </div>
                  )}
                  {it.type === 'project' && (
                    <div className="flex items-center gap-2.5 text-mist-100"><FolderKanban size={15} className="text-teal-glow" /> Project · {it.p.name}</div>
                  )}
                  {it.type === 'hit' && (
                    <div>
                      <div className="flex items-center gap-2">
                        <span className="text-mist-100 font-medium truncate">{it.h.title}</span>
                        <SourceBadge kind={it.h.source_kind} />
                        {it.h.project && <span className="text-[11px] text-mist-400">· {it.h.project}</span>}
                        <span className="ml-auto text-[11px] text-mist-400 shrink-0">{fmtDate(it.h.date)}</span>
                      </div>
                      <div className="mt-1 text-[12.5px] text-mist-400 line-clamp-2">{it.h.snippet}</div>
                    </div>
                  )}
                </div>
              ))}
              {q && res && res.hits.length === 0 && <div className="px-3 py-6 text-center text-mist-400">No matches in your archive.</div>}
              {!q && <div className="px-3 py-6 text-center text-mist-400">Type to search. Also: <b>@folder</b> words · <b>#tag</b> · <b>&gt;view</b> (e.g. &gt;notes) · <b>new note</b> Title · <b>make a table</b></div>}
            </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  )
}

function usePalData(open: boolean) {
  const [projects, setProjects] = useState<{ id: number; name: string }[]>([])
  useEffect(() => {
    if (open) api<any>('/projects').then((p) => setProjects((Array.isArray(p) ? p : p.projects || []).map((x: any) => ({ id: x.id, name: x.name })))).catch(() => {})
  }, [open])
  return { projects }
}
