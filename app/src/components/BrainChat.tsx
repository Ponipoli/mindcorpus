import { useEffect, useRef, useState } from 'react'
import ReactMarkdown from 'react-markdown'
import { chatStream, type Citation, type ToolStep } from '../lib/api'
import { ToolSteps } from './ToolSteps'
import { useApp } from '../lib/store'
import { Spinner } from './ui'

interface Msg {
  role: 'user' | 'assistant'
  text: string
  citations: Citation[]
  steps?: ToolStep[]
  error?: boolean
  streaming?: boolean
}

const STARTERS = ['What have I been working on lately?', 'Which projects did I drop?', 'What ideas keep coming back?']

/** A chat panel that sits over the brain. Sources used by each answer light up in the brain. */
export function BrainChat({ onClose, onSources, onFocus }: { onClose: () => void; onSources: (ids: number[] | null) => void; onFocus: (id: number) => void }) {
  const { go, openRecord } = useApp()
  const [msgs, setMsgs] = useState<Msg[]>([])
  const [threadId, setThreadId] = useState<number | null>(null)
  const [input, setInput] = useState('')
  const [busy, setBusy] = useState(false)
  const abort = useRef<AbortController | null>(null)
  const bottom = useRef<HTMLDivElement>(null)

  useEffect(() => {
    bottom.current?.scrollIntoView({ behavior: 'smooth' })
  }, [msgs])
  useEffect(() => () => onSources(null), [onSources])

  const send = async (text: string) => {
    if (!text.trim() || busy) return
    setInput('')
    setBusy(true)
    const ctrl = new AbortController()
    abort.current = ctrl
    setMsgs((m) => [...m, { role: 'user', text, citations: [] }, { role: 'assistant', text: '', citations: [], streaming: true }])
    const patch = (f: (m: Msg) => Msg) => setMsgs((all) => all.map((m, i) => (i === all.length - 1 ? f(m) : m)))
    try {
      await chatStream({ thread_id: threadId, message: text }, (e) => {
        if (e.type === 'meta') {
          patch((m) => ({ ...m, citations: e.data.citations }))
          setThreadId(e.data.thread_id)
          onSources(e.data.citations.map((c: Citation) => c.record_id))
        } else if (e.type === 'token') patch((m) => ({ ...m, text: m.text + e.data.t }))
        else if (e.type === 'tool') patch((m) => ({ ...m, steps: [...(m.steps || []), e.data] }))
        else if (e.type === 'citations') {
          patch((m) => ({ ...m, citations: e.data }))
          onSources(e.data.map((c: Citation) => c.record_id))
        }
        else if (e.type === 'error') patch((m) => ({ ...m, text: e.message, error: true }))
      }, ctrl.signal)
    } catch (err: any) {
      if (err.name !== 'AbortError') patch((m) => ({ ...m, text: String(err.message || err), error: true }))
    } finally {
      patch((m) => ({ ...m, streaming: false }))
      setBusy(false)
    }
  }

  const cites = (md: string) => md.replace(/\[(\d{1,2})\](?!\()/g, '[$1](#cite-$1)')

  return (
    <div className="absolute right-5 top-[60px] bottom-16 w-[380px] bg-black/95 border border-ink-700 rounded-[6px] flex flex-col z-20">
      <div className="flex items-center justify-between px-4 h-10 border-b border-ink-800 shrink-0">
        <span className="text-[10.5px] uppercase tracking-[0.12em] text-mist-400">Ask your brain</span>
        <div className="flex items-center gap-3 text-[12px]">
          {threadId && <button onClick={() => go({ page: 'ask', thread: threadId })} className="text-mist-400 hover:text-white">Open in Ask</button>}
          {msgs.length > 0 && <button onClick={() => (setMsgs([]), setThreadId(null), onSources(null))} className="text-mist-400 hover:text-white">New</button>}
          <button onClick={onClose} className="text-mist-400 hover:text-white text-[15px] leading-none">×</button>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto px-4 py-3 text-[13px]">
        {msgs.length === 0 && (
          <div className="pt-2">
            <div className="text-mist-400 leading-relaxed">Ask about anything in your archive. The conversations an answer uses light up in the brain.</div>
            <div className="mt-4 space-y-1.5">
              {STARTERS.map((s) => (
                <button key={s} onClick={() => send(s)} className="block w-full text-left px-3 py-2 rounded-[5px] border border-ink-700 text-mist-300 hover:border-ink-400 hover:text-white">{s}</button>
              ))}
            </div>
          </div>
        )}
        {msgs.map((m, i) => (
          <div key={i} className="mb-4">
            {m.role === 'user' ? (
              <div className="flex justify-end"><div className="max-w-[85%] rounded-[6px] bg-ink-800 px-3 py-2 text-white">{m.text}</div></div>
            ) : (
              <div className={`prose-mc ${m.error ? 'text-bad-fg' : 'text-mist-200'}`}>
                <ToolSteps steps={m.steps || []} />
                {m.text ? (
                  <ReactMarkdown components={{
                    a: ({ href, children }) => {
                      if (href?.startsWith('#cite-')) {
                        const c = m.citations.find((x) => x.n === Number(href.slice(6)))
                        return <span className="cite" title={c?.title} onMouseEnter={() => c && onFocus(c.record_id)} onClick={() => c && openRecord(c.record_id)}>{href.slice(6)}</span>
                      }
                      return <a href={href} target="_blank">{children}</a>
                    },
                  }}>{cites(m.text)}</ReactMarkdown>
                ) : (
                  <div className="flex items-center gap-2 text-mist-400"><Spinner /> {m.steps?.length ? 'Working…' : 'Searching…'}</div>
                )}
                {!m.streaming && m.citations.length > 0 && (
                  <div className="mt-2 text-[11px] text-mist-500">{new Set(m.citations.map((c) => c.record_id)).size} sources lit in the brain</div>
                )}
              </div>
            )}
          </div>
        ))}
        <div ref={bottom} />
      </div>

      <div className="p-3 border-t border-ink-800 shrink-0">
        <div className="flex items-end gap-2 rounded-[5px] border border-ink-600 focus-within:border-ink-400 px-2 py-1.5">
          <textarea value={input} onChange={(e) => setInput(e.target.value)} rows={1}
            onKeyDown={(e) => { e.stopPropagation(); if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(input) } }}
            placeholder={msgs.length ? 'Ask a follow-up…' : 'Ask about your brain…'}
            className="flex-1 resize-none bg-transparent outline-none text-[13px] text-white placeholder:text-mist-500 max-h-32 py-1" />
          {busy ? (
            <button onClick={() => abort.current?.abort()} className="text-[12px] text-mist-300 hover:text-white px-1">Stop</button>
          ) : (
            <button onClick={() => send(input)} disabled={!input.trim()} className="text-[12px] text-black bg-white disabled:opacity-30 rounded-[4px] px-2.5 py-1">Send</button>
          )}
        </div>
      </div>
    </div>
  )
}
