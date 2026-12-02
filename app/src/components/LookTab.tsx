import { useEffect, useState } from 'react'
import { Check } from 'lucide-react'
import { api } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { THEMES, applyTheme } from '../lib/theme'
import { Button, Input, Section, Spinner, Toggle } from './ui'

/** Settings → Look & lock. */
export function LookTab() {
  const { toast } = useApp()
  const cfg = useApi<any>('/settings')
  const lock = useApi<any>('/lock/status')
  const [hello, setHello] = useState<boolean | null>(null)
  const [cur, setCur] = useState('')
  const [pw, setPw] = useState('')
  const [pw2, setPw2] = useState('')
  const [idle, setIdle] = useState(10)
  useEffect(() => {
    api('/lock/hello').then((r) => setHello(r.available)).catch(() => setHello(false))
  }, [])
  useEffect(() => {
    if (lock.data) setIdle(lock.data.idle_min)
  }, [lock.data])
  if (!cfg.data || !lock.data) return <Spinner />
  const theme = cfg.data.theme || 'dark'
  const pick = async (k: string) => {
    applyTheme(k)
    const next = { ...cfg.data, theme: k }
    cfg.setData(next)
    try {
      await api('/settings', { method: 'PUT', body: next })
    } catch (e: any) {
      toast(e.message, 'err')
    }
  }
  const L = lock.data
  const changed = () => (lock.reload(), window.dispatchEvent(new Event('mc-lock-changed')))
  const save = async (extra: any = {}) => {
    if (pw && pw !== pw2) return toast('The two passwords are different', 'err')
    try {
      await api('/lock/setup', { body: { password: cur, new_password: pw, idle_min: idle, ...extra } })
      toast(L.enabled ? 'Lock settings saved' : 'Lock turned on')
      setPw(''), setPw2(''), setCur('')
      changed()
    } catch (e: any) {
      toast(e.message, 'err')
    }
  }
  return (
    <>
      <Section title="Theme">
        <div className="grid grid-cols-3 gap-3 max-w-[640px]">
          {THEMES.map((t) => (
            <button key={t.k} onClick={() => pick(t.k)} className={`rounded-[8px] border p-3 text-left ${theme === t.k ? 'border-white' : 'border-ink-600 hover:border-ink-400'}`}>
              <div className="h-14 rounded-[5px] mb-2 flex flex-col justify-center gap-1.5 px-3" style={{ background: t.bg, border: `1px solid ${t.line}` }}>
                <div className="h-1.5 w-16 rounded" style={{ background: t.fg }} />
                <div className="h-1.5 w-24 rounded opacity-50" style={{ background: t.fg }} />
              </div>
              <div className="flex items-center gap-1.5 text-[12.5px] text-mist-100">{theme === t.k && <Check size={13} />} {t.label}</div>
            </button>
          ))}
        </div>
      </Section>
      <Section title="App lock">
        <p className="text-[12.5px] text-mist-400 mb-3 max-w-[720px]">
          When on, Mindcorpus opens locked and locks again after a while without use. Unlock with Windows Hello (face, fingerprint or PIN) or a Mindcorpus password. Everything stays on this computer; there is no account. This locks the app window only: your data on disk is protected by your Windows sign-in, and connected AI apps and browser capture keep working while it is locked.
        </p>
        <div className="space-y-2 max-w-[520px] text-[12.5px]">
          {L.enabled && <Input type="password" value={cur} onChange={(e) => setCur(e.target.value)} placeholder="Current password (needed to change or turn off)" className="h-8 text-[12.5px]" />}
          <Input type="password" value={pw} onChange={(e) => setPw(e.target.value)} placeholder={L.enabled ? 'New password (leave empty to keep)' : 'Password (at least 6 characters)'} className="h-8 text-[12.5px]" />
          {pw && <Input type="password" value={pw2} onChange={(e) => setPw2(e.target.value)} placeholder="Password again" className="h-8 text-[12.5px]" />}
          <label className="flex items-center gap-2 text-mist-300">
            Lock after
            <input type="number" min={1} max={240} value={idle} onChange={(e) => setIdle(+e.target.value || 10)} className="w-16 h-7 bg-black border border-ink-600 rounded-[4px] px-2 text-mist-100" />
            minutes without use
          </label>
          {L.enabled && (
            <Toggle
              label={hello === false ? 'Windows Hello (not set up on this computer)' : 'Also unlock with Windows Hello'}
              on={L.hello}
              onChange={(v) => (hello === false ? toast('Set up Windows Hello in Windows Settings → Accounts → Sign-in options first', 'err') : save({ hello: v }))}
            />
          )}
          <div className="flex gap-2 pt-1">
            <Button size="sm" variant="primary" disabled={(!L.enabled && pw.length < 6) || (L.enabled && !cur)} onClick={() => save()}>{L.enabled ? 'Save' : 'Turn on lock'}</Button>
            {L.enabled && <Button size="sm" variant="outline" onClick={() => api('/lock/lock', { method: 'POST' }).then(changed)}>Lock now</Button>}
            {L.enabled && (
              <Button size="sm" variant="outline" disabled={!cur} onClick={() => api('/lock/disable', { body: { password: cur } }).then(() => (toast('Lock turned off'), setCur(''), changed())).catch((e) => toast(e.message, 'err'))}>
                Turn off lock
              </Button>
            )}
          </div>
          {L.enabled && <div className="text-mist-400">Lock is on{L.hello ? ', with Windows Hello' : ''}. After 5 wrong passwords, unlocking pauses for 30 seconds (longer after more).</div>}
        </div>
      </Section>
    </>
  )
}
