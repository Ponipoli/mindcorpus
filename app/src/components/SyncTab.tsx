import { useEffect, useState } from 'react'
import { api, pickFolder } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { ago } from '../lib/format'
import { Button, Input, Section, Spinner, Toggle } from './ui'

/** Settings → Sync: set up, pair, restore, status. */
export function SyncTab() {
  const { toast, refreshStats } = useApp()
  const st = useApi<any>('/sync/status')
  const [mode, setMode] = useState<'' | 'setup' | 'join' | 'restore'>('')
  const [folder, setFolder] = useState('')
  const [pass, setPass] = useState('')
  const [pass2, setPass2] = useState('')
  const [phrase, setPhrase] = useState('')
  const [words, setWords] = useState('')
  const [pair, setPair] = useState<any>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    const t = setInterval(st.reload, 5000)
    return () => clearInterval(t)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  const d = st.data
  if (!d) return <Spinner />
  const run = async (f: () => Promise<any>) => {
    setBusy(true)
    try {
      await f()
    } catch (e: any) {
      toast(e.message, 'err')
    } finally {
      setBusy(false)
      st.reload()
    }
  }
  const pick = async () => {
    const f = await pickFolder()
    if (f) setFolder(f)
  }
  const folderRow = (
    <div className="flex gap-2 items-center">
      <Input value={folder} onChange={(e) => setFolder(e.target.value)} placeholder="Sync folder, e.g. C:\Users\you\OneDrive" className="flex-1 h-8 text-[12.5px]" />
      <Button size="sm" variant="outline" onClick={pick}>Choose…</Button>
    </div>
  )
  const setup = () => {
    if (pass !== pass2) return toast('The two passphrases are different', 'err')
    run(async () => {
      const r = await api('/sync/setup', { body: { folder, passphrase: pass } })
      setWords(r.recovery_words)
      setPass('')
      setPass2('')
      setMode('')
    })
  }
  const configured = d.key_present && d.folder
  return (
    <>
      <Section title="Encrypted sync">
        <p className="text-[12.5px] text-mist-400 mb-3">
          Keeps your brain the same on several Windows computers through a folder you already sync (OneDrive, Dropbox, iCloud Drive, Proton Drive, a USB stick). Everything written there is encrypted with AES-256-GCM first; the cloud service only sees unreadable files. Your passphrase and recovery words never go into the folder. Sync never deletes an entry: deletions travel as flags, and every version is kept.
        </p>
        {configured ? (
          <div className="space-y-2 text-[12.5px]">
            <Toggle label={d.enabled ? 'Sync is on' : 'Sync is off (nothing new is written; nothing was deleted)'} on={d.enabled} onChange={(v) => run(() => api('/sync/enable', { body: { enabled: v } }))} />
            <div className="text-mist-300">Folder: <span className="font-mono text-[11.5px]">{d.sync_dir}</span>{!d.vault_present && <span className="text-bad-fg"> · not reachable</span>}</div>
            <div className="text-mist-300">This computer: <span className="font-mono">{d.machine}</span> · {d.patches_mine} patch files written · {d.patches_applied} applied from {d.other_machines} other computer{d.other_machines === 1 ? '' : 's'}</div>
            <div className="text-mist-400">Last sent {d.last_export ? ago(d.last_export) : 'never'} · last checked {d.last_import ? ago(d.last_import) : 'never'} · checks every 30 s</div>
            {d.last_error && <div className="text-bad-fg">{d.last_error}</div>}
            <div className="flex gap-2 pt-1 flex-wrap">
              <Button size="sm" variant="outline" disabled={busy || !d.enabled} onClick={() => run(async () => { const r = await api('/sync/now', { method: 'POST' }); toast(`Sent ${r.sent}, received ${r.received}`); refreshStats() })}>Sync now</Button>
              <Button size="sm" variant="outline" disabled={busy} onClick={() => run(async () => setPair(await api('/sync/pair/start', { method: 'POST' })))}>Add another computer</Button>
              <Button size="sm" variant="outline" disabled={busy} onClick={() => confirm('Show the 24 recovery words on screen? Anyone who sees them can read your synced brain.') && run(async () => setWords((await api('/sync/words', { method: 'POST' })).recovery_words))}>Show recovery words</Button>
            </div>
            {pair && (
              <div className="mt-2 p-3 rounded-[6px] border border-ok-line bg-ok-bg">
                <div className="text-mist-300 mb-1">On the other computer: Settings → Sync → “Join with a pairing phrase”, choose the same folder, and type:</div>
                <div className="font-mono text-[17px] text-white tracking-wide">{pair.phrase}</div>
                <div className="text-mist-400 mt-1">Works once, until {new Date(pair.expires_at).toLocaleTimeString()}. Wait until your sync service has copied the folder to the other computer.</div>
              </div>
            )}
          </div>
        ) : (
          <div className="space-y-3">
            <div className="flex gap-2 flex-wrap">
              <Button size="sm" variant={mode === 'setup' ? 'primary' : 'outline'} onClick={() => setMode('setup')}>Set up on this computer</Button>
              <Button size="sm" variant={mode === 'join' ? 'primary' : 'outline'} onClick={() => setMode('join')}>Join with a pairing phrase</Button>
              <Button size="sm" variant={mode === 'restore' ? 'primary' : 'outline'} onClick={() => setMode('restore')}>Restore from recovery kit</Button>
            </div>
            {mode === 'setup' && (
              <div className="space-y-2 max-w-[620px]">
                <div className="text-[12px] text-mist-400">First computer only. Pick the folder and a passphrase of at least 12 characters (it can also restore your data later).</div>
                {folderRow}
                <Input type="password" value={pass} onChange={(e) => setPass(e.target.value)} placeholder="Passphrase" className="h-8 text-[12.5px]" />
                <Input type="password" value={pass2} onChange={(e) => setPass2(e.target.value)} placeholder="Passphrase again" className="h-8 text-[12.5px]" />
                <Button size="sm" variant="primary" disabled={busy || !folder || pass.length < 12} onClick={setup}>{busy ? 'Setting up…' : 'Turn on sync'}</Button>
              </div>
            )}
            {mode === 'join' && (
              <div className="space-y-2 max-w-[620px]">
                <div className="text-[12px] text-mist-400">On the computer that already syncs, press “Add another computer” and type its 6 words here. Pick the same folder, as synced to this computer.</div>
                {folderRow}
                <Input value={phrase} onChange={(e) => setPhrase(e.target.value)} placeholder="six words from the other computer" className="h-8 text-[12.5px] font-mono" />
                <Button size="sm" variant="primary" disabled={busy || !folder || phrase.trim().split(/\s+/).length !== 6}
                  onClick={() => run(async () => { const r = await api('/sync/pair/join', { body: { folder, phrase } }); toast(`Paired. ${r.applied} entries and notes brought in.`); setPhrase(''); setMode(''); refreshStats() })}>
                  {busy ? 'Pairing…' : 'Pair'}
                </Button>
              </div>
            )}
            {mode === 'restore' && (
              <div className="space-y-2 max-w-[620px]">
                <div className="text-[12px] text-mist-400">A new or wiped computer: type your 24 recovery words (or your sync passphrase) and pick the sync folder. Everything in it is decrypted and brought back.</div>
                {folderRow}
                <textarea value={phrase} onChange={(e) => setPhrase(e.target.value)} placeholder="24 recovery words, or the passphrase" className="w-full h-20 bg-black border border-ink-600 rounded-[5px] p-2 text-[12.5px] text-mist-100 font-mono" />
                <Button size="sm" variant="primary" disabled={busy || !folder || !phrase.trim()}
                  onClick={() => run(async () => { const r = await api('/sync/restore', { body: { folder, secret: phrase } }); toast(`Restored ${r.applied} entries and notes`); setPhrase(''); setMode(''); refreshStats() })}>
                  {busy ? 'Restoring…' : 'Restore'}
                </Button>
              </div>
            )}
          </div>
        )}
      </Section>
      {words && (
        <Section title="Your recovery kit">
          <div className="p-3 rounded-[6px] border border-warn-line bg-warn-bg">
            <div className="text-[12.5px] text-warn-fg mb-2">Write these 24 words down and keep them somewhere safe and offline. With them and the sync folder, your whole brain can be restored on a new computer. Anyone who has them can read it. They are not shown again unless you ask.</div>
            <ol className="grid grid-cols-4 gap-x-4 gap-y-1 font-mono text-[13px] text-white">{words.split(' ').map((w, i) => <li key={i}><span className="text-mist-400 mr-1.5">{i + 1}.</span>{w}</li>)}</ol>
            <Button size="sm" variant="outline" className="mt-3" onClick={() => setWords('')}>I have written them down</Button>
          </div>
        </Section>
      )}
    </>
  )
}
