import { FolderPlus, Upload, RefreshCw, Pause, Play, Trash2, Plug, Check, ShieldCheck } from 'lucide-react'
import { api, pickFile, pickFolder } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { ago, num, source } from '../lib/format'
import { Badge, Button, Card, Empty, PageHeader, Section, SourceBadge, Spinner } from '../components/ui'

export function SourcesPage() {
  const { toast, refreshStats, status } = useApp()
  const sources = useApi<any[]>('/sources')
  const detected = useApi<any[]>('/detect')
  const activity = useApi<any[]>('/activity')
  const reload = () => (sources.reload(), detected.reload(), activity.reload(), refreshStats())

  const connect = async (d: any) => {
    await api('/sources', { body: { kind: d.kind, name: d.name, path: d.path } })
    toast(`Connected ${d.name}. Indexing started.`)
    setTimeout(reload, 800)
  }
  const addFolder = async () => {
    const p = await pickFolder()
    if (!p) return
    try {
      await api('/sources', { body: { kind: 'folder', path: p } })
      toast('Folder added. Indexing started; it is watched for changes from now on.')
      setTimeout(reload, 800)
    } catch (e: any) {
      toast(e.message, 'err')
    }
  }
  const importExport = async () => {
    const p = await pickFile([{ name: 'ChatGPT / Claude / Gemini export', extensions: ['json', 'zip'] }])
    if (!p) return
    try {
      const r = await api<any>('/import', { body: { path: p } })
      toast(`Imported ${r.report.inserted} new conversations (${r.format})`)
      reload()
    } catch (e: any) {
      toast(e.message, 'err')
    }
  }
  const remove = async (s: any) => {
    const purge = confirm(`Remove “${s.name}”?\n\nOK = also delete its ${s.records} indexed records from Mindcorpus.\nCancel = keep the records, stop indexing this source.\n\nYour original files are never touched.`)
    if (!confirm(purge ? `Delete ${s.records} records from the archive? This cannot be undone.` : 'Stop indexing this source and keep its records?')) return
    await api(`/sources/${s.id}`, { method: 'DELETE', query: { purge } })
    toast('Source removed')
    reload()
  }

  const notConnected = (detected.data || []).filter((d) => !d.connected)
  return (
    <div className="absolute inset-0 overflow-y-auto">
      <PageHeader title="Sources" subtitle="Exactly what Mindcorpus can read. Everything is stored on this computer."
        right={<>
          <Button variant="outline" onClick={importExport}><Upload size={14} /> Import AI export</Button>
          <Button variant="primary" onClick={addFolder}><FolderPlus size={14} /> Add folder</Button>
        </>} />
      <div className="px-8 pb-10 grid grid-cols-1 xl:grid-cols-[1fr_380px] gap-8">
        <div>
          {notConnected.length > 0 && (
            <Section title="Found on this computer">
              <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                {notConnected.map((d) => (
                  <Card key={d.path} className="p-3.5 flex items-start gap-3">
                    <span className="mt-1 h-2.5 w-2.5 rounded-full" style={{ background: source(d.kind).color, boxShadow: `0 0 10px ${source(d.kind).color}` }} />
                    <div className="flex-1 min-w-0">
                      <div className="text-mist-100 font-medium">{d.name} {d.items > 0 && <span className="text-mist-400 font-normal">· {d.items} sessions</span>}</div>
                      <div className="text-[11.5px] text-mist-400 mt-0.5">{d.note}</div>
                      <div className="text-[11px] text-mist-400/70 mt-1 font-mono truncate" title={d.path}>{d.path}</div>
                    </div>
                    <Button size="sm" variant="outline" onClick={() => connect(d)}><Plug size={13} /> Connect</Button>
                  </Card>
                ))}
              </div>
            </Section>
          )}
          <Section title={`Connected (${sources.data?.length ?? 0})`}>
            {sources.data?.length === 0 && <Empty title="No sources yet">Connect a detected AI tool above, add a folder, or import an export from ChatGPT, Claude or Gemini.</Empty>}
            <div className="space-y-2">
              {sources.data?.map((s) => (
                <Card key={s.id} className="p-3.5">
                  <div className="flex items-center gap-3">
                    <SourceBadge kind={s.kind} />
                    <span className="text-mist-100 font-medium">{s.name}</span>
                    <span className="text-mist-400 text-[12px]">{num(s.records)} records</span>
                    <div className="ml-auto flex items-center gap-2">
                      {s.status === 'scanning' ? <Badge color="#fbbf24"><Spinner className="h-2.5 w-2.5" /> {s.progress || 'scanning'}</Badge>
                        : s.paused ? <Badge color="#fbbf24">paused</Badge>
                        : s.status === 'error' ? <Badge color="#f87171">error</Badge>
                        : <Badge color="#3ee6d4"><Check size={11} /> watching</Badge>}
                      <span className="text-[11px] text-mist-400">scanned {ago(s.last_scan_at)}</span>
                      {s.kind !== 'capture' && <>
                        <Button size="sm" variant="ghost" title="Rescan now" onClick={async () => (await api(`/sources/${s.id}/scan`, { body: {} }), toast('Rescan started'), setTimeout(reload, 600))}><RefreshCw size={13} /></Button>
                        <Button size="sm" variant="ghost" title={s.paused ? 'Resume' : 'Pause'} onClick={async () => (await api(`/sources/${s.id}/pause`, { body: { paused: !s.paused } }), reload())}>{s.paused ? <Play size={13} /> : <Pause size={13} />}</Button>
                      </>}
                      <Button size="sm" variant="ghost" title="Remove" onClick={() => remove(s)}><Trash2 size={13} /></Button>
                    </div>
                  </div>
                  {s.path && <div className="mt-1.5 text-[11px] text-mist-400 font-mono truncate" title={s.path}>{s.path}</div>}
                  {s.error && <div className="mt-1 text-[12px] text-rose-300">{s.error}</div>}
                </Card>
              ))}
            </div>
          </Section>
          <Section title="Import official exports">
            <Card className="p-4 text-[12.5px] text-mist-400 leading-relaxed">
              Web chat history lives on the provider's servers, so it arrives through their export files:
              <ul className="list-disc pl-5 mt-1.5 space-y-0.5">
                <li><b className="text-mist-200">ChatGPT</b>: Settings → Data controls → Export data → upload the zip (or its conversations.json).</li>
                <li><b className="text-mist-200">Claude</b>: Settings → Privacy → Export data → upload the zip (or conversations.json).</li>
                <li><b className="text-mist-200">Gemini</b>: Google Takeout → My Activity → Gemini Apps (JSON format) → upload the zip or MyActivity.json.</li>
              </ul>
              Re-importing a newer export adds new conversations and updates changed ones without duplicates.
            </Card>
          </Section>
        </div>
        <div>
          <Section title="Background work">
            <Card className="p-3.5 space-y-1.5 text-[12.5px]">
              <Line label="Semantic index" value={status ? `${num(status.vectors)} vectors · ${num(status.pendingChunks)} queued` : '—'} />
              <Line label="Embedding" value={status?.embed} />
              <Line label="Memory engine" value={status ? `${status.ai} · ${status.pendingAi} queued${status.aiErrors ? ` · ${status.aiErrors} failed` : ''}` : '—'} />
              <Line label="Organizer agent" value={status?.agent} />
            </Card>
          </Section>
          <Section title="Activity" right={<Button size="sm" variant="ghost" onClick={activity.reload}><RefreshCw size={12} /></Button>}>
            <div className="space-y-1 text-[12px] max-h-[520px] overflow-y-auto">
              {activity.data?.map((a, i) => (
                <div key={i} className="flex gap-2">
                  <span className="text-mist-400 w-14 shrink-0">{ago(a.ts)}</span>
                  <span className={a.level === 'error' ? 'text-rose-300' : a.level === 'warn' ? 'text-amber-200/80' : 'text-mist-300'}>
                    {a.source && <b className="font-medium text-mist-200">{a.source}: </b>}{a.message}
                  </span>
                </div>
              ))}
            </div>
          </Section>
          <div className="flex items-start gap-2 text-[11.5px] text-mist-400">
            <ShieldCheck size={14} className="text-teal-glow shrink-0 mt-0.5" />
            SSH keys, cloud credentials, .env files, key files, password managers and browser password/cookie stores are always skipped, even inside a folder you add.
          </div>
        </div>
      </div>
    </div>
  )
}

function Line({ label, value }: { label: string; value?: string }) {
  return (
    <div className="flex justify-between gap-3">
      <span className="text-mist-400 shrink-0">{label}</span>
      <span className="text-mist-200 text-right truncate" title={value}>{value || '—'}</span>
    </div>
  )
}
