import { useCallback, useEffect, useMemo, useState } from 'react'
import { Brain3D, PALETTES, resetBrainCamera, type BrainOptions, type GraphData, type Group, type Palette } from '../components/Brain3D'
import { api } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { fmtDate, num, source } from '../lib/format'
import { Button, Empty, Select, Spinner, Toggle } from '../components/ui'
import { BrainChat } from '../components/BrainChat'
import { ChevronDown, MessageCircle, Pause, Play, RotateCcw, Search, Settings2, X } from 'lucide-react'

type Mode = 'brain' | 'clusters' | 'project' | 'timeline' | 'topics' | 'relationships' | 'recent'
const MODES: { id: Mode; label: string; hint: string; turning: boolean }[] = [
  { id: 'brain', label: 'Entire brain', turning: true, hint: 'Each fibre is one conversation or document: it starts in its project’s region of the cortex and runs down the spine to when it happened. The oldest material spreads into the roots.' },
  { id: 'clusters', label: 'Clusters', turning: false, hint: 'One sphere per group. Every point is a passage.' },
  { id: 'project', label: 'Project', turning: true, hint: 'One project, clustered by topic.' },
  { id: 'timeline', label: 'Timeline', turning: false, hint: 'Left to right is time. Each row is a project.' },
  { id: 'topics', label: 'Topics', turning: true, hint: 'Regions of the cortex are topics instead of projects.' },
  { id: 'relationships', label: 'Relationships', turning: false, hint: 'Only items linked to others by meaning. Hover a point to see its links.' },
  { id: 'recent', label: 'Recent', turning: true, hint: 'Captured or changed in the last 30 days.' },
]

const DEFAULTS: BrainOptions = { glow: true, layout: 'brain', groupBy: 'project', colorBy: 'group', palette: 'forest', form: 0, newestTop: true, showLinks: false, showLabels: true, turning: true, speed: 1, pointSize: 1, linkOpacity: 0.08, lowPower: true }

function loadPrefs(): Partial<BrainOptions> & { turningByMode?: Record<string, boolean> } {
  try {
    return JSON.parse(localStorage.getItem('mc-brain') || '{}')
  } catch {
    return {}
  }
}

export function BrainPage() {
  const { openRecord, stats, go, route } = useApp()
  const saved = useMemo(loadPrefs, [])
  const routeMode = route.page === 'brain' && route.mode && MODES.some((m) => m.id === route.mode) ? (route.mode as Mode) : 'brain'
  const [chat, setChat] = useState(route.page === 'brain' && route.mode === 'chat')
  const [chatIds, setChatIds] = useState<Set<number> | null>(null)
  const [chatHover, setChatHover] = useState<number | null>(null)
  const onChatSources = useCallback((ids: number[] | null) => setChatIds(ids && ids.length ? new Set(ids) : null), [])
  const onChatFocus = useCallback((id: number) => {
    setChatHover(id)
    window.setTimeout(() => setChatHover((h) => (h === id ? null : h)), 1800)
  }, [])
  const [mode, setModeState] = useState<Mode>(routeMode)
  const setMode = (m: Mode) => (setModeState(m), go({ page: 'brain', mode: m }))
  const [projectId, setProjectId] = useState<number | null>(null)
  const [panel, setPanel] = useState(true)
  const [turningByMode, setTurningByMode] = useState<Record<string, boolean>>(saved.turningByMode || {})
  const [opts, setOpts] = useState<BrainOptions>({ ...DEFAULTS, palette: saved.palette || DEFAULTS.palette, pointSize: saved.pointSize || 1, speed: saved.speed || 1, newestTop: saved.newestTop ?? true, glow: saved.glow ?? true })
  const [hover, setHover] = useState<any>(null)
  const [groups, setGroups] = useState<Group[]>([])
  const [focus, setFocus] = useState<string | null>(null)
  const [q, setQ] = useState('')
  const [highlight, setHighlight] = useState<Set<number> | null>(null)
  const [searching, setSearching] = useState(false)
  const [gpu, setGpu] = useState('')
  const projects = useApi<any[]>('/projects')
  const settings = useApi<any>('/settings')

  const query = useMemo(() => ({ mode: mode === 'recent' ? 'recent' : 'brain', project_id: mode === 'project' ? projectId : undefined, days: 30 }), [mode, projectId])
  const graph = useApi<GraphData>(mode === 'project' && !projectId ? null : '/graph', query)

  const turningFor = (m: Mode) => turningByMode[m] ?? MODES.find((x) => x.id === m)!.turning
  useEffect(() => {
    setOpts((o) => ({
      ...o,
      layout: mode === 'timeline' ? 'timeline' : 'brain',
      form: mode === 'timeline' || mode === 'clusters' ? 1 : 0,
      groupBy: mode === 'topics' || mode === 'project' ? 'topic' : 'project',
      showLinks: mode === 'relationships',
      linkOpacity: mode === 'relationships' ? 0.3 : 0.08,
      turning: turningFor(mode),
    }))
    setFocus(null)
    if (mode === 'project' && !projectId && projects.data?.length) setProjectId(projects.data[0].id)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, projects.data, projectId])

  useEffect(() => {
    if (settings.data) setOpts((o) => ({ ...o, lowPower: settings.data.power_mode !== 'balanced' }))
  }, [settings.data])

  // remember look and per-mode turning
  useEffect(() => {
    localStorage.setItem('mc-brain', JSON.stringify({ palette: opts.palette, pointSize: opts.pointSize, speed: opts.speed, newestTop: opts.newestTop, glow: opts.glow, turningByMode }))
  }, [opts.palette, opts.pointSize, opts.speed, opts.newestTop, opts.glow, turningByMode])

  const setTurning = (v: boolean) => {
    setOpts((o) => ({ ...o, turning: v }))
    setTurningByMode((t) => ({ ...t, [mode]: v }))
  }
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.code === 'Space' && !(e.target instanceof HTMLInputElement) && !(e.target instanceof HTMLTextAreaElement)) {
        e.preventDefault()
        setTurning(!opts.turning)
      }
    }
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  })

  const data = useMemo(() => {
    if (!graph.data) return null
    if (mode !== 'relationships') return graph.data
    const linked = new Set<number>()
    for (const [a, b] of graph.data.links) (linked.add(a), linked.add(b))
    return { ...graph.data, records: graph.data.records.filter((r) => linked.has(r[0])) }
  }, [graph.data, mode])

  useEffect(() => {
    if (!q.trim()) return setHighlight(null)
    const t = setTimeout(async () => {
      setSearching(true)
      try {
        const r = await api<any>('/search', { body: { q, limit: 120 } })
        setHighlight(new Set(r.hits.map((h: any) => h.record_id)))
      } finally {
        setSearching(false)
      }
    }, 300)
    return () => clearTimeout(t)
  }, [q])

  const lit = useMemo(() => highlight ?? (chatHover != null ? new Set([chatHover]) : chatIds), [highlight, chatHover, chatIds])
  const onHover = useCallback((h: any) => setHover(h), [])
  const onClick = useCallback((id: number) => openRecord(id), [openRecord])
  const onGroups = useCallback((g: Group[]) => setGroups(g), [])
  const set = <K extends keyof BrainOptions>(k: K, v: BrainOptions[K]) => setOpts((o) => ({ ...o, [k]: v }))
  const passages = useMemo(() => data?.records.reduce((s, r) => s + Math.max(1, Math.min(400, r[7] || 1)), 0) ?? 0, [data])

  const restore = () => {
    setOpts((o) => ({ ...o, palette: DEFAULTS.palette, pointSize: 1, speed: 1, newestTop: true, glow: true, showLabels: true, colorBy: 'group',
      groupBy: mode === 'topics' || mode === 'project' ? 'topic' : 'project', form: mode === 'timeline' || mode === 'clusters' ? 1 : 0, showLinks: mode === 'relationships' }))
    setFocus(null)
  }
  const empty = stats && stats.records === 0
  return (
    <div className="absolute inset-0 overflow-hidden bg-black force-dark">
      {data && data.records.length > 0 && (
        <Brain3D data={data} opts={opts} highlight={lit} focusGroup={focus} onHover={onHover} onClick={onClick} onGroups={onGroups} onRenderer={setGpu} />
      )}
      {graph.loading && !graph.data && <div className="absolute inset-0 grid place-items-center"><Spinner className="h-5 w-5" /></div>}
      {empty && (
        <div className="absolute inset-0 grid place-items-center">
          <Empty title="Nothing here yet" action={<Button variant="primary" onClick={() => go({ page: 'sources' })}>Connect sources</Button>}>
            Connect your AI conversations and folders. Every passage becomes a point, grouped by project and linked by meaning.
          </Empty>
        </div>
      )}

      {/* top bar: one segmented view switcher (never wraps into the search box), search, chat, view settings */}
      <div className="absolute left-5 top-4 right-5 flex items-start gap-3 pointer-events-none">
        <div className="pointer-events-auto min-w-0 flex-1">
          <div className="inline-flex max-w-full overflow-x-auto no-scrollbar rounded-[8px] border border-ink-700 bg-black/80 backdrop-blur p-[3px] gap-[2px]">
            {MODES.map((m) => (
              <button key={m.id} onClick={() => setMode(m.id)}
                className={`shrink-0 h-[26px] px-2.5 rounded-[6px] text-[12.5px] whitespace-nowrap transition-colors ${mode === m.id ? 'bg-ink-700 text-white' : 'text-mist-400 hover:text-mist-100'}`}>
                {m.label}
              </button>
            ))}
          </div>
          <div className="text-mist-500 text-[12px] mt-2 leading-relaxed max-w-[440px]">{MODES.find((m) => m.id === mode)?.hint}</div>
          {mode === 'project' && (
            <Select value={projectId ?? ''} onChange={(e) => setProjectId(Number(e.target.value))} className="mt-2">
              {projects.data?.map((p) => <option key={p.id} value={p.id}>{p.name} ({p.count})</option>)}
            </Select>
          )}
        </div>
        <div className="pointer-events-auto shrink-0 flex items-center gap-2 border border-ink-700 bg-black/80 backdrop-blur rounded-[8px] px-2.5 h-8 w-[260px] focus-within:border-ink-400">
          <Search size={14} className="text-mist-500 shrink-0" />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Light up anything…" className="flex-1 min-w-0 bg-transparent outline-none text-[12.5px] text-white placeholder:text-mist-500" />
          {searching ? <Spinner /> : highlight ? <span className="text-[11px] text-mist-300 tabular-nums">{highlight.size} lit</span> : null}
          {q && <button onClick={() => setQ('')} className="text-mist-400 hover:text-white" title="Clear"><X size={13} /></button>}
        </div>
        <IconBtn on={chat} onClick={() => setChat(!chat)} title="Chat with your brain"><MessageCircle size={15} /><span>Chat</span></IconBtn>
        <IconBtn on={panel && !chat} onClick={() => (chat ? (setChat(false), setPanel(true)) : setPanel(!panel))} title="View settings"><Settings2 size={15} /></IconBtn>
      </div>

      {/* view panel */}
      {chat && <BrainChat onClose={() => setChat(false)} onSources={onChatSources} onFocus={onChatFocus} />}

      {panel && !chat && (
        <div className="absolute right-5 top-[60px] w-[256px] bg-black/85 backdrop-blur border border-ink-700 rounded-[10px] text-[12px] max-h-[calc(100%-120px)] overflow-y-auto shadow-[0_8px_40px_rgba(0,0,0,0.5)]">
          <div className="flex items-center gap-1 px-3.5 h-10 border-b border-ink-800 sticky top-0 bg-black/90 backdrop-blur z-10">
            <span className="text-[12.5px] font-medium text-white flex-1">View</span>
            <button onClick={restore} title="Restore defaults" className="h-6 w-6 grid place-items-center rounded-[5px] text-mist-400 hover:text-white hover:bg-ink-800"><RotateCcw size={13} /></button>
            <button onClick={() => setPanel(false)} title="Close" className="h-6 w-6 grid place-items-center rounded-[5px] text-mist-400 hover:text-white hover:bg-ink-800"><X size={14} /></button>
          </div>
          <Fold id="shape" title="Shape">
            <div className="flex items-center gap-2 py-1 text-mist-400">
              <span className={opts.form < 0.5 ? 'text-white' : ''}>Anatomy</span>
              <input type="range" min={0} max={1} step={0.01} value={opts.form} onChange={(e) => set('form', Number(e.target.value))} className="flex-1 min-w-0 accent-white" />
              <span className={opts.form >= 0.5 ? 'text-white' : ''}>{opts.layout === 'timeline' ? 'Time' : 'Layout'}</span>
            </div>
            <Row label="Spine order">
              <Select value={opts.newestTop ? 'new' : 'old'} onChange={(e) => set('newestTop', e.target.value === 'new')}>
                <option value="new">Newest at top</option><option value="old">Oldest at top</option>
              </Select>
            </Row>
          </Fold>
          <Fold id="groups" title="Groups and colours">
            <Row label="Group by">
              <Select value={opts.groupBy} onChange={(e) => set('groupBy', e.target.value as any)}>
                <option value="project">Project</option><option value="topic">Topic</option><option value="source">Source</option><option value="month">Month</option>
              </Select>
            </Row>
            <Row label="Colour by">
              <Select value={opts.colorBy} onChange={(e) => set('colorBy', e.target.value as any)}>
                <option value="group">Group</option><option value="source">Source</option><option value="age">Age</option>
              </Select>
            </Row>
            <div className="grid grid-cols-3 gap-1.5 pt-1.5 pb-1">
              {(Object.keys(PALETTES) as Palette[]).map((p) => (
                <button key={p} onClick={() => set('palette', p)} title={p}
                  className={`h-6 rounded-[4px] border flex overflow-hidden ${opts.palette === p ? 'border-white' : 'border-ink-600 hover:border-ink-300'}`}>
                  {PALETTES[p].slice(0, 5).map((c) => <span key={c} className="flex-1" style={{ background: c }} />)}
                </button>
              ))}
            </div>
          </Fold>
          <Fold id="display" title="Display">
            <Toggle on={opts.glow} onChange={(v) => set('glow', v)} label="Group glow" />
            <Toggle on={opts.showLabels} onChange={(v) => set('showLabels', v)} label="Labels" />
            <Toggle on={opts.showLinks} onChange={(v) => set('showLinks', v)} label={`Links (${data?.links.length ?? 0})`} />
            <Row label="Point size"><input type="range" min={0.5} max={2.5} step={0.1} value={opts.pointSize} onChange={(e) => set('pointSize', Number(e.target.value))} className="w-24 accent-white" /></Row>
          </Fold>
          <Fold id="motion" title="Motion">
            <Toggle on={opts.turning} onChange={setTurning} label="Turning" />
            <Row label="Speed"><input type="range" min={0.1} max={3} step={0.1} value={opts.speed} onChange={(e) => set('speed', Number(e.target.value))} className="w-24 accent-white" /></Row>
          </Fold>
          <div className="px-3.5 pt-3 text-[11px] text-mist-500 leading-snug">Scroll to zoom toward the mouse: the spot you zoom into becomes the centre. Drag to turn, right-drag to move.</div>
          <div className="px-3.5 pb-3 pt-2 flex gap-2">
            <Button size="sm" variant="outline" onClick={() => (setFocus(null), setQ(''), resetBrainCamera())}>Reset camera</Button>
            <Button size="sm" variant="ghost" onClick={() => graph.reload()}>Refresh</Button>
          </div>
          {gpu && <div className="px-3.5 pb-3 text-[10.5px] text-mist-500 leading-snug" title="The graphics adapter drawing this view">GPU: {gpu.replace(/^ANGLE \((.*)\)$/, '$1').split(',').slice(0, 2).join(',')}</div>}
        </div>
      )}

      {/* turning switch, always visible */}
      <button onClick={() => setTurning(!opts.turning)} title="Space" className="absolute right-5 bottom-5 h-8 px-3 inline-flex items-center gap-1.5 border border-ink-700 bg-black/80 backdrop-blur rounded-[8px] text-[12px] text-mist-300 hover:text-white">
        {opts.turning ? <Pause size={13} /> : <Play size={13} />}{opts.turning ? 'Stop turning' : 'Turn'}
      </button>

      {/* legend */}
      {groups.length > 0 && mode !== 'timeline' && (
        <div className="absolute left-5 bottom-5 w-[270px] text-[12px] max-h-[38%] overflow-y-auto bg-black/80 backdrop-blur border border-ink-700 rounded-[10px] px-3 pb-2">
          <div className="flex items-baseline justify-between gap-3 text-[10.5px] text-mist-500 py-2 mb-0.5 sticky top-0 bg-black/90 border-b border-ink-800">
            <span className="uppercase tracking-[0.12em] font-medium text-mist-400">{opts.groupBy === 'project' ? 'Projects' : opts.groupBy === 'topic' ? 'Topics' : opts.groupBy === 'source' ? 'Sources' : 'Months'}</span>
            <span className="tabular-nums">{num(data?.records.length || 0)} items · {num(passages)} passages</span>
          </div>
          {groups.slice(0, 40).map((g) => (
            <button key={g.key} onClick={() => setFocus(focus === g.key ? null : g.key)}
              className={`w-full flex items-center gap-2 py-[3px] px-1 -mx-1 rounded-[4px] text-left hover:bg-ink-800/60 ${focus === g.key ? 'bg-ink-800' : ''} ${focus && focus !== g.key ? 'opacity-40' : ''}`}>
              <span className="h-2 w-2 rounded-full shrink-0" style={{ background: g.color, boxShadow: `0 0 6px ${g.color}` }} />
              <span className="truncate text-mist-200 hover:text-white">{g.label}</span>
              {g.kind === 'project' && g.id && focus === g.key && <span onClick={(e) => (e.stopPropagation(), go({ page: 'projects', id: g.id }))} className="text-[10.5px] text-mist-400 underline underline-offset-2 hover:text-white">open</span>}
              <span className="ml-auto tabular-nums text-mist-500">{g.count}</span>
            </button>
          ))}
        </div>
      )}

      {hover && (
        <div className="absolute pointer-events-none bg-black/90 backdrop-blur border border-ink-600 rounded-[8px] px-3 py-2 max-w-[320px] z-10 shadow-[0_6px_30px_rgba(0,0,0,0.6)]" style={{ left: hover.x + 14, top: hover.y + 12 }}>
          <div className="text-white text-[12.5px] leading-snug">{hover.title}</div>
          <div className="text-[11px] text-mist-400 mt-0.5 flex gap-1.5 items-center">
            <span className="h-1.5 w-1.5 rounded-full" style={{ background: source(hover.source).color }} />
            {source(hover.source).label} · {fmtDate(hover.date)} · {hover.group} · {hover.passages} passages
          </div>
        </div>
      )}
    </div>
  )
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between py-1 gap-2">
      <span className="text-mist-300">{label}</span>
      {children}
    </div>
  )
}

function IconBtn({ on, onClick, title, children }: { on: boolean; onClick: () => void; title: string; children: React.ReactNode }) {
  return (
    <button onClick={onClick} title={title}
      className={`pointer-events-auto shrink-0 h-8 min-w-8 px-2 inline-flex items-center justify-center gap-1.5 border rounded-[8px] text-[12px] backdrop-blur ${on ? 'border-ink-400 bg-ink-800 text-white' : 'border-ink-700 bg-black/80 text-mist-300 hover:text-white'}`}>
      {children}
    </button>
  )
}

/** Folding panel section (Obsidian graph settings style); open state remembered. */
function Fold({ id, title, children }: { id: string; title: string; children: React.ReactNode }) {
  const [open, setOpen] = useState(() => localStorage.getItem('mc-brain-fold-' + id) !== '0')
  const flip = () => (localStorage.setItem('mc-brain-fold-' + id, open ? '0' : '1'), setOpen(!open))
  return (
    <div className="border-b border-ink-800">
      <button onClick={flip} className="w-full flex items-center gap-1.5 px-3.5 h-9 text-[11.5px] font-medium text-mist-300 hover:text-white">
        <ChevronDown size={13} className={`transition-transform ${open ? '' : '-rotate-90'}`} />{title}
      </button>
      {open && <div className="px-3.5 pb-3">{children}</div>}
    </div>
  )
}
