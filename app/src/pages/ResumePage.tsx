import { useState } from 'react'
import { api } from '../lib/api'
import { useApp } from '../lib/store'
import { fmtDate } from '../lib/format'
import { Button } from '../components/ui'

const COLOR: Record<string, string> = { supported: 'var(--color-ok-fg)', thin: 'var(--color-warn-fg)', missing: 'var(--color-bad-fg)' }
const ADVICE: Record<string, string> = {
  thin: 'Some related work exists, but not three dated pieces. Add notes or files from that period, or soften the claim.',
  missing: 'Nothing in your brain backs this up. Import the work that shows it, or reconsider the line.',
}

export function ResumePage() {
  const { toast, openRecord } = useApp()
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [res, setRes] = useState<any>(null)
  const [open, setOpen] = useState<number | null>(null)
  const run = async () => {
    setBusy(true)
    const t0 = performance.now()
    try {
      const r = await api('/resume', { body: { text } })
      setRes({ ...r, ms: Math.round(performance.now() - t0) })
    } catch (e: any) { toast(e.message, 'err') } finally { setBusy(false) }
  }
  const loadFile = (f: File) => f.text().then(setText)
  return (
    <div className="h-full overflow-y-auto px-7 pt-6 pb-8 max-w-[1100px]">
      <h1 className="text-[20px] font-semibold text-white">Résumé check</h1>
      <p className="text-[13px] text-mist-400 mt-1 mb-4">Paste your résumé, one claim per line. Each line is checked against your own entries. It counts as <b className="text-ok-fg font-medium">supported</b> when at least three entries match and their dates fit the years on the line. Everything runs on this computer.</p>
      <textarea value={text} onChange={(e) => setText(e.target.value)} placeholder={'Built a React dashboard for sales data (2024)\nLed migration from MySQL to Postgres, 2023\n…'}
        className="w-full h-44 bg-ink-900 border border-ink-700 rounded-[5px] p-3 text-[13px] text-mist-100 outline-none focus:border-ink-500 font-mono" />
      <div className="flex items-center gap-2 mt-2">
        <Button variant="primary" onClick={run} disabled={busy || !text.trim()}>{busy ? 'Checking…' : 'Check'}</Button>
        <label className="text-[12.5px] text-mist-300 cursor-pointer border border-ink-600 rounded-[5px] h-8 px-3 inline-flex items-center hover:text-white">Load a .txt / .md file<input type="file" accept=".txt,.md" className="hidden" onChange={(e) => e.target.files?.[0] && loadFile(e.target.files[0])} /></label>
      </div>
      {res && (
        <div className="mt-6">
          <div className="text-[13.5px] text-mist-100 mb-3">
            {res.items.length} lines: <span style={{ color: COLOR.supported }}>{res.supported} supported</span>, <span style={{ color: COLOR.thin }}>{res.thin} thin</span>, <span style={{ color: COLOR.missing }}>{res.missing} missing</span>
            <span className="text-mist-400 text-[12px]"> · {(res.ms / 1000).toFixed(1)} s</span>
          </div>
          <div className="border border-ink-700 rounded-[5px] divide-y divide-ink-700">
            {res.items.map((it: any, i: number) => (
              <div key={i} className="px-3 py-2.5">
                <button className="w-full flex items-start gap-3 text-left" onClick={() => setOpen(open === i ? null : i)}>
                  <span className="shrink-0 w-[78px] text-[12px] font-medium" style={{ color: COLOR[it.status] }}>{it.status}</span>
                  <span className="flex-1 text-[13px] text-mist-100">{it.resume_item}</span>
                  <span className="text-[11.5px] text-mist-400">{it.evidence.length} entries</span>
                </button>
                {open === i && (
                  <div className="mt-2 ml-[90px] space-y-1">
                    {ADVICE[it.status] && <div className="text-[12px] text-mist-300 mb-1.5">{ADVICE[it.status]}</div>}
                    {it.evidence.map((e: any) => (
                      <button key={e.item_id} onClick={() => openRecord(e.item_id)} className="block text-left text-[12px] text-mist-300 hover:text-white">
                        {e.title} <span className="text-mist-400">· {e.date ? fmtDate(e.date) : 'no date'} · match {Math.round(e.similarity * 100)}%{e.date_matches ? '' : ' · date does not fit'}</span>
                      </button>
                    ))}
                  </div>
                )}
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  )
}
