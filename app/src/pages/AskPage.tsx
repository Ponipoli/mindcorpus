import { useEffect, useRef, useState } from 'react'
import ReactMarkdown from 'react-markdown'
import { ArrowUp, Plus, Trash2, Square } from 'lucide-react'
import { api, chatStream, type Citation, type ToolStep } from '../lib/api'
import { ToolSteps } from '../components/ToolSteps'
import { useApp, useApi } from '../lib/store'
import { ago, fmtDate } from '../lib/format'
import { Button, SourceBadge, Spinner } from '../components/ui'

interface Msg {
  role: 'user' | 'assistant'
  text: string
  citations: Citation[]
  steps?: ToolStep[]
  meta?: { provider: string; model: string; external: boolean; query: string }
  error?: boolean
  streaming?: boolean
}

const EXAMPLES = [
  'What projects have I been building?',
  'What business ideas have I discussed?',
  'What decisions have I made about my current projects?',
  'What was I working on six months ago?',
  'What ideas have I abandoned?',
  'What tech stack did I choose for my last project?',
]

function withCites(md: string) {
  return md.replace(/\[(\d{1,2})\](?!\()/g, '[$1](#cite-$1)')
}

export function AskPage() {
  const { route, go, openRecord } = useApp()
  const threads = useApi<any[]>('/chat/threads')
  const [threadId, setThreadId] = useState<number | null>(route.page === 'ask' && route.thread ? route.thread : null)
  const [msgs, setMsgs] = useState<Msg[]>([])
  const [input, setInput] = useState('')
  const [busy, setBusy] = useState(false)
  const [active, setActive] = useState<number | null>(null)
  const abort = useRef<AbortController | null>(null)
  const bottom = useRef<HTMLDivElement>(null)
  const settings = useApi<any>('/settings')

  const ownThread = useRef<number | null>(null) // thread just created by send(): its messages are already on screen
  useEffect(() => {
    if (!threadId) return setMsgs([])
    if (ownThread.current === threadId) return
    api<any[]>(`/chat/threads/${threadId}`).then((rows) => setMsgs(rows.map((r) => ({ role: r.role, text: r.text, citations: r.citations || [], steps: r.steps || [] }))))
  }, [threadId])

  useEffect(() => {
    const pending = sessionStorage.getItem('mc-ask')
    if (pending) {
      sessionStorage.removeItem('mc-ask')
      setThreadId(null)
      setTimeout(() => send(pending, null), 50)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    bottom.current?.scrollIntoView({ behavior: 'smooth' })
  }, [msgs])

  const send = async (text: string, tid = threadId) => {
    if (!text.trim() || busy) return
    setInput('')
    setBusy(true)
    const ctrl = new AbortController()
    abort.current = ctrl
    setMsgs((m) => [...m, { role: 'user', text, citations: [] }, { role: 'assistant', text: '', citations: [], streaming: true }])
    const patch = (f: (m: Msg) => Msg) => setMsgs((all) => all.map((m, i) => (i === all.length - 1 ? f(m) : m)))
    try {
      await chatStream({ thread_id: tid, message: text }, (e) => {
        if (e.type === 'meta') {
          patch((m) => ({ ...m, citations: e.data.citations, meta: e.data }))
          if (!tid) {
            ownThread.current = e.data.thread_id
            setThreadId(e.data.thread_id)
            go({ page: 'ask', thread: e.data.thread_id })
          }
        } else if (e.type === 'token') patch((m) => ({ ...m, text: m.text + e.data.t }))
        else if (e.type === 'tool') patch((m) => ({ ...m, steps: [...(m.steps || []), e.data] }))
        else if (e.type === 'citations') {
          patch((m) => ({ ...m, citations: e.data }))
          
        }
        else if (e.type === 'error') patch((m) => ({ ...m, text: e.message, error: true }))
      }, ctrl.signal)
    } catch (err: any) {
      if (err.name !== 'AbortError') patch((m) => ({ ...m, text: String(err.message || err), error: true }))
    } finally {
      patch((m) => ({ ...m, streaming: false }))
      setBusy(false)
      threads.reload()
    }
  }

  const lastCites = [...msgs].reverse().find((m) => m.role === 'assistant')?.citations || []
  return (
    <div className="absolute inset-0 flex">
      {/* threads */}
      <div className="w-[230px] shrink-0 border-r hairline flex flex-col">
        <div className="p-3">
          <Button variant="outline" className="w-full" onClick={() => (setThreadId(null), setMsgs([]), go({ page: 'ask' }))}><Plus size={14} /> New question</Button>
        </div>
        <div className="flex-1 overflow-y-auto px-2 pb-3 space-y-0.5">
          {threads.data?.map((t) => (
            <div key={t.id} onClick={() => (setThreadId(t.id), go({ page: 'ask', thread: t.id }))}
              className={`group rounded-[5px] px-2.5 py-2 cursor-pointer ${threadId === t.id ? 'bg-white/[0.06]' : 'hover:bg-white/[0.03]'}`}>
              <div className="text-[12.5px] text-mist-200 line-clamp-2">{t.title}</div>
              <div className="flex items-center text-[10.5px] text-mist-400 mt-0.5">
                {ago(t.updated_at)}
                <button className="ml-auto opacity-0 group-hover:opacity-100 hover:text-rose-300" onClick={async (e) => {
                  e.stopPropagation()
                  await api(`/chat/threads/${t.id}`, { method: 'DELETE' })
                  if (threadId === t.id) (setThreadId(null), setMsgs([]))
                  threads.reload()
                }}><Trash2 size={12} /></button>
              </div>
            </div>
          ))}
        </div>
      </div>

      {/* conversation */}
      <div className="flex-1 min-w-0 flex flex-col">
        <div className="flex-1 overflow-y-auto">
          <div className="max-w-[760px] mx-auto px-8 py-8">
            {msgs.length === 0 && (
              <div className="pt-[10vh] text-center">
                                <h2 className="font-display text-[24px] font-semibold text-mist-100 tracking-tight">Ask your brain</h2>
                <p className="mt-2 text-mist-400 max-w-md mx-auto">Answers come only from your own archive, with numbered sources you can open. Follow-up questions keep the context.</p>
                <div className="mt-7 grid grid-cols-2 gap-2 text-left">
                  {EXAMPLES.map((e) => (
                    <button key={e} onClick={() => send(e)} className="rounded-[6px] border border-white/[0.07] bg-ink-850/60 px-3.5 py-3 text-mist-300 hover:text-mist-100 hover:border-teal-glow/30 transition">{e}</button>
                  ))}
                </div>
              </div>
            )}
            {msgs.map((m, i) => (
              <div key={i} className="mb-7">
                {m.role === 'user' ? (
                  <div className="flex justify-end"><div className="max-w-[80%] rounded-[8px] rounded-br-md bg-ink-700/80 px-4 py-2.5 text-mist-100">{m.text}</div></div>
                ) : (
                  <div>
                    {m.meta && (
                      <div className="flex items-center gap-2 text-[11px] text-mist-400 mb-2">
                                                {!m.meta.provider ? 'Search only (no AI connected)' : m.meta.external ? `Sent ${m.citations.length} excerpts to ${m.meta.model}` : `Answered by ${m.meta.model}`}
                        <span>· searched for “{m.meta.query.slice(0, 80)}”</span>
                      </div>
                    )}
                    <ToolSteps steps={m.steps || []} />
                    <div className={`prose-mc ${m.error ? 'text-rose-300' : 'text-mist-200'}`}>
                      {m.text ? (
                        <ReactMarkdown components={{
                          a: ({ href, children }) => {
                            if (href?.startsWith('#cite-')) {
                              const n = Number(href.slice(6))
                              const c = m.citations.find((x) => x.n === n)
                              return <span className="cite" onMouseEnter={() => setActive(n)} onMouseLeave={() => setActive(null)} onClick={() => c && openRecord(c.record_id)} title={c?.title}>{n}</span>
                            }
                            return <a href={href} target="_blank">{children}</a>
                          },
                        }}>{withCites(m.text)}</ReactMarkdown>
                      ) : (
                        <div className="flex items-center gap-2 text-mist-400"><Spinner /> {m.steps?.length ? 'Working…' : 'Searching your archive…'}</div>
                      )}
                    </div>
                  </div>
                )}
              </div>
            ))}
            <div ref={bottom} />
          </div>
        </div>
        <div className="px-8 pb-6">
          <div className="max-w-[760px] mx-auto glass rounded-[8px] p-2 flex items-end gap-2 focus-within:border-teal-glow/40">
            <textarea value={input} onChange={(e) => setInput(e.target.value)} rows={1}
              onKeyDown={(e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(input) } }}
              placeholder={msgs.length ? 'Ask a follow-up…' : 'What was that AI meeting assistant idea I had a few months ago?'}
              className="flex-1 resize-none bg-transparent outline-none px-3 py-2 text-[14px] text-mist-100 placeholder:text-mist-400 max-h-40" />
            {busy ? (
              <Button variant="outline" onClick={() => abort.current?.abort()}><Square size={13} /></Button>
            ) : (
              <Button variant="primary" onClick={() => send(input)} disabled={!input.trim()}><ArrowUp size={15} /></Button>
            )}
          </div>
          <div className="max-w-[760px] mx-auto mt-1.5 text-[11px] text-mist-400 text-center">
            {settings.data ? (settings.data.chat_provider ? <>{settings.data.chat_model} · sources are shown on the right</> : <>No AI connected — <button className="underline underline-offset-2 hover:text-white" onClick={() => go({ page: 'settings', tab: 'ai' })}>add your API key</button> to get written answers. Until then you get the matching sources.</>) : null}
          </div>
        </div>
      </div>

      {/* sources */}
      <div className="w-[320px] shrink-0 border-l hairline overflow-y-auto p-4">
        <div className="text-[11px] uppercase tracking-[0.12em] text-mist-400 mb-3">Sources {lastCites.length ? `(${lastCites.length})` : ''}</div>
        {lastCites.length === 0 && <div className="text-mist-400 text-[12.5px]">Sources used for the latest answer appear here.</div>}
        <div className="space-y-2">
          {lastCites.map((c) => (
            <div key={c.n} onClick={() => openRecord(c.record_id)}
              className={`rounded-[5px] border p-2.5 cursor-pointer transition ${active === c.n ? 'border-teal-glow/50 bg-teal-glow/5' : 'border-white/[0.06] bg-ink-850/50 hover:border-white/15'}`}>
              <div className="flex items-center gap-2">
                <span className="cite !m-0">{c.n}</span>
                <span className="text-[12.5px] text-mist-100 truncate font-medium">{c.title}</span>
              </div>
              <div className="flex items-center gap-1.5 mt-1.5 flex-wrap">
                <SourceBadge kind={c.source_kind} />
                <span className="text-[10.5px] text-mist-400">{fmtDate(c.date)}</span>
                {c.project && <span className="text-[10.5px] text-mist-400">· {c.project}</span>}
              </div>
              <div className="mt-1.5 text-[11.5px] text-mist-400 line-clamp-3">{c.snippet}</div>
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}
