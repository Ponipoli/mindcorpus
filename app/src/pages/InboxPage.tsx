import { useEffect, useRef, useState } from 'react'
import { Link2, FileUp, StickyNote, Check, Keyboard } from 'lucide-react'
import { api, inTauri, pickFile, type RecordRow } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { ago } from '../lib/format'
import { ReviewPanel } from '../components/ReviewPanel'
import { Badge, Button, Card, Empty, Input, PageHeader, Section, SourceBadge, Spinner } from '../components/ui'

function statusOf(r: RecordRow) {
  if (r.status === 'new') return { label: 'indexing', color: '#fbbf24', busy: true }
  if (r.ai_status === 'pending') return { label: 'waiting for AI', color: '#60a5fa', busy: true }
  if (r.ai_status === 'error') return { label: 'AI failed', color: '#f87171', busy: false }
  if (r.ai_status === 'done') return { label: 'remembered', color: '#3ee6d4', busy: false }
  return { label: 'searchable', color: '#a3adbf', busy: false }
}

export function CaptureForm({ compact, onDone }: { compact?: boolean; onDone?: () => void }) {
  const { toast, refreshStats } = useApp()
  const [mode, setMode] = useState<'note' | 'url'>('note')
  const [title, setTitle] = useState('')
  const [text, setText] = useState('')
  const [url, setUrl] = useState('')
  const [busy, setBusy] = useState(false)
  const ta = useRef<HTMLTextAreaElement>(null)
  useEffect(() => {
    ta.current?.focus()
  }, [])
  const save = async () => {
    setBusy(true)
    try {
      if (mode === 'url') await api('/capture', { body: { url: url.trim(), title, text: '' } })
      else await api('/capture', { body: { title, text } })
      toast(mode === 'url' ? 'Page captured' : 'Note captured')
      setTitle(''), setText(''), setUrl('')
      refreshStats()
      onDone?.()
    } catch (e: any) {
      toast(e.message, 'err')
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="space-y-2.5">
      <div className="flex gap-1">
        <button onClick={() => setMode('note')} className={`h-7 px-3 rounded-md text-[12.5px] flex items-center gap-1.5 ${mode === 'note' ? 'bg-white/[0.08] text-mist-100' : 'text-mist-400'}`}><StickyNote size={13} /> Note / text</button>
        <button onClick={() => setMode('url')} className={`h-7 px-3 rounded-md text-[12.5px] flex items-center gap-1.5 ${mode === 'url' ? 'bg-white/[0.08] text-mist-100' : 'text-mist-400'}`}><Link2 size={13} /> Web page</button>
      </div>
      {mode === 'note' ? (
        <>
          <Input value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Title (optional)" className="w-full" />
          <textarea ref={ta} value={text} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => (e.ctrlKey || e.metaKey) && e.key === 'Enter' && save()}
            placeholder="An idea, a decision, something you copied… (Ctrl+Enter to save)" rows={compact ? 5 : 6}
            className="w-full rounded-[5px] bg-ink-900/80 border border-white/[0.08] px-3 py-2 text-[13.5px] text-mist-100 placeholder:text-mist-400 outline-none focus:border-teal-glow/50 resize-none" />
        </>
      ) : (
        <Input value={url} onChange={(e) => setUrl(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && save()} placeholder="https://… (the page text is fetched and stored)" className="w-full" />
      )}
      <div className="flex justify-end">
        <Button variant="primary" onClick={save} disabled={busy || (mode === 'note' ? !text.trim() : !url.trim())}>{busy ? <Spinner /> : <Check size={14} />} Save to brain</Button>
      </div>
    </div>
  )
}

export function InboxPage() {
  const { openRecord, toast, refreshStats } = useApp()
  const inbox = useApi<{ captures: RecordRow[]; recent: RecordRow[] }>('/inbox')
  const settings = useApi<any>('/settings')
  useEffect(() => {
    const t = setInterval(inbox.reload, 5000)
    return () => clearInterval(t)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  const addFile = async () => {
    const p = await pickFile()
    if (!p) return
    try {
      const r = await api<any>('/capture/file', { body: { path: p } })
      toast(r.imported ? `Imported ${r.report.inserted} conversations` : 'File added')
      inbox.reload()
      refreshStats()
    } catch (e: any) {
      toast(e.message, 'err')
    }
  }
  return (
    <div className="absolute inset-0 overflow-y-auto">
      <PageHeader title="Inbox" subtitle="Quick capture. Everything you add is indexed immediately and then read by the memory engine." />
      <div className="px-8 pb-10 grid grid-cols-1 xl:grid-cols-[480px_1fr] gap-8">
        <div>
          <Card className="p-4"><CaptureForm /></Card>
          <Card className="p-4 mt-3">
            <div className="flex items-center gap-2 text-mist-200"><FileUp size={15} className="text-teal-glow" /> Files & exports</div>
            <p className="text-mist-400 text-[12.5px] mt-1">{inTauri ? 'Drag files anywhere onto the window, or pick one.' : 'Pick a file by path.'} PDFs, Word, Markdown, text, images. A ChatGPT, Claude or Gemini export (.json or .zip) is imported as conversations.</p>
            <Button variant="outline" size="sm" className="mt-3" onClick={addFile}>Choose file…</Button>
          </Card>
          <Card className="p-4 mt-3">
            <div className="flex items-center gap-2 text-mist-200"><Keyboard size={15} className="text-violet-glow" /> Global shortcut</div>
            <p className="text-mist-400 text-[12.5px] mt-1">Press <kbd className="px-1.5 py-0.5 rounded bg-ink-700 text-mist-200 text-[11px]">{settings.data?.capture_shortcut?.replace('CommandOrControl', 'Ctrl') || 'Ctrl+Shift+Space'}</kbd> from any app to open the capture window, or <kbd className="px-1.5 py-0.5 rounded bg-ink-700 text-mist-200 text-[11px]">Win+Shift+N</kbd> to add a line to today's note (desktop app).</p>
            <BrowserCapture />
          </Card>
        </div>
        <div>
          <ReviewPanel />
          <Section title="Captured">
            {inbox.data?.captures.length === 0 && <Empty title="No captures yet">Notes, pages and files you add land here.</Empty>}
            <div className="space-y-1.5">{inbox.data?.captures.map((r) => <InboxRow key={r.id} r={r} onClick={() => openRecord(r.id)} />)}</div>
          </Section>
          <Section title="Recently indexed from all sources">
            <div className="space-y-1.5">{inbox.data?.recent.slice(0, 30).map((r) => <InboxRow key={r.id} r={r} onClick={() => openRecord(r.id)} />)}</div>
          </Section>
        </div>
      </div>
    </div>
  )
}

function InboxRow({ r, onClick }: { r: RecordRow; onClick: () => void }) {
  const s = statusOf(r)
  return (
    <div onClick={onClick} className="flex items-center gap-3 rounded-[5px] border border-white/[0.05] bg-ink-850/40 px-3 py-2 cursor-pointer hover:border-white/15">
      <div className="min-w-0 flex-1">
        <div className="text-mist-100 truncate">{r.title}</div>
        {r.summary && <div className="text-[11.5px] text-mist-400 truncate">{r.summary}</div>}
      </div>
      <SourceBadge kind={r.source_kind} />
      <Badge color={s.color}>{s.busy && <span className="h-1.5 w-1.5 rounded-full pulse-dot" style={{ background: s.color }} />}{s.label}</Badge>
      <span className="text-[11px] text-mist-400 w-16 text-right">{ago(r.indexed_at)}</span>
    </div>
  )
}

function BrowserCapture() {
  return <p className="text-mist-400 text-[12px] mt-2">Browser pages: use “Web page” with the page URL. The page is fetched once and stored locally.</p>
}

/** The small always-on-top window opened by the global shortcut. */
export function CapturePage() {
  const { route } = useApp()
  const daily = route.page === 'capture' && route.daily
  const close = async () => {
    if (inTauri) {
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      getCurrentWindow().hide()
    }
  }
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === 'Escape' && close()
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [])
  return (
    <div className="h-full p-4 bg-ink-900">
      <div className="flex items-center justify-between mb-3">
        <span className="text-white"><b className="font-semibold">mind</b>corpus · {daily ? "today's note" : 'capture'}</span>
        <span className="text-[11px] text-mist-400">{daily ? 'Ctrl+Enter to add · ' : ''}Esc to close</span>
      </div>
      {daily ? <DailyForm onDone={() => setTimeout(close, 300)} /> : <CaptureForm compact onDone={() => setTimeout(close, 400)} />}
    </div>
  )
}

/** Win+Shift+N window: appends a time-stamped line to today's daily note (a Markdown file Obsidian can open). */
function DailyForm({ onDone }: { onDone: () => void }) {
  const { toast } = useApp()
  const [text, setText] = useState('')
  const ref = useRef<HTMLTextAreaElement>(null)
  useEffect(() => {
    const f = () => setTimeout(() => ref.current?.focus(), 30)
    f()
    window.addEventListener('focus', f)
    return () => window.removeEventListener('focus', f)
  }, [])
  const add = async () => {
    if (!text.trim()) return
    try {
      const r = await api<any>('/mdnotes/daily', { body: { text } })
      toast(`Added to ${r.title || "today's note"}`)
      setText('')
      onDone()
    } catch (e: any) { toast(e.message, 'err') }
  }
  return (
    <div>
      <textarea ref={ref} value={text} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) (e.preventDefault(), add()) }}
        placeholder="A thought for today's note…" className="w-full h-[220px] resize-none bg-ink-900 border border-ink-700 rounded-[5px] p-3 text-[13.5px] text-mist-100 outline-none focus:border-ink-500" />
      <div className="flex justify-end mt-2"><Button variant="primary" size="sm" onClick={add} disabled={!text.trim()}>Add to today's note</Button></div>
    </div>
  )
}
