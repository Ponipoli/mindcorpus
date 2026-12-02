import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { Lock, Fingerprint } from 'lucide-react'
import { api } from '../lib/api'

type St = { enabled: boolean; locked: boolean; hello: boolean; idle_min: number }

/**
 * Shows only the unlock screen while the app is locked. The locked state is kept by the backend,
 * so reloading the window does not get around it. Locks again after the idle time set in Settings.
 */
export function LockGate({ children }: { children: ReactNode }) {
  const [st, setSt] = useState<St | null>(null)
  const last = useRef(Date.now())
  const load = useCallback(() => api<St>('/lock/status').then(setSt).catch(() => setSt((s) => s ?? { enabled: false, locked: false, hello: false, idle_min: 10 })), [])
  useEffect(() => {
    load()
    const t = setInterval(load, 15000)
    return () => clearInterval(t)
  }, [load])
  // inactivity
  useEffect(() => {
    const bump = () => (last.current = Date.now())
    const evs = ['mousemove', 'mousedown', 'keydown', 'wheel', 'touchstart'] as const
    evs.forEach((e) => window.addEventListener(e, bump, { passive: true }))
    const t = setInterval(() => {
      if (st?.enabled && !st.locked && Date.now() - last.current > st.idle_min * 60000) {
        api<St>('/lock/lock', { method: 'POST' }).then(setSt).catch(() => {})
      }
    }, 5000)
    return () => {
      evs.forEach((e) => window.removeEventListener(e, bump))
      clearInterval(t)
    }
  }, [st])
  // anyone else (another window, Settings → Lock now) can lock; listen for it
  useEffect(() => {
    const f = () => load()
    window.addEventListener('mc-lock-changed', f)
    return () => window.removeEventListener('mc-lock-changed', f)
  }, [load])

  if (!st) return <div className="h-full bg-black" />
  if (st.locked) return <LockScreen st={st} onUnlocked={(s) => ((last.current = Date.now()), setSt(s))} />
  return <>{children}</>
}

function LockScreen({ st, onUnlocked }: { st: St; onUnlocked: (s: St) => void }) {
  const [pw, setPw] = useState('')
  const [err, setErr] = useState('')
  const [busy, setBusy] = useState(false)
  const inp = useRef<HTMLInputElement>(null)
  const tried = useRef(false)
  const unlock = async (body: any) => {
    setBusy(true)
    setErr('')
    try {
      onUnlocked(await api<St>('/lock/unlock', { body }))
    } catch (e: any) {
      setErr(body.hello ? (e.message === 'not unlocked' ? 'Windows Hello did not confirm. Try again or use your password.' : e.message) : e.message === 'not unlocked' ? 'Wrong password' : e.message)
      setPw('')
      setTimeout(() => inp.current?.focus(), 30)
    } finally {
      setBusy(false)
    }
  }
  useEffect(() => {
    // offer Windows Hello straight away, once
    if (st.hello && !tried.current) {
      tried.current = true
      unlock({ hello: true })
    } else inp.current?.focus()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  return (
    <div className="h-full flex items-center justify-center bg-black">
      <div className="w-[340px] text-center">
        <Lock size={26} className="mx-auto text-mist-300" />
        <div className="mt-3 text-white text-[18px]"><b className="font-semibold">mind</b>corpus is locked</div>
        <div className="text-[12.5px] text-mist-400 mt-1 mb-5">{st.hello ? 'Use Windows Hello or your Mindcorpus password.' : 'Type your Mindcorpus password.'}</div>
        {st.hello && (
          <button disabled={busy} onClick={() => unlock({ hello: true })} className="w-full h-10 mb-3 rounded-[6px] bg-white text-black text-[13px] font-medium inline-flex items-center justify-center gap-2 disabled:opacity-60">
            <Fingerprint size={16} /> {busy ? 'Waiting for Windows Hello…' : 'Unlock with Windows Hello'}
          </button>
        )}
        <form onSubmit={(e) => (e.preventDefault(), pw && unlock({ password: pw }))} className="flex gap-2">
          <input ref={inp} type="password" value={pw} onChange={(e) => setPw(e.target.value)} placeholder="Password" autoComplete="current-password"
            className="flex-1 h-10 bg-ink-900 border border-ink-600 rounded-[6px] px-3 text-[13px] text-mist-100 outline-none focus:border-ink-400" />
          <button type="submit" disabled={busy || !pw} className="h-10 px-4 rounded-[6px] border border-ink-500 text-[13px] text-mist-100 disabled:opacity-50">Unlock</button>
        </form>
        {err && <div className="mt-3 text-[12.5px] text-bad-fg">{err}</div>}
        <div className="mt-8 text-[11px] text-mist-500">Locked after {st.idle_min} minute{st.idle_min === 1 ? "" : "s"} without use. Connected AI apps and browser capture keep working while locked.</div>
      </div>
    </div>
  )
}
