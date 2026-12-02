import { useState } from 'react'
import { Search } from 'lucide-react'
import { useApp, useApi } from '../lib/store'
import { fmtDate, KIND_COLOR, KIND_LABEL } from '../lib/format'
import { Badge, Empty, Input, PageHeader, Skeleton, SourceBadge } from '../components/ui'

const BUCKETS = ['day', 'week', 'month', 'year'] as const

function label(key: string, b: string) {
  if (b === 'month') {
    const [y, m] = key.split('-').map(Number)
    return new Date(y, m - 1, 1).toLocaleDateString(undefined, { month: 'long', year: 'numeric' })
  }
  if (b === 'day') return new Date(key + 'T00:00:00').toLocaleDateString(undefined, { weekday: 'short', month: 'long', day: 'numeric', year: 'numeric' })
  if (b === 'week') return `Week ${key.split('-W')[1]}, ${key.split('-')[0]}`
  return key
}

export function TimelinePage() {
  const { openRecord, go } = useApp()
  const [bucket, setBucket] = useState<(typeof BUCKETS)[number]>('month')
  const [q, setQ] = useState('')
  const [qq, setQq] = useState('')
  const tl = useApi<any[]>('/timeline', { bucket, q: qq })
  const max = Math.max(1, ...(tl.data || []).map((b) => b.count))
  return (
    <div className="absolute inset-0 flex flex-col">
      <PageHeader title="Timeline" subtitle="How your thinking evolved — what you discussed, built and decided, period by period."
        right={<>
          <div className="relative">
            <Search size={13} className="absolute left-2.5 top-2.5 text-mist-400" />
            <Input value={q} onChange={(e) => setQ(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && setQq(q)} placeholder="Filter by keyword…" className="pl-8 w-56" />
          </div>
          <div className="flex rounded-[5px] border border-white/10 overflow-hidden">
            {BUCKETS.map((b) => (
              <button key={b} onClick={() => setBucket(b)} className={`px-3 h-8.5 text-[12.5px] capitalize ${bucket === b ? 'bg-teal-glow/15 text-teal-glow' : 'text-mist-300 hover:bg-white/5'}`}>{b}</button>
            ))}
          </div>
        </>} />
      {/* density strip */}
      {tl.data && tl.data.length > 0 && (
        <div className="px-8 pb-3">
          <div className="flex items-end gap-[2px] h-12 rounded-[5px] bg-ink-900/60 px-2 py-1.5 overflow-hidden">
            {[...tl.data].reverse().map((b) => (
              <a key={b.key} href={`#tl-${b.key}`} title={`${label(b.key, bucket)}: ${b.count}`} className="flex-1 min-w-[2px] bg-ink-300 hover:bg-white" style={{ height: `${Math.max(6, (100 * b.count) / max)}%` }} />
            ))}
          </div>
        </div>
      )}
      <div className="flex-1 overflow-y-auto px-8 pb-10">
        {tl.loading && !tl.data && <div className="space-y-3">{[0, 1, 2].map((i) => <Skeleton key={i} className="h-28" />)}</div>}
        {tl.data?.length === 0 && <Empty title="Nothing on the timeline yet">Items appear here once sources are indexed. Items without a known date are not placed on the timeline.</Empty>}
        <div className="relative border-l border-white/[0.08] ml-2">
          {tl.data?.map((b) => (
            <div key={b.key} id={`tl-${b.key}`} className="relative pl-7 pb-8">
              <span className="absolute -left-[5px] top-1.5 h-2.5 w-2.5 rounded-full bg-white" />
              <div className="flex items-baseline gap-3 flex-wrap">
                <h3 className="text-[15px] font-semibold text-mist-100">{label(b.key, bucket)}</h3>
                <span className="text-mist-400 text-[12px]">{b.count} items</span>
                {b.projects.map(([p, n]: [string, number]) => <Badge key={p} color="#a78bfa">{p} · {n}</Badge>)}
              </div>
              {b.memories.length > 0 && (
                <div className="mt-2.5 space-y-1">
                  {b.memories.slice(0, 6).map((m: any) => (
                    <div key={m.id} onClick={() => openRecord(m.record_id)} className="flex items-start gap-2 cursor-pointer hover:bg-white/[0.03] rounded-md px-1.5 py-1">
                      <Badge color={KIND_COLOR[m.kind]}>{KIND_LABEL[m.kind]}</Badge>
                      <span className="text-mist-200 text-[12.5px]">{m.text}</span>
                      {m.origin === 'ai_inferred' && <span className="text-[10.5px] text-violet-glow/70 shrink-0">AI-inferred</span>}
                    </div>
                  ))}
                </div>
              )}
              <div className="mt-2.5 grid grid-cols-1 xl:grid-cols-2 gap-2">
                {b.items.slice(0, 12).map((it: any) => (
                  <div key={it.id} onClick={() => openRecord(it.id)} className="rounded-[5px] border border-white/[0.06] bg-ink-850/50 px-3 py-2 cursor-pointer hover:border-teal-glow/25">
                    <div className="flex items-center gap-2">
                      <span className="text-mist-100 truncate text-[12.5px] font-medium">{it.title}</span>
                      <span className="ml-auto text-[10.5px] text-mist-400 shrink-0">{fmtDate(it.date)}</span>
                    </div>
                    <div className="flex items-center gap-1.5 mt-1">
                      <SourceBadge kind={it.source_kind} />
                      {it.project && <button onClick={(e) => (e.stopPropagation(), go({ page: 'projects', id: it.project_id }))} className="text-[11px] text-mist-400 hover:text-teal-glow">{it.project}</button>}
                    </div>
                    {it.summary && <div className="mt-1 text-[11.5px] text-mist-400 line-clamp-2">{it.summary}</div>}
                  </div>
                ))}
              </div>
              {b.items.length > 12 && <div className="mt-1.5 text-[11.5px] text-mist-400">+ {b.count - 12} more in this period</div>}
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}
