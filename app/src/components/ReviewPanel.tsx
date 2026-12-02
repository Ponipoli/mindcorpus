import { useCallback, useEffect, useState } from 'react'
import { Check, X, Sparkles, FolderInput } from 'lucide-react'
import { api } from '../lib/api'
import { useApp } from '../lib/store'
import { ago } from '../lib/format'
import { Button } from './ui'

/** AI proposals waiting for the user, the batch buttons, and the import history. Nothing changes until the user accepts. */
export function ReviewPanel() {
  const { toast, openRecord, refreshStats } = useApp()
  const [tags, setTags] = useState<any[]>([])
  const [filings, setFilings] = useState<any[]>([])
  const [imports, setImports] = useState<any[]>([])
  const [busy, setBusy] = useState('')
  const [allowed, setAllowed] = useState('')
  const load = useCallback(() => {
    api('/tags/pending').then(setTags).catch(() => {})
    api('/filings').then(setFilings).catch(() => {})
    api('/imports').then(setImports).catch(() => {})
  }, [])
  useEffect(() => { load() }, [load])

  const organise = async (task: 'tags' | 'folders') => {
    setBusy(task)
    const body: any = { task, allowed: allowed.split(',').map((t) => t.trim()).filter(Boolean), schema: allowed.trim() ? 'custom' : 'general' }
    try {
      let r = await api('/ai/organise', { body })
      if (r.needs_consent) {
        if (!confirm(`This sends the titles and a short excerpt of ${r.entries} inbox entries (about ${Math.round(r.chars / 1000)}k characters) to ${r.provider} (${r.model}).\n\nNothing else leaves this computer. Go ahead this time?`)) return
        r = await api('/ai/organise', { body: { ...body, consent: true } })
      }
      toast(r.note || `${r.proposed} ${task === 'tags' ? 'tags' : 'folder suggestions'} proposed. Review them below.`)
      load()
    } catch (e: any) { toast(e.message, 'err') } finally { setBusy('') }
  }
  const decideTag = (id: number, ok: boolean) => api(`/tags/${id}/${ok ? 'confirm' : 'reject'}`, { method: 'POST' }).then(load).catch((e) => toast(e.message, 'err'))
  const allTags = async (ok: boolean) => { for (const t of tags) await api(`/tags/${t.id}/${ok ? 'confirm' : 'reject'}`, { method: 'POST' }); load() }
  const decideFiling = (f: any, ok: boolean, folder?: string) =>
    api(`/filings/${f.id}`, { body: { accept: ok, folder } }).then((r) => (ok && toast(`Moved ${r.moved} entries to ${folder || f.folder}`), refreshStats(), load())).catch((e) => toast(e.message, 'err'))

  return (
    <div className="mb-6 space-y-4">
      <div className="rounded-[6px] border border-ink-700 p-3">
        <div className="text-[13px] text-mist-100 mb-1">Organise the inbox with AI</div>
        <div className="text-[12px] text-mist-400 mb-2">Uses the model set in Settings → AI. You get suggestions; nothing is tagged or moved until you accept. For a cloud model you are asked each time.</div>
        <div className="flex gap-2 flex-wrap items-center">
          <Button size="sm" variant="outline" disabled={!!busy} onClick={() => organise('tags')}><Sparkles size={13} /> {busy === 'tags' ? 'Tagging…' : 'Tag all inbox items'}</Button>
          <Button size="sm" variant="outline" disabled={!!busy} onClick={() => organise('folders')}><FolderInput size={13} /> {busy === 'folders' ? 'Thinking…' : 'Make my folders'}</Button>
          <input value={allowed} onChange={(e) => setAllowed(e.target.value)} placeholder="Only these tags (comma separated, optional)" className="h-8 flex-1 min-w-[220px] bg-black border border-ink-600 rounded-[5px] px-2 text-[12px] text-mist-200" />
        </div>
      </div>

      {tags.length > 0 && (
        <div>
          <div className="flex items-center gap-2 mb-1.5"><span className="text-[13px] text-mist-100">Proposed tags ({tags.length})</span>
            <button className="ml-auto text-[12px] text-mist-300 hover:text-white" onClick={() => allTags(true)}>Accept all</button>
            <button className="text-[12px] text-mist-400 hover:text-white" onClick={() => allTags(false)}>Reject all</button></div>
          <div className="border border-ink-700 rounded-[5px] divide-y divide-ink-700 max-h-72 overflow-y-auto">
            {tags.map((t) => (
              <div key={t.id} className="flex items-center gap-2 px-3 py-1.5 text-[12.5px]">
                <button className="flex-1 truncate text-left text-mist-200 hover:text-white" onClick={() => openRecord(t.record_id)}>{t.title}</button>
                <span className="px-1.5 h-5 inline-flex items-center rounded-[3px] border border-dashed border-ink-400 text-mist-100">{t.tag}</span>
                <span className="text-[11px] text-mist-400">{t.author.replace('agent:', '')}</span>
                <button title="Accept" onClick={() => decideTag(t.id, true)} className="text-ok-fg"><Check size={14} /></button>
                <button title="Reject" onClick={() => decideTag(t.id, false)} className="text-bad-fg"><X size={14} /></button>
              </div>
            ))}
          </div>
        </div>
      )}

      {filings.length > 0 && (
        <div>
          <div className="text-[13px] text-mist-100 mb-1.5">Folder suggestions ({filings.length})</div>
          <div className="space-y-2">
            {filings.map((f) => <Filing key={f.id} f={f} onDecide={decideFiling} openRecord={openRecord} />)}
          </div>
        </div>
      )}

      {imports.length > 0 && (
        <details className="text-[12.5px]">
          <summary className="cursor-pointer text-mist-300">Import history ({imports.length})</summary>
          <div className="mt-1.5 border border-ink-700 rounded-[5px] divide-y divide-ink-700 max-h-64 overflow-y-auto">
            {imports.map((i) => (
              <div key={i.id} className="px-3 py-1.5 flex gap-3">
                <span className="w-24 text-mist-400">{ago(i.started_at)}</span>
                <span className="w-28 text-mist-200">{i.source}</span>
                <span className="flex-1 truncate text-mist-400" title={i.file_or_folder}>{i.file_or_folder}</span>
                <span className="text-mist-200">+{i.entries_added} · ~{i.entries_updated}{i.errors ? <span className="text-bad-fg"> · {i.errors} errors</span> : null}</span>
                <span className={['ok', 'done'].includes(i.status) ? 'text-mist-400' : 'text-bad-fg'}>{i.status}</span>
              </div>
            ))}
          </div>
        </details>
      )}
    </div>
  )
}

function Filing({ f, onDecide, openRecord }: { f: any; onDecide: (f: any, ok: boolean, folder?: string) => void; openRecord: (id: number) => void }) {
  const [name, setName] = useState(f.folder)
  return (
    <div className="border border-ink-700 rounded-[5px] p-2.5">
      <div className="flex items-center gap-2">
        <span className="text-[12px] text-mist-400">Move {f.entries.length} to</span>
        <input value={name} onChange={(e) => setName(e.target.value)} className="h-7 w-56 bg-black border border-ink-600 rounded-[4px] px-2 text-[12.5px] text-mist-100" />
        <span className="text-[11px] text-mist-400 truncate flex-1">{f.reason}</span>
        <Button size="sm" variant="primary" onClick={() => onDecide(f, true, name)}>Accept</Button>
        <Button size="sm" variant="outline" onClick={() => onDecide(f, false)}>Reject</Button>
      </div>
      <div className="mt-1.5 flex flex-wrap gap-x-3 gap-y-0.5">
        {f.entries.slice(0, 12).map((e: any) => <button key={e.id} onClick={() => openRecord(e.id)} className="text-[11.5px] text-mist-300 hover:text-white truncate max-w-[240px]">{e.title}</button>)}
        {f.entries.length > 12 && <span className="text-[11.5px] text-mist-400">+{f.entries.length - 12} more</span>}
      </div>
    </div>
  )
}
