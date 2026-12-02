import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import ReactMarkdown from 'react-markdown'
import { api } from '../lib/api'
import { useApp } from '../lib/store'
import { fmtDate } from '../lib/format'
import { Button, Input } from '../components/ui'

type Note = { note_id: number; title: string; path: string; updated_at: number; word_count: number; latest_author: string; record_id?: number }

const TOOLS: { label: string; title: string; wrap?: [string, string]; line?: string }[] = [
  { label: 'B', title: 'Bold', wrap: ['**', '**'] },
  { label: 'I', title: 'Italic', wrap: ['*', '*'] },
  { label: 'H1', title: 'Heading', line: '# ' },
  { label: 'H2', title: 'Subheading', line: '## ' },
  { label: '•', title: 'Bullet list', line: '- ' },
  { label: '1.', title: 'Numbered list', line: '1. ' },
  { label: '☐', title: 'Checkbox', line: '- [ ] ' },
  { label: '[[ ]]', title: 'Link to a note', wrap: ['[[', ']]'] },
  { label: '</>', title: 'Code block', wrap: ['\n```\n', '\n```\n'] },
]

export function NotesPage() {
  const { route, go, toast } = useApp()
  const want = route.page === 'notes' ? route.note : undefined
  const wantRecord = route.page === 'notes' ? route.record : undefined
  const [notes, setNotes] = useState<Note[]>([])
  const [filter, setFilter] = useState('')
  const [title, setTitle] = useState<string | null>(null)
  const [text, setText] = useState('')
  const [saved, setSaved] = useState('')
  const [info, setInfo] = useState<any>(null)
  const [versions, setVersions] = useState<any[]>([])
  const [preview, setPreview] = useState(false)
  const [ac, setAc] = useState<{ q: string; at: number } | null>(null)
  const ta = useRef<HTMLTextAreaElement>(null)
  const dirty = title != null && text !== saved

  const loadList = useCallback(() => api<Note[]>('/mdnotes').then(setNotes).catch((e) => toast(e.message, 'err')), [toast])
  useEffect(() => { loadList() }, [loadList])

  const open = useCallback(async (t: string) => {
    try {
      const n = await api(`/mdnotes/${encodeURIComponent(t)}`)
      setTitle(n.title); setText(n.content); setSaved(n.content); setInfo(n)
      setVersions(await api(`/mdnotes/${encodeURIComponent(n.title)}/versions`))
    } catch {
      // A new note: nothing saved until the first save.
      setTitle(t); setText(`# ${t}\n\n`); setSaved(''); setInfo(null); setVersions([])
    }
  }, [])
  useEffect(() => { if (want) open(want) }, [want, open])

  const save = useCallback(async (why = 'Saved') => {
    if (title == null || text === saved) return
    try {
      await api('/mdnotes', { body: { title, content: text, record_id: wantRecord } })
      setSaved(text)
      const n = await api(`/mdnotes/${encodeURIComponent(title)}`)
      setInfo(n)
      setVersions(await api(`/mdnotes/${encodeURIComponent(title)}/versions`))
      loadList()
      if (why !== 'auto') toast(why)
    } catch (e: any) { toast(e.message, 'err') }
  }, [title, text, saved, wantRecord, loadList, toast])

  // Autosave every 30 seconds while there are changes; every save is a new version.
  useEffect(() => {
    const t = setInterval(() => save('auto'), 30000)
    return () => clearInterval(t)
  }, [save])
  useEffect(() => {
    const k = (e: KeyboardEvent) => { if ((e.ctrlKey || e.metaKey) && e.key === 's') { e.preventDefault(); save() } }
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [save])

  const apply = (t: (typeof TOOLS)[number]) => {
    const el = ta.current
    if (!el) return
    const [a, b] = [el.selectionStart, el.selectionEnd]
    let next = text
    if (t.wrap) next = text.slice(0, a) + t.wrap[0] + text.slice(a, b) + t.wrap[1] + text.slice(b)
    else if (t.line) {
      const ls = text.lastIndexOf('\n', a - 1) + 1
      next = text.slice(0, ls) + t.line + text.slice(ls)
    }
    setText(next)
    requestAnimationFrame(() => el.focus())
  }

  const onType = (v: string, caret: number) => {
    setText(v)
    const before = v.slice(0, caret)
    const m = before.match(/\[\[([^\]\n]{0,60})$/)
    setAc(m ? { q: m[1].toLowerCase(), at: caret - m[1].length } : null)
  }
  const suggestions = useMemo(() => (ac ? notes.filter((n) => n.title.toLowerCase().includes(ac.q) && n.title !== title).slice(0, 8) : []), [ac, notes, title])
  const pick = (t: string) => {
    if (!ac) return
    const caret = ta.current?.selectionStart ?? ac.at
    setText(text.slice(0, ac.at) + t + ']]' + text.slice(caret).replace(/^\]\]/, ''))
    setAc(null)
    requestAnimationFrame(() => ta.current?.focus())
  }

  const agentLatest = info?.latest_author?.startsWith('agent:')
  const revert = () => title && confirm('Go back to your last version? The agent’s version stays in the history.') &&
    api(`/mdnotes/${encodeURIComponent(title)}/revert`, { method: 'POST' }).then(() => (toast('Reverted'), open(title))).catch((e) => toast(e.message, 'err'))
  const newNote = () => {
    const t = prompt('Title of the new note')
    if (t?.trim()) go({ page: 'notes', note: t.trim() })
  }
  const shown = notes.filter((n) => !filter || n.title.toLowerCase().includes(filter.toLowerCase()))
  const md = text.replace(/\[\[([^\]]+)\]\]/g, (_, t) => `[${t}](#/notes/${encodeURIComponent(t)})`)

  return (
    <div className="h-full flex">
      <div className="w-[260px] shrink-0 border-r border-ink-800 flex flex-col">
        <div className="p-3 flex gap-2">
          <Input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Find a note…" className="h-8 flex-1 text-[12.5px]" />
          <Button size="sm" variant="outline" onClick={newNote}>New</Button>
        </div>
        <div className="flex-1 overflow-y-auto">
          {shown.map((n) => (
            <button key={n.note_id} onClick={() => go({ page: 'notes', note: n.title })} className={`w-full text-left px-3 py-2 border-b border-ink-800 ${n.title === title ? 'bg-white/[0.05]' : 'hover:bg-white/[0.03]'}`}>
              <div className="text-[13px] text-mist-100 truncate">{n.title}</div>
              <div className="text-[11px] text-mist-400">{fmtDate(n.updated_at)} · {n.word_count} words{n.latest_author?.startsWith('agent:') ? ' · changed by an agent' : ''}</div>
            </button>
          ))}
          {!shown.length && <div className="p-3 text-[12px] text-mist-400">No notes yet. Notes are Markdown files in your data folder, so Obsidian can open them too.</div>}
        </div>
      </div>
      <div className="flex-1 min-w-0 flex flex-col">
        {title == null ? (
          <div className="m-auto text-mist-400 text-[13px]">Pick a note, or press New.</div>
        ) : (
          <>
            <div className="flex items-center gap-2 px-5 pt-4 pb-2 flex-wrap">
              <div className="text-[16px] font-semibold text-mist-100 truncate mr-2">{title}</div>
              <span className="text-[11.5px] text-mist-400">{dirty ? 'Unsaved changes · autosaves every 30 s' : info ? `Saved · ${info.versions} versions` : 'New note'}</span>
              <div className="ml-auto flex items-center gap-1.5">
                <select className="h-7 bg-black border border-ink-600 rounded-[4px] text-[12px] text-mist-300 px-1" value="" onChange={(e) => {
                  const v = versions.find((x) => String(x.version_id) === e.target.value)
                  if (v) toast(`Version from ${fmtDate(v.created_at, true)} by ${v.author === 'user' ? 'you' : v.author}`)
                }}>
                  <option value="">History ({versions.length})</option>
                  {versions.map((v) => <option key={v.version_id} value={v.version_id}>{fmtDate(v.created_at, true)} · {v.author === 'user' ? 'you' : v.author}</option>)}
                </select>
                <Button size="sm" variant="outline" onClick={() => setPreview(!preview)}>{preview ? 'Edit' : 'Preview'}</Button>
                <Button size="sm" variant="primary" onClick={() => save()} disabled={!dirty}>Save</Button>
              </div>
            </div>
            {agentLatest && (
              <div className="mx-5 mb-2 px-3 py-2 rounded-[5px] border border-warn-line bg-warn-bg text-[12.5px] text-warn-fg flex items-center gap-3">
                <span>Agent changes: the latest version was written by {info.latest_author.slice(6)}.</span>
                <Button size="sm" variant="outline" onClick={revert}>Revert to my version</Button>
              </div>
            )}
            {info?.edited_outside_app && <div className="mx-5 mb-2 text-[12px] text-mist-400">This file was changed outside Mindcorpus (e.g. in Obsidian); you are seeing the file. Saving records it as a new version.</div>}
            {!preview && (
              <div className="flex gap-1 px-5 pb-2">
                {TOOLS.map((t) => <button key={t.label} title={t.title} onClick={() => apply(t)} className="h-7 min-w-7 px-2 border border-ink-600 rounded-[4px] text-[12px] text-mist-300 hover:text-white">{t.label}</button>)}
              </div>
            )}
            <div className="flex-1 min-h-0 px-5 pb-5 relative">
              {preview ? (
                <div className="prose-mc text-mist-200 h-full overflow-y-auto"><ReactMarkdown>{md}</ReactMarkdown></div>
              ) : (
                <>
                  <textarea ref={ta} value={text} spellCheck onChange={(e) => onType(e.target.value, e.target.selectionStart)}
                    onKeyDown={(e) => { if (ac && suggestions.length && (e.key === 'Enter' || e.key === 'Tab')) { e.preventDefault(); pick(suggestions[0].title) } if (e.key === 'Escape') setAc(null) }}
                    className="w-full h-full resize-none bg-ink-900 border border-ink-700 rounded-[5px] p-4 font-mono text-[13px] leading-relaxed text-mist-100 outline-none focus:border-ink-500" />
                  {ac && suggestions.length > 0 && (
                    <div className="absolute left-8 top-8 z-10 w-72 bg-black border border-ink-500 rounded-[5px] shadow-xl">
                      <div className="px-3 py-1.5 text-[11px] text-mist-400 border-b border-ink-600">Link to note (Enter)</div>
                      {suggestions.map((n) => <button key={n.note_id} onMouseDown={(e) => (e.preventDefault(), pick(n.title))} className="block w-full text-left px-3 py-1.5 text-[12.5px] text-mist-100 hover:bg-white/[0.06] truncate">{n.title}</button>)}
                    </div>
                  )}
                </>
              )}
            </div>
          </>
        )}
      </div>
    </div>
  )
}
