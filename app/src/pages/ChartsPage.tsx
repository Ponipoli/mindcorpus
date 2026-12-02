import { useEffect, useMemo, useState } from 'react'
import { api } from '../lib/api'
import { useApp } from '../lib/store'

const DIMS = [
  ['month', 'Time · month'], ['week', 'Time · week'], ['day', 'Time · day'], ['year', 'Time · year'],
  ['folder', 'Folder'], ['source', 'Source'], ['kind', 'Kind'], ['speaker', 'Speaker'], ['tag', 'Tag'],
] as const
const FORMS = ['table', 'bar', 'stacked', 'heatmap', 'scatter', 'line'] as const
type Cell = { x: string; y: string; count: number }
const PALETTE = ['var(--color-mist-200)', '#7aa2ff', '#ff9e64', '#9be39b', '#f7768e', '#bb9af7', '#e0af68', '#73daca', '#c0caf5', '#ff757f']

function Select({ value, onChange, children }: { value: string; onChange: (v: string) => void; children: React.ReactNode }) {
  return <select value={value} onChange={(e) => onChange(e.target.value)} className="h-8 bg-black border border-ink-600 rounded-[5px] text-[12.5px] text-mist-200 px-2">{children}</select>
}

function useCells(x: string, y: string, fd: string, fv: string) {
  const { toast } = useApp()
  const [cells, setCells] = useState<Cell[]>([])
  useEffect(() => {
    api('/aggregate', { body: { x, y: y || null, filter_dim: fd || null, filter_value: fv || null } }).then((r) => setCells(r.cells)).catch((e) => toast(e.message, 'err'))
  }, [x, y, fd, fv, toast])
  return cells
}

const isTime = (d: string) => ['day', 'week', 'month', 'year'].includes(d)

function Chart({ cells, form, xDim }: { cells: Cell[]; form: (typeof FORMS)[number]; xDim: string }) {
  const xs = useMemo(() => {
    const v = [...new Set(cells.map((c) => c.x))]
    return isTime(xDim) ? v.sort() : v.sort((a, b) => cells.filter((c) => c.x === b).reduce((s, c) => s + c.count, 0) - cells.filter((c) => c.x === a).reduce((s, c) => s + c.count, 0))
  }, [cells, xDim])
  const ys = useMemo(() => [...new Set(cells.map((c) => c.y))].slice(0, 12), [cells])
  const get = (x: string, y: string) => cells.find((c) => c.x === x && c.y === y)?.count || 0
  const total = (x: string) => ys.reduce((s, y) => s + get(x, y), 0)
  const maxCell = Math.max(1, ...cells.map((c) => c.count))
  const maxTotal = Math.max(1, ...xs.map(total))
  if (!cells.length) return <div className="text-mist-400 text-[13px] p-6">No entries for this choice.</div>

  if (form === 'table') {
    return (
      <div className="overflow-auto max-h-full">
        <table className="text-[12.5px] border-collapse">
          <thead><tr><th className="sticky top-0 bg-black text-left px-3 py-1.5 text-mist-400 font-normal" />{ys.map((y) => <th key={y} className="sticky top-0 bg-black px-3 py-1.5 text-mist-300 font-medium text-right">{y}</th>)}<th className="sticky top-0 bg-black px-3 py-1.5 text-mist-400 font-normal text-right">total</th></tr></thead>
          <tbody>{xs.map((x) => <tr key={x} className="border-t border-ink-800"><td className="px-3 py-1.5 text-mist-200">{x}</td>{ys.map((y) => <td key={y} className="px-3 py-1.5 text-right tabular-nums text-mist-100">{get(x, y) || ''}</td>)}<td className="px-3 py-1.5 text-right tabular-nums text-mist-400">{total(x)}</td></tr>)}</tbody>
        </table>
      </div>
    )
  }
  const W = Math.max(640, xs.length * (form === 'heatmap' ? 34 : 26) + 140), H = form === 'heatmap' ? ys.length * 26 + 90 : 340
  const L = 120, T = 16, B = 70, PW = W - L - 16, PH = H - T - B
  const bx = (i: number) => L + (i + 0.5) * (PW / xs.length)
  const label = (x: string, i: number) => <text key={'l' + x} x={bx(i)} y={H - B + 14} fontSize={10} className="fill-mist-400" textAnchor="end" transform={`rotate(-45 ${bx(i)} ${H - B + 14})`}>{x.length > 16 ? x.slice(0, 15) + '…' : x}</text>
  const legend = ys.length > 1 && form !== 'heatmap' && (
    <g>{ys.map((y, i) => <g key={y} transform={`translate(${L + (i % 5) * 120}, ${H - 12 - Math.floor(i / 5) * 14})`}><rect width={9} height={9} style={{ fill: PALETTE[i % PALETTE.length] }} /><text x={13} y={8} fontSize={10} className="fill-mist-300">{y.slice(0, 16)}</text></g>)}</g>
  )
  return (
    <div className="overflow-auto max-h-full">
      <svg width={W} height={H + (ys.length > 5 ? 20 : 0)} className="block">
        {form !== 'heatmap' && [0, 0.5, 1].map((f) => <g key={f}><line x1={L} x2={L + PW} y1={T + PH * (1 - f)} y2={T + PH * (1 - f)} className="stroke-ink-700" /><text x={L - 6} y={T + PH * (1 - f) + 3} fontSize={10} className="fill-mist-500" textAnchor="end">{Math.round((form === 'stacked' || (form === 'bar' && ys.length === 1) ? maxTotal : maxCell) * f)}</text></g>)}
        {form === 'bar' && xs.map((x, i) => ys.map((y, j) => {
          const w = (PW / xs.length) * 0.8 / ys.length, h = (get(x, y) / maxCell) * PH
          return <rect key={x + y} x={L + i * (PW / xs.length) + (PW / xs.length) * 0.1 + j * w} y={T + PH - h} width={Math.max(1, w - 1)} height={h} style={{ fill: PALETTE[j % PALETTE.length] }}><title>{`${x} · ${y}: ${get(x, y)}`}</title></rect>
        }))}
        {form === 'stacked' && xs.map((x, i) => {
          let acc = 0
          return ys.map((y, j) => {
            const h = (get(x, y) / maxTotal) * PH
            acc += h
            return <rect key={x + y} x={L + i * (PW / xs.length) + (PW / xs.length) * 0.1} y={T + PH - acc} width={(PW / xs.length) * 0.8} height={h} style={{ fill: PALETTE[j % PALETTE.length] }}><title>{`${x} · ${y}: ${get(x, y)}`}</title></rect>
          })
        })}
        {form === 'line' && ys.map((y, j) => <polyline key={y} fill="none" style={{ stroke: PALETTE[j % PALETTE.length] }} strokeWidth={1.6} points={xs.map((x, i) => `${bx(i)},${T + PH - (get(x, y) / maxCell) * PH}`).join(' ')} />)}
        {form === 'scatter' && xs.map((x, i) => ys.map((y, j) => get(x, y) > 0 && <circle key={x + y} cx={bx(i)} cy={T + PH - (get(x, y) / maxCell) * PH} r={2 + 6 * Math.sqrt(get(x, y) / maxCell)} style={{ fill: PALETTE[j % PALETTE.length] }} fillOpacity={0.8}><title>{`${x} · ${y}: ${get(x, y)}`}</title></circle>))}
        {form === 'heatmap' && ys.map((y, j) => (
          <g key={y}>
            <text x={L - 6} y={T + j * 26 + 16} fontSize={10.5} className="fill-mist-300" textAnchor="end">{y.slice(0, 18)}</text>
            {xs.map((x, i) => { const v = get(x, y); return <rect key={x} x={L + i * (PW / xs.length) + 1} y={T + j * 26} width={PW / xs.length - 2} height={24} className={v ? 'fill-mist-200' : 'fill-ink-850'} fillOpacity={v ? 0.12 + 0.88 * v / maxCell : 1}><title>{`${x} · ${y}: ${v}`}</title></rect> })}
          </g>
        ))}
        {xs.map((x, i) => form === 'heatmap' ? <text key={'h' + x} x={bx(i)} y={T + ys.length * 26 + 12} fontSize={10} className="fill-mist-400" textAnchor="end" transform={`rotate(-45 ${bx(i)} ${T + ys.length * 26 + 12})`}>{x.slice(0, 14)}</text> : label(x, i))}
        {legend}
      </svg>
    </div>
  )
}

function TableBuilder() {
  const [x, setX] = useState('month')
  const [y, setY] = useState('source')
  const [fd, setFd] = useState('')
  const [fv, setFv] = useState('')
  const [form, setForm] = useState<(typeof FORMS)[number]>('stacked')
  const cells = useCells(x, y, fd, fv)
  const fvals = useCells(fd || 'source', '', '', '')
  return (
    <div className="h-full flex flex-col gap-3">
      <div className="flex items-center gap-2 flex-wrap text-[12.5px] text-mist-400">
        X <Select value={x} onChange={setX}>{DIMS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</Select>
        Y <Select value={y} onChange={setY}><option value="">(just count)</option>{DIMS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</Select>
        Only where <Select value={fd} onChange={(v) => (setFd(v), setFv(''))}><option value="">(no filter)</option>{DIMS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</Select>
        {fd && <Select value={fv} onChange={setFv}><option value="">(any)</option>{fvals.map((c) => <option key={c.x} value={c.x}>{c.x}</option>)}</Select>}
        <div className="ml-auto flex gap-1">{FORMS.map((f) => <button key={f} onClick={() => setForm(f)} className={`h-8 px-3 rounded-[5px] border text-[12px] ${form === f ? 'border-white text-white' : 'border-ink-600 text-mist-400 hover:text-white'}`}>{f === 'stacked' ? 'stacked bar' : f}</button>)}</div>
      </div>
      <div className="flex-1 min-h-0"><Chart cells={cells} form={form} xDim={x} /></div>
    </div>
  )
}

function Waves() {
  const [scale, setScale] = useState('week')
  const [by, setBy] = useState('folder')
  const [smooth, setSmooth] = useState(2)
  const cells = useCells(scale, by, '', '')
  const series = useMemo(() => {
    const tot: Record<string, number> = {}
    cells.forEach((c) => (tot[c.y] = (tot[c.y] || 0) + c.count))
    return Object.entries(tot).sort((a, b) => b[1] - a[1]).map(([k]) => k)
  }, [cells])
  const [hidden, setHidden] = useState<Set<string>>(new Set())
  const shown = series.filter((s) => !hidden.has(s)).slice(0, 10)
  const xs = useMemo(() => [...new Set(cells.map((c) => c.x))].sort(), [cells])
  const val = (x: string, y: string) => cells.find((c) => c.x === x && c.y === y)?.count || 0
  const smoothed = (y: string) => xs.map((_, i) => {
    const lo = Math.max(0, i - smooth), hi = Math.min(xs.length - 1, i + smooth)
    let s = 0
    for (let k = lo; k <= hi; k++) s += val(xs[k], y)
    return s / (hi - lo + 1)
  })
  const data = shown.map((y) => ({ y, v: smoothed(y) }))
  const max = Math.max(1, ...data.flatMap((d) => d.v))
  const W = Math.max(700, xs.length * 22 + 80), H = 360, L = 40, T = 10, PH = H - 60, PW = W - L - 10
  const px = (i: number) => L + (xs.length > 1 ? (i / (xs.length - 1)) * PW : PW / 2)
  return (
    <div className="h-full flex flex-col gap-3">
      <div className="flex items-center gap-3 flex-wrap text-[12.5px] text-mist-400">
        Each line is a <Select value={by} onChange={setBy}><option value="folder">folder</option><option value="tag">tag</option><option value="source">source</option></Select>
        per <Select value={scale} onChange={setScale}><option value="day">day</option><option value="week">week</option><option value="month">month</option></Select>
        <label className="flex items-center gap-2">Smoothing <input type="range" min={0} max={6} value={smooth} onChange={(e) => setSmooth(+e.target.value)} /></label>
      </div>
      <div className="flex flex-wrap gap-1.5">
        {series.slice(0, 30).map((s) => (
          <button key={s} onClick={() => setHidden((h) => { const n = new Set(h); n.has(s) ? n.delete(s) : n.add(s); return n })}
            className={`h-6 px-2 rounded-[4px] border text-[11.5px] ${hidden.has(s) ? 'border-ink-600 text-mist-400' : 'border-ink-400 text-mist-100'}`}>
            <span className="inline-block w-2 h-2 mr-1.5 rounded-full" style={{ background: hidden.has(s) ? 'var(--color-ink-500)' : PALETTE[shown.indexOf(s) % PALETTE.length] || 'var(--color-ink-300)' }} />{s}
          </button>
        ))}
      </div>
      <div className="flex-1 min-h-0 overflow-auto">
        <svg width={W} height={H}>
          {[0, 0.5, 1].map((f) => <line key={f} x1={L} x2={L + PW} y1={T + PH * (1 - f)} y2={T + PH * (1 - f)} className="stroke-ink-700" />)}
          {data.map((d, j) => (
            <path key={d.y} fillOpacity={0.08} style={{ fill: PALETTE[j % PALETTE.length], stroke: PALETTE[j % PALETTE.length] }} strokeWidth={1.6}
              d={`M${px(0)},${T + PH} ` + d.v.map((v, i) => `L${px(i)},${T + PH - (v / max) * PH}`).join(' ') + ` L${px(xs.length - 1)},${T + PH} Z`}><title>{d.y}</title></path>
          ))}
          {xs.map((x, i) => (i % Math.max(1, Math.ceil(xs.length / Math.max(2, Math.floor(PW / 80)))) === 0 ? <text key={x} x={px(i)} y={H - 30} fontSize={10} className="fill-mist-400" textAnchor="middle">{x}</text> : null))}
        </svg>
      </div>
    </div>
  )
}

export function ChartsPage() {
  const { route, go } = useApp()
  const view = route.page === 'charts' && route.view === 'waves' ? 'waves' : 'table'
  return (
    <div className="h-full flex flex-col px-7 pt-6 pb-5">
      <div className="flex items-center gap-4 mb-4">
        <h1 className="text-[20px] font-semibold text-white mr-2">Charts</h1>
        {(['table', 'waves'] as const).map((v) => <button key={v} onClick={() => go({ page: 'charts', view: v })} className={`text-[13px] ${view === v ? 'text-white' : 'text-mist-400 hover:text-white'}`}>{v === 'table' ? 'Table builder' : 'Waves'}</button>)}
      </div>
      <div className="flex-1 min-h-0">{view === 'table' ? <TableBuilder /> : <Waves />}</div>
    </div>
  )
}
