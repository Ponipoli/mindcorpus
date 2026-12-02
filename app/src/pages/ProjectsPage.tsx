import { useMemo, useState } from 'react'
import { ArrowLeft, GitMerge, Pencil, Sparkles, MessageCircle } from 'lucide-react'
import { api, type Project } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { ago, fmtDate, KIND_COLOR, KIND_LABEL } from '../lib/format'
import { Badge, Button, Card, Empty, Input, OriginBadge, PageHeader, Section, Select, Skeleton, SourceBadge, Spinner, Stat } from '../components/ui'

const STATUS_COLOR: Record<string, string> = { active: '#3ee6d4', paused: '#fbbf24', abandoned: '#f87171', done: '#a78bfa' }

export function ProjectsPage() {
  const { route } = useApp()
  const id = route.page === 'projects' ? route.id : undefined
  return id ? <ProjectDetail id={id} /> : <ProjectList />
}

function ProjectList() {
  const { go } = useApp()
  const list = useApi<Project[]>('/projects')
  const [q, setQ] = useState('')
  const [status, setStatus] = useState('')
  const items = useMemo(() => (list.data || []).filter((p) => (!q || p.name.toLowerCase().includes(q.toLowerCase())) && (!status || p.status === status)), [list.data, q, status])
  return (
    <div className="absolute inset-0 overflow-y-auto">
      <PageHeader title="Projects" subtitle="Discovered automatically from working folders, file locations and recurring subjects. Rename, merge and reorganize freely — every change can be undone."
        right={<>
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filter…" className="w-48" />
          <Select value={status} onChange={(e) => setStatus(e.target.value)}><option value="">All statuses</option><option value="active">Active</option><option value="paused">Paused / unfinished</option><option value="abandoned">Abandoned</option><option value="done">Done</option></Select>
        </>} />
      <div className="px-8 pb-10 grid grid-cols-1 lg:grid-cols-2 2xl:grid-cols-3 gap-3">
        {list.loading && !list.data && [0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-36" />)}
        {items.map((p) => (
          <Card key={p.id} onClick={() => go({ page: 'projects', id: p.id })} className="p-4">
            <div className="flex items-center gap-2">
              <span className="h-2 w-2 rounded-full" style={{ background: STATUS_COLOR[p.status], boxShadow: `0 0 10px ${STATUS_COLOR[p.status]}` }} />
              <span className="text-[15px] font-semibold text-mist-100 truncate">{p.name}</span>
              <Badge color={STATUS_COLOR[p.status]}>{p.status}</Badge>
              <span className="ml-auto text-[11px] text-mist-400">{ago(p.last)}</span>
            </div>
            <p className="mt-2 text-[12.5px] text-mist-400 line-clamp-3 min-h-[3.6em]">{p.summary || `${p.count} ${p.count === 1 ? 'item' : 'items'} from ${fmtDate(p.first)} to ${fmtDate(p.last)}. A description is written once the memory engine has read them.`}</p>
            <div className="mt-3 flex gap-4 text-[11.5px] text-mist-400">
              <span><b className="text-mist-200">{p.conversations}</b> conversations</span>
              <span><b className="text-mist-200">{p.files}</b> files</span>
              <span><b className="text-mist-200">{p.decisions}</b> decisions</span>
              <span><b className="text-mist-200">{p.open}</b> open ideas/tasks</span>
            </div>
          </Card>
        ))}
        {list.data && items.length === 0 && <div className="col-span-full"><Empty title="No projects yet">Projects appear as coding sessions, project folders and recurring subjects are indexed.</Empty></div>}
      </div>
    </div>
  )
}

function ProjectDetail({ id }: { id: number }) {
  const { go, openRecord, toast } = useApp()
  const p = useApi<any>(`/projects/${id}`, undefined, [id])
  const all = useApi<Project[]>('/projects')
  const [editing, setEditing] = useState(false)
  const [name, setName] = useState('')
  const [mergeFrom, setMergeFrom] = useState('')
  const [summarizing, setSummarizing] = useState(false)
  const d = p.data

  const byKind = useMemo(() => {
    const m: Record<string, any[]> = {}
    for (const x of d?.memories || []) (m[x.kind] ||= []).push(x)
    return m
  }, [d])

  if (!d) return <div className="p-8"><Skeleton className="h-10 w-1/3 mb-4" /><Skeleton className="h-40" /></div>
  const patch = async (body: any, msg: string) => {
    await api(`/projects/${id}`, { method: 'PATCH', body })
    toast(msg)
    p.reload()
  }
  const techs = d.entities.filter((e: any) => e.kind === 'technology')
  const topics = d.entities.filter((e: any) => e.kind === 'topic')
  return (
    <div className="absolute inset-0 overflow-y-auto">
      <div className="px-8 pt-6">
        <button onClick={() => go({ page: 'projects' })} className="flex items-center gap-1.5 text-mist-400 hover:text-mist-100 text-[12.5px]"><ArrowLeft size={14} /> All projects</button>
        <div className="mt-3 flex items-center gap-3 flex-wrap">
          {editing ? (
            <Input autoFocus value={name} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && (patch({ name }, 'Project renamed'), setEditing(false))} className="text-[18px] w-80" />
          ) : (
            <h1 className="font-display text-[24px] font-semibold text-mist-100 tracking-tight">{d.name}</h1>
          )}
          <button onClick={() => (setEditing(!editing), setName(d.name))} className="text-mist-400 hover:text-mist-100"><Pencil size={14} /></button>
          <Select value={d.status} onChange={(e) => patch({ status: e.target.value }, `Marked ${e.target.value}`)}>
            <option value="active">Active</option><option value="paused">Paused / unfinished</option><option value="abandoned">Abandoned</option><option value="done">Done</option>
          </Select>
          <div className="ml-auto flex items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => (sessionStorage.setItem('mc-ask', `Summarize the project "${d.name}": what it is, the key decisions with dates, the technical architecture, and what is still open.`), go({ page: 'ask' }))}><MessageCircle size={13} /> Ask about it</Button>
            <Select value={mergeFrom} onChange={(e) => setMergeFrom(e.target.value)} className="w-44">
              <option value="">Merge another project in…</option>
              {all.data?.filter((x) => x.id !== id).map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
            </Select>
            <Button size="sm" variant="outline" disabled={!mergeFrom} onClick={async () => {
              await api(`/projects/${id}/merge`, { body: { from: Number(mergeFrom) } })
              toast('Projects merged (undo in Settings → Organizer)')
              setMergeFrom('')
              p.reload()
              all.reload()
            }}><GitMerge size={13} /> Merge</Button>
          </div>
        </div>
        {d.aliases.length > 1 && <div className="mt-1 text-[12px] text-mist-400">Also known as: {d.aliases.filter((a: string) => a !== d.name).join(', ')}</div>}
      </div>

      <div className="px-8 py-6 grid grid-cols-1 xl:grid-cols-[1fr_340px] gap-8">
        <div className="min-w-0">
          <Section title="Description" right={<Button size="sm" variant="ghost" onClick={async () => {
            setSummarizing(true)
            try { await api(`/projects/${id}/summarize`, { body: {} }); p.reload() } catch (e: any) { toast(e.message, 'err') } finally { setSummarizing(false) }
          }}>{summarizing ? <Spinner /> : <Sparkles size={13} />} Regenerate</Button>}>
            <p className="leading-relaxed text-mist-200">{d.summary || <span className="text-mist-400">No summary yet. It is generated once items in this project have been read by the memory engine.</span>}</p>
            {d.summary_model && <div className="text-[11px] text-mist-400 mt-1">AI-generated by {d.summary_model}</div>}
          </Section>
          {(['decision', 'idea', 'plan', 'task', 'question', 'goal'] as const).map((k) => byKind[k]?.length ? (
            <Section key={k} title={`${KIND_LABEL[k]}s (${byKind[k].length})`}>
              <div className="space-y-1.5">
                {byKind[k].map((m: any) => (
                  <div key={m.id} onClick={() => openRecord(m.record_id)} className="flex items-start gap-2.5 rounded-[5px] px-3 py-2 bg-ink-850/50 border border-white/[0.05] hover:border-white/15 cursor-pointer">
                    <span className="mt-1.5 h-1.5 w-1.5 rounded-full shrink-0" style={{ background: KIND_COLOR[k] }} />
                    <div className="flex-1 min-w-0">
                      <div className={`text-mist-100 ${m.status !== 'active' ? 'line-through opacity-60' : ''}`}>{m.text}</div>
                      {m.evidence && <div className="text-[11.5px] text-mist-400 italic mt-0.5 line-clamp-1">“{m.evidence}”</div>}
                    </div>
                    <div className="flex flex-col items-end gap-1 shrink-0">
                      <OriginBadge origin={m.origin} role={m.evidence_role} />
                      <span className="text-[10.5px] text-mist-400">{fmtDate(m.ts)}</span>
                    </div>
                  </div>
                ))}
              </div>
            </Section>
          ) : null)}
          <Section title={`Timeline (${d.records.length} items)`}>
            <div className="relative border-l border-white/[0.08] ml-1.5">
              {d.records.map((r: any) => (
                <div key={r.id} onClick={() => openRecord(r.id)} className="relative pl-5 py-1.5 cursor-pointer group min-w-0">
                  <span className="absolute -left-[4px] top-3 h-2 w-2 rounded-full bg-ink-500 group-hover:bg-teal-glow" />
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="text-[11px] text-mist-400 w-24 shrink-0 tabular-nums">{fmtDate(r.created_at ?? r.updated_at)}</span>
                    <SourceBadge kind={r.source_kind} />
                    <span className="text-mist-200 truncate min-w-0 group-hover:text-mist-100">{r.title}</span>
                  </div>
                  {r.summary && <div className="ml-[104px] text-[11.5px] text-mist-400 line-clamp-1">{r.summary}</div>}
                </div>
              ))}
            </div>
          </Section>
        </div>
        <div>
          <div className="grid grid-cols-2 gap-2 mb-6">
            <Stat label="Started" value={<span className="text-[14px]">{fmtDate(d.first)}</span>} />
            <Stat label="Last activity" value={<span className="text-[14px]">{ago(d.last)}</span>} />
            <Stat label="Conversations" value={d.records.filter((r: any) => r.kind === 'conversation').length} />
            <Stat label="Files" value={d.records.filter((r: any) => r.kind !== 'conversation').length} />
          </div>
          {techs.length > 0 && <Section title="Technical stack"><div className="flex flex-wrap gap-1.5">{techs.map((e: any) => <Badge key={e.id} color="#60a5fa">{e.name} · {e.count}</Badge>)}</div></Section>}
          {topics.length > 0 && <Section title="Topics"><div className="flex flex-wrap gap-1.5">{topics.map((e: any) => <Badge key={e.id} color="#a78bfa">{e.name}</Badge>)}</div></Section>}
          {d.entities.filter((e: any) => ['person', 'org', 'product'].includes(e.kind)).length > 0 && (
            <Section title="People, organizations, products"><div className="flex flex-wrap gap-1.5">{d.entities.filter((e: any) => ['person', 'org', 'product'].includes(e.kind)).map((e: any) => <Badge key={e.id} color="#3ee6d4">{e.name}</Badge>)}</div></Section>
          )}
          <Section title="Related projects">
            {d.related.length ? d.related.map((r: any) => (
              <button key={r.id} onClick={() => go({ page: 'projects', id: r.id })} className="w-full flex justify-between rounded-[5px] px-2.5 py-1.5 hover:bg-white/[0.04] text-left">
                <span className="text-mist-200">{r.name}</span><span className="text-[11px] text-mist-400">{r.links} shared links</span>
              </button>
            )) : <div className="text-mist-400 text-[12.5px]">No strongly related projects found.</div>}
          </Section>
        </div>
      </div>
    </div>
  )
}
