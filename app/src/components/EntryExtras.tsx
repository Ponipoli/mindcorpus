import { useEffect, useMemo, useState } from 'react'
import { BadgeCheck, EyeOff, Eye, NotebookPen, Tag, X, Check } from 'lucide-react'
import { api } from '../lib/api'
import { useApp } from '../lib/store'
import { fmtDate } from '../lib/format'
import { Button, Input } from './ui'

function who(a: string) {
  if (a === 'user') return 'You'
  if (a === 'import') return 'Import'
  if (a === 'sync') return 'Sync'
  if (a.startsWith('agent:')) return `Agent: ${a.slice(6)}`
  return a
}

/** Tags, "Not mine", date proof and the note link for one entry. Original text is never touched here. */
export function EntryActions({ rec, onChanged }: { rec: any; onChanged: () => void }) {
  const { toast, go, openRecord, refreshStats } = useApp()
  const [x, setX] = useState<any>(null)
  const [tag, setTag] = useState('')
  const [n, setN] = useState(0)
  useEffect(() => {
    api(`/records/${rec.id}/extra`).then(setX).catch(() => {})
  }, [rec.id, n])
  if (!x) return null
  const run = (p: Promise<any>, msg?: string) => p.then(() => (msg && toast(msg), setN((v) => v + 1))).catch((e) => toast(e.message, 'err'))
  const addTag = () => tag.trim() && run(api(`/records/${rec.id}/tags`, { body: { tags: tag.split(',').map((t) => t.trim()).filter(Boolean) } }), 'Tag added').then(() => setTag(''))
  const notMine = () => {
    if (!confirm(`Mark “${rec.title}” as not yours?\n\nIt disappears from search, the brain and AI lookups. Nothing is deleted; you can put it back in Settings → Privacy.`)) return
    run(api(`/records/${rec.id}/exclude`, { body: { reason: 'Not mine' } }), 'Hidden from your brain (not deleted)').then(() => (refreshStats(), onChanged()))
  }
  const verify = () => run(api(`/records/${rec.id}/stamp/verify`, { method: 'POST' }).then((r) => toast(r.status === 'verified' ? `Proof verified: in Bitcoin block ${r.bitcoin_height}` : r.status === 'pending' ? 'Proof is valid so far; waiting for a Bitcoin block (a few hours)' : 'Proof check FAILED', r.status === 'FAILED' ? 'err' : undefined)))
  return (
    <div className="px-6 py-2.5 border-b hairline space-y-2">
      <div className="flex items-center gap-1.5 flex-wrap">
        <Tag size={12} className="text-mist-400" />
        {x.tags.map((t: any) => (
          <span key={t.id} title={`${t.status === 'proposed' ? 'Proposed by' : 'Added by'} ${who(t.author)}`}
            className={`inline-flex items-center gap-1 h-6 px-2 rounded-[4px] text-[11.5px] border ${t.status === 'confirmed' ? 'border-ink-400 text-mist-100' : 'border-dashed border-ink-400 text-mist-400'}`}>
            {t.tag}
            {t.status === 'proposed' && (
              <>
                <button title="Confirm" onClick={() => run(api(`/tags/${t.id}/confirm`, { method: 'POST' }))}><Check size={11} /></button>
                <button title="Reject" onClick={() => run(api(`/tags/${t.id}/reject`, { method: 'POST' }))}><X size={11} /></button>
              </>
            )}
          </span>
        ))}
        <Input value={tag} onChange={(e) => setTag(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && addTag()} placeholder="Add tag…" className="h-6 w-28 text-[11.5px]" />
        <div className="ml-auto flex items-center gap-1.5">
          {x.stamp && (
            <button onClick={verify} title="Check the date proof" className="inline-flex items-center gap-1 h-6 px-2 rounded-[4px] border border-ok-line text-[11.5px] text-ok-fg">
              <BadgeCheck size={12} /> {x.stamp.block_time ? `Dated ${fmtDate(x.stamp.block_time)}` : `Stamped ${fmtDate(x.stamp.stamped_at)} · pending`}
            </button>
          )}
          <Button size="sm" variant="outline" onClick={() => (openRecord(null), go({ page: 'notes', note: `Note on ${rec.title}`.slice(0, 110), record: rec.id }))}><NotebookPen size={13} /> Edit note</Button>
          {x.excluded ? (
            <Button size="sm" variant="outline" onClick={() => run(api(`/records/${rec.id}/include`, { method: 'POST' }), 'Back in your brain').then(() => (refreshStats(), onChanged()))}><Eye size={13} /> Put back</Button>
          ) : (
            <Button size="sm" variant="outline" onClick={notMine} title="Hide from your brain without deleting"><EyeOff size={13} /> Not mine</Button>
          )}
        </div>
      </div>
      {x.excluded && <div className="text-[11.5px] text-bad-fg">Marked not yours ({x.excluded_reason || 'no reason'}). Hidden from search and the brain; nothing was deleted.</div>}
    </div>
  )
}

/** Line diff (longest common subsequence), capped so huge texts stay fast. */
function diffLines(a: string, b: string): { t: ' ' | '+' | '-' | '…'; s: string }[] {
  // Skip the unchanged start and end first: transcripts usually only grow at the end.
  const A0 = a.split('\n'), B0 = b.split('\n')
  let p = 0
  while (p < A0.length && p < B0.length && A0[p] === B0[p]) p++
  let q = 0
  while (q < A0.length - p && q < B0.length - p && A0[A0.length - 1 - q] === B0[B0.length - 1 - q]) q++
  const CTX = 3
  const head: { t: ' ' | '+' | '-' | '…'; s: string }[] = []
  if (p > CTX) head.push({ t: '…', s: `${p - CTX} unchanged lines` })
  A0.slice(Math.max(0, p - CTX), p).forEach((s) => head.push({ t: ' ', s }))
  const tail: { t: ' ' | '+' | '-' | '…'; s: string }[] = A0.slice(A0.length - q, A0.length - q + CTX).map((s) => ({ t: ' ' as const, s }))
  if (q > CTX) tail.push({ t: '…', s: `${q - CTX} unchanged lines` })
  const midA = A0.slice(p, A0.length - q), midB = B0.slice(p, B0.length - q)
  if (midA.length > 2500 || midB.length > 2500) {
    // Too big for a line-by-line match: show it as removed + added.
    return [...head, ...midA.slice(0, 2500).map((s) => ({ t: '-' as const, s })), ...midB.slice(0, 2500).map((s) => ({ t: '+' as const, s })), { t: '…', s: 'change too large to show in full' }, ...tail]
  }
  return [...head, ...lcs(midA, midB), ...tail]
}

function lcs(A: string[], B: string[]): { t: ' ' | '+' | '-'; s: string }[] {
  const n = A.length, m = B.length
  const dp: Uint16Array[] = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1))
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) dp[i][j] = A[i] === B[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1])
  const out: { t: ' ' | '+' | '-'; s: string }[] = []
  let i = 0, j = 0
  while (i < n && j < m) {
    if (A[i] === B[j]) (out.push({ t: ' ', s: A[i] }), i++, j++)
    else if (dp[i + 1][j] >= dp[i][j + 1]) out.push({ t: '-', s: A[i++] })
    else out.push({ t: '+', s: B[j++] })
  }
  while (i < n) out.push({ t: '-', s: A[i++] })
  while (j < m) out.push({ t: '+', s: B[j++] })
  return out
}

export function HistoryTab({ rid }: { rid: number }) {
  const { toast } = useApp()
  const [list, setList] = useState<any[]>([])
  const [sel, setSel] = useState<number | null>(null)
  const [cmp, setCmp] = useState<number | null>(null)
  const [bodies, setBodies] = useState<Record<number, any>>({})
  const [diff, setDiff] = useState(false)
  const [n, setN] = useState(0)
  useEffect(() => {
    api(`/records/${rid}/versions`).then((v: any[]) => (setList(v), setSel((s) => s ?? v[0]?.version_id ?? null))).catch((e) => toast(e.message, 'err'))
  }, [rid, n, toast])
  const need = (id: number | null) => id != null && !bodies[id] && api(`/records/${rid}/versions/${id}`).then((b) => setBodies((m) => ({ ...m, [id]: b })))
  useEffect(() => { need(sel); need(cmp) }, [sel, cmp]) // eslint-disable-line
  const lines = useMemo(() => (diff && sel && cmp && bodies[sel] && bodies[cmp] ? diffLines(bodies[cmp].body, bodies[sel].body) : null), [diff, sel, cmp, bodies])
  const restore = () => sel && confirm(`Restore version ${sel}? This adds a new version that copies it; no version is deleted.`) &&
    api(`/records/${rid}/versions/${sel}/restore`, { method: 'POST' }).then(() => (toast('Restored as a new version'), setN((v) => v + 1))).catch((e) => toast(e.message, 'err'))
  return (
    <div className="space-y-3">
      <div className="text-[12px] text-mist-400">Every change is kept. The first version is the text exactly as it was brought in.</div>
      <div className="border border-ink-700 rounded-[5px] divide-y divide-ink-700">
        {list.map((v, i) => (
          <div key={v.version_id} className={`flex items-center gap-3 px-3 py-2 text-[12.5px] ${sel === v.version_id ? 'bg-white/[0.05]' : ''}`}>
            <button className="flex-1 text-left" onClick={() => setSel(v.version_id)}>
              <span className="text-mist-100">v{list.length - i}</span>
              <span className="text-mist-400"> · {fmtDate(v.created_at, true)} · {who(v.author)}</span>
              {v.summary_of_change && <span className="text-mist-400"> · {v.summary_of_change}</span>}
            </button>
            <label className="text-[11px] text-mist-400 flex items-center gap-1" title="Compare with the selected version">
              <input type="radio" name="cmp" checked={cmp === v.version_id} onChange={() => setCmp(v.version_id)} /> compare
            </label>
          </div>
        ))}
      </div>
      <div className="flex items-center gap-2">
        <Button size="sm" variant="outline" disabled={!sel || sel === list[0]?.version_id} onClick={restore}>Restore this version</Button>
        <label className="text-[12px] text-mist-300 flex items-center gap-1.5"><input type="checkbox" checked={diff} onChange={(e) => setDiff(e.target.checked)} disabled={!cmp || cmp === sel} /> Diff against the “compare” version</label>
      </div>
      {lines ? (
        <pre className="text-[12px] leading-relaxed whitespace-pre-wrap break-words font-mono border border-ink-700 rounded-[5px] p-3 max-h-[55vh] overflow-auto">
          {lines.map((l, i) => (
            <div key={i} className={l.t === '+' ? 'bg-ok-bg text-ok-fg' : l.t === '-' ? 'bg-bad-bg text-bad-fg line-through decoration-bad-line' : l.t === '…' ? 'text-mist-400 italic py-1' : 'text-mist-300'}>{l.t === ' ' ? '  ' : l.t === '…' ? '⋯ ' : l.t + ' '}{l.s || ' '}</div>
          ))}
        </pre>
      ) : sel && bodies[sel] ? (
        <pre className="text-[12.5px] leading-relaxed whitespace-pre-wrap break-words font-sans text-mist-200 border border-ink-700 rounded-[5px] p-3 max-h-[55vh] overflow-auto">{bodies[sel].body}</pre>
      ) : null}
    </div>
  )
}
