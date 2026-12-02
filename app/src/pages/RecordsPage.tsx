import { useEffect, useState } from 'react'
import { Search } from 'lucide-react'
import { api, type Hit, type RecordRow } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { fmtDate, num, SOURCES } from '../lib/format'
import { Badge, Button, Empty, Input, PageHeader, Select, Skeleton, SourceBadge, Spinner, KindIcon } from '../components/ui'

const PAGE = 60

export function RecordsPage({ kind }: { kind: string }) {
  const { openRecord, go } = useApp()
  const isConv = kind === 'conversation'
  const [q, setQ] = useState('')
  const [semantic, setSemantic] = useState<{ hits: Hit[]; ms: number; semanticHits: number; keywordHits: number } | null>(null)
  const [searching, setSearching] = useState(false)
  const [src, setSrc] = useState('')
  const [proj, setProj] = useState('')
  const [sort, setSort] = useState('recent')
  const [page, setPage] = useState(0)
  const [range, setRange] = useState('')
  const projects = useApi<any[]>('/projects')
  const from = range ? Date.now() - Number(range) * 86400000 : undefined
  const list = useApi<{ total: number; items: RecordRow[] }>('/records', { kind, source: src, project_id: proj === 'none' ? undefined : proj, unassigned: proj === 'none' ? true : undefined, sort, limit: PAGE, offset: page * PAGE, from })

  useEffect(() => {
    setPage(0)
  }, [src, proj, sort, range])
  useEffect(() => {
    if (!q.trim()) return setSemantic(null)
    const t = setTimeout(async () => {
      setSearching(true)
      try {
        setSemantic(await api('/search', { body: { q, limit: 80, filters: { kinds: kind.split(','), sources: src ? [src] : [], project_id: proj && proj !== 'none' ? Number(proj) : undefined, from } } }))
      } finally {
        setSearching(false)
      }
    }, 280)
    return () => clearTimeout(t)
  }, [q, kind, src, proj, from])

  return (
    <div className="absolute inset-0 flex flex-col">
      <PageHeader title={isConv ? 'Conversations' : 'Documents'}
        subtitle={isConv ? 'Every AI conversation and coding session, with the original kept verbatim.' : 'Files, notes, bookmarks and captures from your indexed folders.'}
        right={list.data && <span className="text-mist-400">{num(list.data.total)} items</span>} />
      <div className="px-8 pb-3 flex items-center gap-2 flex-wrap">
        <div className="relative">
          <Search size={13} className="absolute left-2.5 top-2.5 text-mist-400" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search by meaning or keyword…" className="pl-8 w-80" />
        </div>
        {searching && <Spinner />}
        <Select value={src} onChange={(e) => setSrc(e.target.value)}>
          <option value="">All sources</option>
          {Object.entries(SOURCES).map(([k, v]) => <option key={k} value={k}>{v.label}</option>)}
        </Select>
        <Select value={proj} onChange={(e) => setProj(e.target.value)}>
          <option value="">All projects</option>
          <option value="none">Not in a project</option>
          {projects.data?.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
        </Select>
        <Select value={range} onChange={(e) => setRange(e.target.value)}>
          <option value="">Any time</option><option value="7">Last 7 days</option><option value="30">Last 30 days</option><option value="90">Last 3 months</option><option value="365">Last year</option>
        </Select>
        {!semantic && (
          <Select value={sort} onChange={(e) => setSort(e.target.value)}>
            <option value="recent">Most recent</option><option value="oldest">Oldest</option><option value="indexed">Recently indexed</option><option value="size">Longest</option><option value="title">Title</option>
          </Select>
        )}
      </div>
      <div className="flex-1 overflow-y-auto px-8 pb-8">
        {semantic ? (
          <>
            <div className="text-[11.5px] text-mist-400 mb-2">{semantic.hits.length} results in {semantic.ms} ms · {semantic.keywordHits} keyword and {semantic.semanticHits} semantic passage matches</div>
            <div className="space-y-1.5">
              {semantic.hits.map((h) => (
                <div key={h.chunk_id} onClick={() => openRecord(h.record_id)} className="rounded-[5px] border border-white/[0.06] bg-ink-850/50 px-4 py-3 cursor-pointer hover:border-teal-glow/25">
                  <div className="flex items-center gap-2">
                    <span className="text-mist-100 font-medium truncate">{h.title}</span>
                    <SourceBadge kind={h.source_kind} />
                    {h.matched.map((m) => <Badge key={m}>{m}</Badge>)}
                    <span className="ml-auto text-[11px] text-mist-400">{fmtDate(h.date)}</span>
                  </div>
                  <div className="mt-1 text-[12.5px] text-mist-400 line-clamp-2">{h.role === 'user' && <span className="text-teal-glow/80">You: </span>}{h.snippet}</div>
                </div>
              ))}
              {semantic.hits.length === 0 && <Empty title="No matches" />}
            </div>
          </>
        ) : (
          <>
            {list.loading && !list.data && <div className="space-y-1.5">{Array.from({ length: 8 }).map((_, i) => <Skeleton key={i} className="h-12" />)}</div>}
            {list.data?.items.length === 0 && <Empty title="Nothing here yet" action={<Button variant="outline" onClick={() => go({ page: 'sources' })}>Manage sources</Button>}>Connect a source or adjust the filters.</Empty>}
            <div className="divide-y divide-white/[0.04]">
              {list.data?.items.map((r) => (
                <div key={r.id} onClick={() => openRecord(r.id)} className="flex items-center gap-3 px-2 py-2 cursor-pointer hover:bg-white/[0.03] rounded-md">
                  <KindIcon kind={r.kind} />
                  <div className="min-w-0 flex-1">
                    <div className="text-mist-100 truncate">{r.title}</div>
                    {r.summary && <div className="text-[12px] text-mist-400 truncate">{r.summary}</div>}
                  </div>
                  {r.project && <Badge color="#a78bfa">{r.project}</Badge>}
                  <SourceBadge kind={r.source_kind} />
                  <span className="w-16 text-right text-[11px] text-mist-400 tabular-nums">{num(r.word_count)} w</span>
                  <span className="w-24 text-right text-[11px] text-mist-400">{fmtDate(r.updated_at ?? r.created_at)}</span>
                  <span className={`h-1.5 w-1.5 rounded-full ${r.ai_status === 'done' ? 'bg-teal-glow' : r.ai_status === 'error' ? 'bg-rose-400' : 'bg-ink-500'}`} title={`AI processing: ${r.ai_status}`} />
                </div>
              ))}
            </div>
            {list.data && list.data.total > PAGE && (
              <div className="flex items-center justify-center gap-3 mt-4">
                <Button size="sm" variant="outline" disabled={page === 0} onClick={() => setPage(page - 1)}>Previous</Button>
                <span className="text-mist-400 text-[12px]">{page * PAGE + 1}–{Math.min(list.data.total, (page + 1) * PAGE)} of {list.data.total}</span>
                <Button size="sm" variant="outline" disabled={(page + 1) * PAGE >= list.data.total} onClick={() => setPage(page + 1)}>Next</Button>
              </div>
            )}
          </>
        )}
      </div>
    </div>
  )
}
