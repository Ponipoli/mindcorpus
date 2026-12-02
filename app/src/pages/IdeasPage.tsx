import { useState } from 'react'
import type { Memory } from '../lib/api'
import { api } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { fmtDate, KIND_COLOR, KIND_LABEL } from '../lib/format'
import { Badge, Empty, Input, OriginBadge, PageHeader, Select, Skeleton, SourceBadge } from '../components/ui'

const TABS = [
  { k: 'idea', label: 'Ideas' },
  { k: 'decision', label: 'Decisions' },
  { k: 'plan,goal', label: 'Plans & goals' },
  { k: 'task', label: 'Tasks' },
  { k: 'question', label: 'Open questions' },
  { k: 'preference,fact', label: 'Preferences & facts' },
]

export function IdeasPage() {
  const { route, go, openRecord, toast } = useApp()
  const kind = (route.page === 'ideas' && route.kind) || 'idea'
  const [origin, setOrigin] = useState('')
  const [status, setStatus] = useState('')
  const [q, setQ] = useState('')
  const mem = useApi<Memory[]>('/memories', { kind, origin, status, q })
  const setMemStatus = async (m: Memory, s: string) => {
    await api(`/memories/${m.id}`, { method: 'PATCH', body: { status: s } })
    toast(`Marked as ${s}`)
    mem.reload()
  }
  return (
    <div className="absolute inset-0 flex flex-col">
      <PageHeader title="Ideas & decisions" subtitle={<>Extracted from your conversations and documents. Each item links to its evidence. <span className="text-teal-glow">“you said”</span> means a verbatim quote of yours was found; <span className="text-violet-glow">AI-inferred</span> items are interpretations.</>} />
      <div className="px-8 flex items-center gap-1 border-b hairline">
        {TABS.map((t) => (
          <button key={t.k} onClick={() => go({ page: 'ideas', kind: t.k })} className={`px-3 h-9 text-[13px] border-b-2 -mb-px ${kind === t.k ? 'border-teal-glow text-mist-100' : 'border-transparent text-mist-400 hover:text-mist-200'}`}>{t.label}</button>
        ))}
        <div className="ml-auto flex gap-2 pb-1.5">
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filter…" className="w-44 h-8" />
          <Select value={origin} onChange={(e) => setOrigin(e.target.value)}><option value="">Any origin</option><option value="user_stated">You said</option><option value="ai_inferred">AI-inferred</option></Select>
          <Select value={status} onChange={(e) => setStatus(e.target.value)}><option value="">Any status</option><option value="active">Active</option><option value="done">Done</option><option value="abandoned">Abandoned</option><option value="outdated">Outdated</option></Select>
        </div>
      </div>
      <div className="flex-1 overflow-y-auto px-8 py-4">
        {mem.loading && !mem.data && <div className="space-y-2">{[0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-16" />)}</div>}
        {mem.data?.length === 0 && <Empty title="Nothing extracted yet">The memory engine reads new items in the background with your local model. Progress is shown in the sidebar.</Empty>}
        <div className="space-y-2">
          {mem.data?.map((m) => (
            <div key={m.id} className="group rounded-[6px] border border-white/[0.06] bg-ink-850/50 px-4 py-3 hover:border-white/15">
              <div className="flex items-start gap-3">
                <span className="mt-1.5 h-2 w-2 rounded-full shrink-0" style={{ background: KIND_COLOR[m.kind], boxShadow: `0 0 8px ${KIND_COLOR[m.kind]}` }} />
                <div className="flex-1 min-w-0">
                  <div className={`text-[14px] text-mist-100 ${m.status !== 'active' ? 'opacity-60' : ''}`}>{m.text}</div>
                  {m.evidence && <div className="mt-1 text-[12px] text-mist-400 italic border-l-2 border-white/10 pl-2">“{m.evidence}”</div>}
                  <div className="mt-2 flex items-center gap-2 flex-wrap text-[11.5px] text-mist-400">
                    <Badge color={KIND_COLOR[m.kind]}>{KIND_LABEL[m.kind]}</Badge>
                    <OriginBadge origin={m.origin} role={m.evidence_role} />
                    {m.status !== 'active' && <Badge>{m.status}</Badge>}
                    {m.source_kind && <SourceBadge kind={m.source_kind} />}
                    <button onClick={() => openRecord(m.record_id!)} className="hover:text-teal-glow truncate max-w-[300px]">{m.record_title}</button>
                    {m.project && <button onClick={() => go({ page: 'projects', id: m.project_id! })} className="hover:text-teal-glow">· {m.project}</button>}
                    <span>· {fmtDate(m.ts)}</span>
                  </div>
                </div>
                <div className="opacity-0 group-hover:opacity-100 transition flex gap-1">
                  {m.status !== 'done' && <button onClick={() => setMemStatus(m, 'done')} className="text-[11px] text-mist-400 hover:text-teal-glow px-1.5">done</button>}
                  {m.status !== 'abandoned' && <button onClick={() => setMemStatus(m, 'abandoned')} className="text-[11px] text-mist-400 hover:text-amber-300 px-1.5">abandoned</button>}
                  {m.status !== 'outdated' && <button onClick={() => setMemStatus(m, 'outdated')} className="text-[11px] text-mist-400 hover:text-rose-300 px-1.5">outdated</button>}
                  {m.status !== 'active' && <button onClick={() => setMemStatus(m, 'active')} className="text-[11px] text-mist-400 hover:text-mist-100 px-1.5">reopen</button>}
                </div>
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}
