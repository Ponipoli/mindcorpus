import { useEffect, useState } from 'react'
import { AnimatePresence, motion } from 'framer-motion'
import { X, ExternalLink, FolderOpen, Trash2, Link2, Sparkles, User, Bot } from 'lucide-react'
import ReactMarkdown from 'react-markdown'
import { api, openExternal, revealPath } from '../lib/api'
import { useApp } from '../lib/store'
import { fmtDate, KIND_COLOR, KIND_LABEL } from '../lib/format'
import { Badge, Button, Input, OriginBadge, Skeleton, SourceBadge } from './ui'
import { EntryActions, HistoryTab } from './EntryExtras'

export function RecordDrawer() {
  const { recordId, openRecord, go, toast, refreshStats } = useApp()
  const [rec, setRec] = useState<any>(null)
  const [tab, setTab] = useState<'memory' | 'original' | 'history'>('memory')
  const [proj, setProj] = useState('')
  const [n, setN] = useState(0)

  useEffect(() => {
    if (!recordId) return setRec(null)
    setRec(null)
    api(`/records/${recordId}`).then((r) => {
      setRec(r)
      setProj(r.project || '')
      setTab(r.summary || r.memories?.length ? 'memory' : 'original')
    }).catch((e) => toast(e.message, 'err'))
  }, [recordId, n, toast])

  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === 'Escape' && openRecord(null)
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [openRecord])

  const [apps, setApps] = useState<{ id: string; name: string; installed: boolean; connected: boolean }[]>([])
  const [going, setGoing] = useState<string | null>(null)
  useEffect(() => {
    if (recordId && !apps.length) api<any>('/local-ais').then((r) => setApps(r.apps || [])).catch(() => {})
  }, [recordId, apps.length])
  const continueIn = async (app: string) => {
    if (!rec || going) return
    setGoing(app)
    try {
      const r = await api<any>(`/records/${rec.id}/continue/${app}`, { method: 'POST' })
      if (r.paste) await navigator.clipboard.writeText(r.prompt).catch(() => {})
      toast(r.how)
    } catch (e: any) {
      toast(e.message, 'err')
    } finally {
      setGoing(null)
    }
  }

  const saveProject = async () => {
    if (!rec) return
    await api(`/records/${rec.id}`, { method: 'PATCH', body: proj.trim() ? { project_name: proj.trim() } : { project_id: null } })
    toast(proj.trim() ? `Moved to project “${proj.trim()}”` : 'Removed from project')
    setN((x) => x + 1)
  }
  const del = async () => {
    if (!rec || !confirm(`Delete “${rec.title}” from Mindcorpus?\n\nThis removes the indexed copy, its memories and links. The original file or conversation on your computer is not touched. This cannot be undone.`)) return
    await api(`/records/${rec.id}`, { method: 'DELETE' })
    toast('Record deleted from the archive')
    openRecord(null)
    refreshStats()
  }

  return (
    <AnimatePresence>
      {recordId && (
        <motion.aside
          initial={{ x: 40, opacity: 0 }} animate={{ x: 0, opacity: 1 }} exit={{ x: 40, opacity: 0 }} transition={{ type: 'spring', stiffness: 380, damping: 36 }}
          className="fixed right-0 top-0 bottom-0 z-[60] w-[min(620px,48vw)] bg-ink-900 border-l border-ink-700 flex flex-col"
        >
          <div className="flex items-start gap-3 px-6 pt-5 pb-4 border-b hairline">
            <div className="flex-1 min-w-0">
              {rec ? (
                <>
                  <div className="flex items-center gap-2 flex-wrap mb-1.5">
                    <SourceBadge kind={rec.source_kind} />
                    <Badge>{rec.kind === 'voice_memo' ? 'voice memo' : rec.kind}</Badge>
                    {rec.kind === 'voice_memo' && (rec.meta?.transcription_pending !== false
                      ? <Badge color="#fbbf24">not transcribed yet</Badge>
                      : <Badge color="#60a5fa">transcript by {rec.meta?.transcribed_by || 'a service'}</Badge>)}
                    <span className="text-[11.5px] text-mist-400">{fmtDate(rec.created_at ?? rec.updated_at, true)}</span>
                    {rec.created_at == null && <span className="text-[11px] text-mist-400" title="The source does not record a creation date; it is not guessed.">(created date not recorded)</span>}
                  </div>
                  <h2 className="text-[17px] font-semibold text-mist-100 leading-snug">{rec.title}</h2>
                </>
              ) : (
                <Skeleton className="h-6 w-2/3" />
              )}
            </div>
            <button onClick={() => openRecord(null)} className="text-mist-400 hover:text-mist-100 p-1"><X size={18} /></button>
          </div>
          {rec && (
            <>
              <div className="flex items-center gap-2 px-6 py-2.5 border-b hairline flex-wrap">
                {rec.path && <Button size="sm" variant="outline" onClick={() => revealPath(rec.path).catch((e) => toast(e.message, 'err'))}><FolderOpen size={13} /> Show source file</Button>}
                {rec.url && <Button size="sm" variant="outline" onClick={() => openExternal(rec.url)}><ExternalLink size={13} /> Open original</Button>}
                <div className="flex items-center gap-1.5 ml-auto">
                  <Input value={proj} onChange={(e) => setProj(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && saveProject()} placeholder="Project…" className="h-7 w-40 text-[12px]" />
                  <Button size="sm" variant="outline" onClick={saveProject}>Set</Button>
                  <Button size="sm" variant="danger" onClick={del} title="Delete from archive"><Trash2 size={13} /></Button>
                </div>
              </div>
              {apps.some((a) => a.installed) && (
                <div className="flex items-center gap-1.5 px-6 py-2.5 border-b hairline flex-wrap">
                  <span className="text-[11.5px] text-mist-400 mr-1" title="Opens a new chat in that app that starts from this item. Apps connected to the brain read the full item themselves; for others the end of the conversation is included.">Continue in</span>
                  {apps.filter((a) => a.installed).map((a) => (
                    <Button key={a.id} size="sm" variant="outline" disabled={!!going} onClick={() => continueIn(a.id)}
                      title={a.connected ? `New ${a.name} chat; it reads this item from the brain` : `New ${a.name} chat with the end of this conversation included (not connected to the brain)`}>
                      {going === a.id ? 'Opening…' : a.name}
                    </Button>
                  ))}
                </div>
              )}
              <EntryActions rec={rec} onChanged={() => setN((x) => x + 1)} />
              <div className="flex gap-1 px-6 pt-3">
                {(['memory', 'original', 'history'] as const).map((t) => (
                  <button key={t} onClick={() => setTab(t)} className={`px-3 h-7 rounded-md text-[12.5px] ${tab === t ? 'bg-white/[0.07] text-mist-100' : 'text-mist-400 hover:text-mist-200'}`}>
                    {t === 'memory' ? 'Memory' : t === 'history' ? 'History' : rec.messages?.length ? `Original conversation (${rec.messages.length})` : 'Original content'}
                  </button>
                ))}
              </div>
              <div className="flex-1 overflow-y-auto px-6 py-4">
                {tab === 'history' ? (
                  <HistoryTab rid={rec.id} />
                ) : tab === 'memory' ? (
                  <div className="space-y-6">
                    <div>
                      <div className="flex items-center gap-2 text-[11px] uppercase tracking-wider text-mist-400 mb-1.5"><Sparkles size={12} /> Summary</div>
                      {rec.summary ? (
                        <>
                          <p className="leading-relaxed text-mist-200">{rec.summary}</p>
                          <div className="mt-1 text-[11px] text-mist-400">AI-generated by {rec.summary_model}. The original is kept unchanged under “Original”.</div>
                        </>
                      ) : (
                        <p className="text-mist-400">{rec.ai_status === 'pending' ? 'Waiting for the memory engine to read this item.' : rec.ai_status === 'error' ? 'The model could not process this item.' : 'No summary (item too short or AI processing is off).'}</p>
                      )}
                    </div>
                    {rec.project && (
                      <div className="text-[12.5px]">
                        <span className="text-mist-400">Project: </span>
                        <button className="text-teal-glow hover:underline" onClick={() => (openRecord(null), go({ page: 'projects', id: rec.project_id }))}>{rec.project}</button>
                        <span className="text-mist-400"> · assigned by {rec.project_origin === 'workspace' ? 'working folder' : rec.project_origin === 'path' ? 'file location' : rec.project_origin === 'similarity' ? 'content similarity (AI)' : rec.project_origin === 'ai' ? 'AI' : 'you'}</span>
                      </div>
                    )}
                    {rec.memories?.length > 0 && (
                      <div>
                        <div className="text-[11px] uppercase tracking-wider text-mist-400 mb-2">Extracted memories</div>
                        <div className="space-y-2">
                          {rec.memories.map((m: any) => (
                            <div key={m.id} className="rounded-[5px] border border-white/[0.06] bg-ink-900/60 p-3">
                              <div className="flex items-center gap-2 mb-1">
                                <Badge color={KIND_COLOR[m.kind]}>{KIND_LABEL[m.kind] || m.kind}</Badge>
                                <OriginBadge origin={m.origin} role={m.evidence_role} />
                                {m.status !== 'active' && <Badge>{m.status}</Badge>}
                                <span className="ml-auto text-[10.5px] text-mist-400 tabular-nums">confidence {(m.confidence * 100).toFixed(0)}%</span>
                              </div>
                              <div className="text-mist-100">{m.text}</div>
                              {m.evidence ? <div className="mt-1.5 text-[12px] text-mist-400 border-l-2 border-teal-glow/30 pl-2 italic">“{m.evidence}”</div>
                                : <div className="mt-1 text-[11px] text-mist-400">No verbatim evidence found in the source — treat as interpretation.</div>}
                            </div>
                          ))}
                        </div>
                      </div>
                    )}
                    {rec.entities?.length > 0 && (
                      <div>
                        <div className="text-[11px] uppercase tracking-wider text-mist-400 mb-2">Topics & entities</div>
                        <div className="flex flex-wrap gap-1.5">
                          {rec.entities.map((e: any) => (
                            <Badge key={e.id} color={e.kind === 'topic' ? '#a78bfa' : e.kind === 'technology' ? '#60a5fa' : e.kind === 'keyword' ? undefined : '#3ee6d4'}>
                              {e.kind !== 'topic' && e.kind !== 'keyword' && <span className="opacity-60">{e.kind}:</span>}{e.name}
                            </Badge>
                          ))}
                        </div>
                      </div>
                    )}
                    {rec.related?.length > 0 && (
                      <div>
                        <div className="flex items-center gap-2 text-[11px] uppercase tracking-wider text-mist-400 mb-2"><Link2 size={12} /> Related</div>
                        <div className="space-y-1">
                          {rec.related.map((r: any) => (
                            <button key={r.id} onClick={() => openRecord(r.id)} className="w-full flex items-center gap-2 rounded-[5px] px-2.5 py-2 hover:bg-white/[0.04] text-left">
                              <SourceBadge kind={r.source_kind} />
                              <span className="truncate text-mist-200">{r.title}</span>
                              <span className="ml-auto text-[11px] text-mist-400 shrink-0">{r.link === 'duplicate' ? 'near-duplicate' : `${Math.round(r.weight * 100)}% similar`} · {fmtDate(r.date)}</span>
                            </button>
                          ))}
                        </div>
                      </div>
                    )}
                    {rec.meta?.cwd && <div className="text-[11.5px] text-mist-400">Working folder: <span className="font-mono">{rec.meta.cwd}</span></div>}
                    {rec.path && <div className="text-[11.5px] text-mist-400 break-all">Source: <span className="font-mono">{rec.path}</span></div>}
                  </div>
                ) : rec.messages?.length ? (
                  <div className="space-y-4">
                    {rec.messages.map((m: any, i: number) => (
                      <div key={i} className={`flex gap-3 rounded-[5px] p-2.5 ${m.role === 'user' ? 'bg-white/[0.045] border-l-2 border-white/40' : 'bg-transparent border-l-2 border-ink-500'}`}>
                        <div className={`mt-0.5 h-6 w-6 shrink-0 rounded-md grid place-items-center ${m.role === 'user' ? 'bg-teal-glow/15 text-teal-glow' : 'bg-violet-glow/15 text-violet-glow'}`}>
                          {m.role === 'user' ? <User size={13} /> : <Bot size={13} />}
                        </div>
                        <div className="min-w-0 flex-1">
                          <div className="text-[11px] text-mist-400 mb-0.5">{m.role === 'user' ? 'Your words' : 'AI reply'}{m.ts ? ` · ${fmtDate(m.ts, true)}` : ''}</div>
                          <div className="prose-mc text-mist-200 break-words"><ReactMarkdown>{m.text.length > 12000 ? m.text.slice(0, 12000) + '\n\n…' : m.text}</ReactMarkdown></div>
                        </div>
                      </div>
                    ))}
                  </div>
                ) : (
                  <pre className="whitespace-pre-wrap break-words font-sans text-mist-200 leading-relaxed">{rec.body || '(no text content)'}</pre>
                )}
              </div>
            </>
          )}
        </motion.aside>
      )}
    </AnimatePresence>
  )
}
