import { useEffect, useState } from 'react'
import { Cpu, Globe, ShieldCheck, Bot, Undo2, Database, X, Palette, Sparkles, RefreshCw, type LucideIcon } from 'lucide-react'
import { api, pickFile, pickFolder } from '../lib/api'
import { useApp, useApi } from '../lib/store'
import { ago, fmtDate, num } from '../lib/format'
import { SyncTab } from '../components/SyncTab'
import { LookTab } from '../components/LookTab'
import { Badge, Button, Card, Input, Section, Select, Spinner, Stat, Toggle } from '../components/ui'

type SettingsTab = { k: string; label: string; icon: LucideIcon; desc: string }
/** Grouped settings menu (Linear style): each group has a heading, each page a title and one-line description. */
const GROUPS: { label: string; tabs: SettingsTab[] }[] = [
  {
    label: 'App',
    tabs: [
      { k: 'look', label: 'Look & lock', icon: Palette, desc: 'Theme, and locking the app with a password or Windows Hello.' },
      { k: 'privacy', label: 'Privacy', icon: ShieldCheck, desc: 'What leaves this computer, and a list of every request that did.' },
    ],
  },
  {
    label: 'AI',
    tabs: [
      { k: 'ai', label: 'AI models', icon: Sparkles, desc: 'Which AI answers questions and reads entries, and what it may see.' },
      { k: 'organizer', label: 'Organizer agent', icon: Bot, desc: 'Tags and folders the AI suggests, and everything it changed.' },
    ],
  },
  {
    label: 'Your data',
    tabs: [
      { k: 'indexing', label: 'Indexing', icon: Cpu, desc: 'How files are read, how fast, and what is left out.' },
      { k: 'extras', label: 'Capture & proofs', icon: Globe, desc: 'Browser capture, quick notes and timestamp proofs.' },
      { k: 'sync', label: 'Sync', icon: RefreshCw, desc: 'End-to-end encrypted sync between your computers through a folder you choose.' },
      { k: 'data', label: 'Backup & export', icon: Database, desc: 'Automatic backups, restoring them, and exporting everything.' },
    ],
  },
]
const ALL_TABS = GROUPS.flatMap((g) => g.tabs)

export function SettingsPage() {
  const { route, go } = useApp()
  const k = (route.page === 'settings' && route.tab) || 'ai'
  const tab = ALL_TABS.find((t) => t.k === k) || ALL_TABS[0]
  return (
    <div className="absolute inset-0 flex">
      <aside className="w-[220px] shrink-0 border-r border-ink-800 overflow-y-auto px-2.5 py-6">
        <div className="px-2 mb-4 text-[15px] font-medium text-white">Settings</div>
        {GROUPS.map((g) => (
          <div key={g.label} className="mb-4">
            <div className="px-2 h-6 flex items-center text-[11px] font-medium text-mist-500">{g.label}</div>
            <div className="space-y-px">
              {g.tabs.map((t) => {
                const I = t.icon
                const on = t.k === tab.k
                return (
                  <button key={t.k} onClick={() => go({ page: 'settings', tab: t.k })}
                    className={`w-full h-[30px] flex items-center gap-2.5 px-2 rounded-[6px] text-[13px] text-left transition-colors ${on ? 'bg-ink-800 text-white font-medium' : 'text-mist-400 hover:bg-ink-900 hover:text-mist-100'}`}>
                    <I size={15} strokeWidth={1.75} className={on ? 'text-white' : 'text-mist-500'} />
                    <span className="truncate">{t.label}</span>
                  </button>
                )
              })}
            </div>
          </div>
        ))}
      </aside>
      <div className="flex-1 overflow-y-auto">
        <div className="settings-body max-w-[780px] mx-auto px-10 pt-9 pb-16">
          <h1 className="text-[22px] font-medium tracking-[-0.015em] text-white">{tab.label}</h1>
          <p className="mt-1 mb-7 pb-6 border-b border-ink-800 text-[13px] text-mist-400">{tab.desc}</p>
          {tab.k === 'ai' && <AiTab />}
          {tab.k === 'indexing' && <IndexingTab />}
          {tab.k === 'organizer' && <OrganizerTab />}
          {tab.k === 'extras' && <ExtrasTab />}
          {tab.k === 'sync' && <SyncTab />}
          {tab.k === 'look' && <LookTab />}
          {tab.k === 'privacy' && <PrivacyTab />}
          {tab.k === 'data' && <DataTab />}
        </div>
      </div>
    </div>
  )
}

function useConfig() {
  const { toast } = useApp()
  const s = useApi<any>('/settings')
  const [cfg, setCfg] = useState<any>(null)
  useEffect(() => {
    if (s.data) setCfg(s.data)
  }, [s.data])
  const save = async (patch: any) => {
    const next = { ...cfg, ...patch }
    setCfg(next)
    await api('/settings', { method: 'PUT', body: next })
    toast('Saved')
  }
  return { cfg, save }
}

const PROVIDER_CHOICES = [
  { k: 'auto', label: 'Detect from key' },
  { k: 'anthropic', label: 'Anthropic' },
  { k: 'openai', label: 'OpenAI' },
  { k: 'gemini', label: 'Google Gemini' },
  { k: 'openrouter', label: 'OpenRouter' },
  { k: 'groq', label: 'Groq' },
  { k: 'xai', label: 'xAI' },
  { k: 'deepseek', label: 'DeepSeek' },
  { k: 'mistral', label: 'Mistral' },
  { k: 'openai_compat', label: 'Other (OpenAI-compatible URL)' },
]

function AiTab() {
  const { cfg, save } = useConfig()
  const info = useApi<any>('/ai')
  const { toast, status, stats } = useApp()
  const [key, setKey] = useState('')
  const [provider, setProvider] = useState('auto')
  const [url, setUrl] = useState('')
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState('')
  const [models, setModels] = useState<string[]>([])
  const [test, setTest] = useState<any>(null)
  const [replacing, setReplacing] = useState(false)
  const connected = info.data?.ready && !replacing

  useEffect(() => {
    if (info.data?.ready) api<any>('/ai/models').then((r) => setModels(r.models || [])).catch(() => {})
  }, [info.data?.ready, info.data?.provider])

  if (!cfg || !info.data) return <Spinner />

  const connect = async () => {
    setBusy(true)
    setErr('')
    setTest(null)
    try {
      const r = await api<any>('/ai/connect', { body: { key, provider, compat_url: url } })
      setModels(r.models || [])
      setKey('')
      setReplacing(false)
      info.reload()
      toast(`Connected to ${r.label}`)
    } catch (e: any) {
      setErr(e.message)
    } finally {
      setBusy(false)
    }
  }
  const runTest = async () => {
    setTest({ running: true })
    setTest(await api<any>('/ai/test', { method: 'POST' }))
  }
  const modelSelect = (value: string, field: 'chat_model' | 'process_model') => (
    <Select value={value} onChange={async (e) => { await save({ [field]: e.target.value }); info.reload() }} className="w-72">
      {!models.includes(value) && value && <option value={value}>{value}</option>}
      {models.map((m) => <option key={m} value={m}>{m}</option>)}
    </Select>
  )

  return (
    <>
      <Section title="Your AI">
        <Card className="p-5">
          {connected ? (
            <div className="space-y-3">
              <div className="flex items-center gap-3">
                <span className="h-2 w-2 rounded-full bg-white" />
                <span className="text-white text-[14px]">{info.data.label}</span>
                <span className="text-mist-400">key in the system keychain</span>
                <div className="ml-auto flex gap-2">
                  <Button size="sm" variant="outline" onClick={runTest}>Test</Button>
                  <Button size="sm" variant="ghost" onClick={() => setReplacing(true)}>Use a different key</Button>
                  <Button size="sm" variant="ghost" onClick={async () => { await api('/ai/disconnect', { method: 'POST' }); info.reload(); setModels([]) }}>Disconnect</Button>
                </div>
              </div>
              <div className="flex items-center gap-3"><span className="w-40 text-mist-300">Chat model</span>{modelSelect(info.data.chatModel, 'chat_model')}</div>
              <div className="flex items-center gap-3"><span className="w-40 text-mist-300">Extraction model</span>{modelSelect(info.data.processModel, 'process_model')}</div>
              {test && (
                <div className="text-[12px] text-mist-300">
                  {test.running ? <Spinner /> : test.ok ? <>Answered “{test.reply}” in {(test.ms / 1000).toFixed(1)} s.</> : <span className="text-bad-fg">{test.error}</span>}
                </div>
              )}
              <div className="text-[12px] text-mist-400 leading-relaxed">When you ask a question, only the passages found for it (about 12 short excerpts) are sent to {info.data.label}. Every request is listed under Privacy.</div>
            </div>
          ) : (
            <div className="space-y-3">
              <div className="text-mist-200">Paste an API key. Mindcorpus works out which provider it belongs to and starts with its cheapest model (for Claude: Haiku). You can switch to a bigger model afterwards.</div>
              <div className="flex gap-2">
                <Input type="password" value={key} onChange={(e) => setKey(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && key && connect()} placeholder="sk-ant-…  sk-…  AIza…  gsk_…  xai-…" className="flex-1 font-mono" autoFocus />
                <Select value={provider} onChange={(e) => setProvider(e.target.value)} className="h-8.5">
                  {PROVIDER_CHOICES.map((p) => <option key={p.k} value={p.k}>{p.label}</option>)}
                </Select>
                <Button variant="primary" disabled={busy || (!key && provider !== 'openai_compat')} onClick={connect}>{busy ? <Spinner /> : 'Connect'}</Button>
                {replacing && <Button variant="ghost" onClick={() => setReplacing(false)}>Cancel</Button>}
              </div>
              {provider === 'openai_compat' && <Input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="Server URL, e.g. https://api.together.xyz/v1" className="w-full" />}
              {err && <div className="text-[12px] text-bad-fg">{err}</div>}
              <div className="text-[12px] text-mist-400 leading-relaxed">Anthropic, OpenAI, Google Gemini, OpenRouter, Groq, xAI, DeepSeek, Mistral, or any OpenAI-compatible server. The key is checked with the provider, then stored in the system keychain (Windows Credential Manager, macOS Keychain or GNOME Keyring), not in Mindcorpus files.</div>
            </div>
          )}
        </Card>
      </Section>

      <Section title="Memory extraction">
        <Card className="p-5 space-y-2">
          <Toggle
            on={cfg.allow_cloud_processing && cfg.ai_processing}
            onChange={(v) => save({ allow_cloud_processing: v, ai_processing: true })}
            label={<>Read every item with {info.data.ready ? info.data.label : 'your AI'} to pull out summaries, ideas, decisions and tasks</>}
          />
          <div className="text-[12px] text-mist-400 leading-relaxed">
            Off by default, because it sends the full text of each item to the provider once ({num(status?.pendingAi ?? 0)} items waiting, {num(stats?.words ?? 0)} words in total). It uses the extraction model above. Search, the brain and chat work without it.
          </div>
        </Card>
      </Section>

      <LearnedNotes />

      <LocalAis />

      <Section title="Search index">
        <Card className="p-5 text-[12.5px] text-mist-300 leading-relaxed">
          Built in: a small embedding model (bge-small) runs on this computer, so finding passages never uploads your archive. {stats && stats.chunks ? `${Math.round((100 * (stats.embedded || 0)) / stats.chunks)}% indexed.` : ''}
        </Card>
      </Section>

      <Section title="Performance">
        <Card className="p-5 space-y-2">
          <div className="flex items-center gap-3">
            <span className="w-40 text-mist-300">Background load</span>
            <Select value={cfg.power_mode} onChange={(e) => save({ power_mode: e.target.value })}>
              <option value="low">Low impact (recommended)</option>
              <option value="balanced">Balanced (faster indexing)</option>
            </Select>
          </div>
          <div className="text-[12px] text-mist-400 leading-relaxed">Low impact: indexing uses at most 2 CPU threads and pauses between batches, and the brain draws at 30 fps only while turning (nothing when still). Balanced: shorter pauses and 60 fps.</div>
        </Card>
      </Section>
    </>
  )
}

/** Let Claude Code, Codex, Cursor and Antigravity read the brain (MCP) at the start of every task. */
function LocalAis() {
  const { toast } = useApp()
  const info = useApi<any>('/local-ais')
  const [busy, setBusy] = useState<string | null>(null)
  const [showRule, setShowRule] = useState(false)
  const act = async (id: string, action: 'connect' | 'disconnect') => {
    setBusy(id)
    try {
      const r = await api(`/local-ais/${id}/${action}`, { body: {} })
      info.setData({ ...info.data, ...r })
      toast(action === 'connect' ? 'Connected. Start a new chat in that app.' : 'Disconnected')
    } catch (e: any) { toast(e.message, 'err') } finally { setBusy(null) }
  }
  const apps: any[] = info.data?.apps || []
  return (
    <Section title="Other AI apps on this computer">
      <Card className="p-5">
        <div className="text-[12px] text-mist-400 leading-relaxed mb-3">
          Connected apps check the brain at the start of every new task: what you prefer, what you already built that relates to it, and the folders where that code lives, so they can reuse it instead of starting over.
          They can search and read the brain and files in your earlier project folders, but they cannot change anything. Private files (.env, keys, credential folders) are never shared.
          What they read is sent to that app's AI provider, and every lookup is listed under Privacy.
        </div>
        {!info.data ? <Spinner /> : apps.map((a) => (
          <div key={a.id} className="flex items-start gap-3 py-2.5 border-b border-ink-800 last:border-0">
            <span className="mt-[6px] h-[6px] w-[6px] rounded-full shrink-0" style={{ background: a.connected ? 'var(--color-white)' : 'var(--color-ink-500)' }} />
            <div className="flex-1 min-w-0">
              <div className="text-[13px] text-mist-100">{a.name} <span className="text-[11.5px] text-mist-500">{!a.installed ? '· not found on this computer' : a.connected ? '· connected' : ''}</span></div>
              <div className="text-[11px] text-mist-500 mt-0.5">{a.connected ? a.note : `Changes ${a.files.map((f: string) => f.replace(/^[A-Z]:\\Users\\[^\\]+/i, '~')).join(', ')} (backed up first)`}</div>
            </div>
            {a.installed && (
              a.connected
                ? <Button size="sm" variant="ghost" disabled={busy === a.id} onClick={() => act(a.id, 'disconnect')}>Disconnect</Button>
                : <Button size="sm" variant="outline" disabled={busy === a.id} onClick={() => act(a.id, 'connect')}>{busy === a.id ? 'Connecting…' : 'Connect'}</Button>
            )}
          </div>
        ))}
        <button onClick={() => setShowRule(!showRule)} className="mt-3 text-[12px] text-mist-400 hover:text-white">{showRule ? 'Hide' : 'Show'} the instruction added to each app</button>
        {showRule && <pre className="mt-2 whitespace-pre-wrap text-[11.5px] text-mist-300 bg-ink-850 border border-ink-800 rounded-[5px] p-3">{info.data?.rule}</pre>}
      </Card>
    </Section>
  )
}

/** Notes the chat AI wrote about the user with its `remember` tool. */
function LearnedNotes() {
  const { toast } = useApp()
  const notes = useApi<any[]>('/notes')
  const [showOld, setShowOld] = useState(false)
  const all = notes.data || []
  const active = all.filter((n) => n.status === 'active')
  const old = all.filter((n) => n.status !== 'active')
  const set = async (id: number, status: string) => {
    try { await api(`/notes/${id}`, { body: { status } }); notes.reload() } catch (e: any) { toast(e.message, 'err') }
  }
  const row = (n: any) => (
    <div key={n.id} className={`group flex items-start gap-3 py-2 border-b border-ink-800 last:border-0 ${n.status !== 'active' ? 'opacity-50' : ''}`}>
      <span className="w-20 shrink-0 text-[11px] uppercase tracking-[0.08em] text-mist-500 pt-[2px]">{n.kind}</span>
      <div className="flex-1 min-w-0">
        <div className="text-[13px] text-mist-200">{n.text}</div>
        <div className="text-[11px] text-mist-500 mt-0.5">
          {n.origin === 'user_stated' ? <span className="text-mist-300">you said “{n.evidence}”</span> : <span className="italic">AI's inference</span>} · {ago(n.updated_at)}{n.status !== 'active' ? ` · ${n.status}` : ''}
        </div>
      </div>
      {n.status === 'active'
        ? <button onClick={() => set(n.id, 'outdated')} className="shrink-0 text-[12px] text-mist-400 hover:text-white opacity-0 group-hover:opacity-100">Forget</button>
        : <button onClick={() => set(n.id, 'active')} className="shrink-0 text-[12px] text-mist-400 hover:text-white opacity-0 group-hover:opacity-100">Restore</button>}
    </div>
  )
  return (
    <Section title="What the AI has learned about you">
      <Card className="p-5">
        <div className="text-[12px] text-mist-400 leading-relaxed mb-3">
          While chatting, the AI can save notes about you (preferences, goals, facts) and use them in later chats. It can also reorganise projects and items, but only when you ask. Every change is listed under Organizer agent with Undo; it cannot delete anything.
        </div>
        {notes.loading && !notes.data ? <Spinner /> : active.length === 0 ? <div className="text-[12.5px] text-mist-500">Nothing yet.</div> : active.map(row)}
        {old.length > 0 && (
          <div className="mt-3">
            <button onClick={() => setShowOld(!showOld)} className="text-[12px] text-mist-400 hover:text-white">{showOld ? 'Hide' : 'Show'} {old.length} forgotten</button>
            {showOld && <div className="mt-2">{old.map(row)}</div>}
          </div>
        )}
      </Card>
    </Section>
  )
}

function IndexingTab() {
  const { cfg, save } = useConfig()
  const [ex, setEx] = useState('')
  if (!cfg) return <Spinner />
  return (
    <>
      <Section title="What to index in folders">
        <Card className="p-4 space-y-2">
          <Toggle on={cfg.index_code} onChange={(v) => save({ index_code: v })} label="Also index source code files (.ts, .rs, .py …) — documentation and Markdown are always indexed" />
          <div className="flex items-center justify-between">
            <span className="text-[12.5px] text-mist-300">Skip files larger than</span>
            <div className="flex items-center gap-2"><Input type="number" value={cfg.max_file_mb} onChange={(e) => save({ max_file_mb: Number(e.target.value) || 20 })} className="w-20" /> MB</div>
          </div>
        </Card>
      </Section>
      <Section title="Excluded folders">
        <Card className="p-4">
          <div className="text-[12px] text-mist-400 mb-2">Paths (or folder names) that are never read. Dependency and build folders (node_modules, .git, target, dist…) and hidden folders are always skipped.</div>
          <div className="space-y-1 mb-2">
            {cfg.excludes.map((e: string) => (
              <div key={e} className="flex items-center gap-2 font-mono text-[12px] text-mist-200">{e}<button onClick={() => save({ excludes: cfg.excludes.filter((x: string) => x !== e) })} className="text-mist-400 hover:text-rose-300"><X size={12} /></button></div>
            ))}
          </div>
          <div className="flex gap-2">
            <Input value={ex} onChange={(e) => setEx(e.target.value)} placeholder="C:\Users\me\Private  or  private-notes" className="w-96" />
            <Button size="sm" variant="outline" disabled={!ex.trim()} onClick={() => (save({ excludes: [...cfg.excludes, ex.trim()] }), setEx(''))}>Exclude</Button>
            <Button size="sm" variant="ghost" onClick={async () => { const p = await pickFolder(); if (p) save({ excludes: [...cfg.excludes, p] }) }}>Pick folder…</Button>
          </div>
        </Card>
      </Section>
      <Section title="Quick capture">
        <Card className="p-4 flex items-center gap-3">
          <span className="text-mist-300 text-[12.5px]">Global shortcut</span>
          <Input value={cfg.capture_shortcut} onChange={(e) => save({ capture_shortcut: e.target.value })} className="w-72" />
          <span className="text-[11.5px] text-mist-400">applies after restart</span>
        </Card>
      </Section>
    </>
  )
}

function OrganizerTab() {
  const { cfg, save } = useConfig()
  const { toast, status } = useApp()
  const audit = useApi<any[]>('/audit')
  const proposals = useApi<any[]>('/proposals')
  const [running, setRunning] = useState(false)
  if (!cfg) return <Spinner />
  const run = async () => {
    setRunning(true)
    try {
      const r = await api<any>('/agent/run', { body: {} })
      toast(`Organizer: ${r.projectsCreated} projects created, ${r.assigned} items assigned, ${r.duplicatesProposed} duplicates found, ${r.projectsPaused} projects marked unfinished`)
      audit.reload()
      proposals.reload()
    } finally {
      setRunning(false)
    }
  }
  return (
    <>
      <Section title="Autonomous organization" right={<Button size="sm" variant="primary" onClick={run} disabled={running}>{running ? <Spinner /> : <Bot size={13} />} Run now</Button>}>
        <Card className="p-4 space-y-2">
          <Toggle on={cfg.agent_enabled} onChange={(v) => save({ agent_enabled: v })} label="Periodically organize new information" />
          <Toggle on={cfg.agent_auto_apply} onChange={(v) => save({ agent_auto_apply: v })} label="Apply metadata changes automatically (project assignments, new projects, status) — always undoable" />
          <div className="flex items-center justify-between"><span className="text-[12.5px] text-mist-300">Run every</span><div className="flex items-center gap-2"><Input type="number" value={cfg.agent_interval_min} onChange={(e) => save({ agent_interval_min: Number(e.target.value) || 30 })} className="w-20" /> minutes</div></div>
          <div className="text-[12px] text-mist-400">The organizer creates projects named in several items, assigns unsorted items that closely match a project, flags near-duplicates, marks projects with no activity for 60 days as unfinished, and refreshes project summaries. It never deletes, rewrites or moves your data without approval. Status: {status?.agent}</div>
        </Card>
      </Section>
      <Section title={`Waiting for your approval (${proposals.data?.length ?? 0})`}>
        {proposals.data?.length === 0 && <div className="text-mist-400 text-[12.5px]">Nothing to approve.</div>}
        <div className="space-y-1.5">
          {proposals.data?.map((p) => (
            <Card key={p.id} className="p-3 flex items-center gap-3">
              <Badge color={p.kind === 'delete_duplicate' ? '#f87171' : '#a78bfa'}>{p.kind === 'delete_duplicate' ? 'remove duplicate' : 'create project'}</Badge>
              <div className="flex-1 min-w-0 text-[12.5px] text-mist-200 truncate">
                {p.kind === 'delete_duplicate' ? <>Remove <b>{p.payload.remove_title}</b> — keep <b>{p.payload.keep_title}</b></> : <>Create project <b>{p.payload.name}</b></>}
                <span className="text-mist-400"> · {p.reason}</span>
              </div>
              <Button size="sm" variant="outline" onClick={async () => (await api(`/proposals/${p.id}`, { body: { accept: true } }), proposals.reload(), audit.reload())}>Approve</Button>
              <Button size="sm" variant="ghost" onClick={async () => (await api(`/proposals/${p.id}`, { body: { accept: false } }), proposals.reload())}>Dismiss</Button>
            </Card>
          ))}
        </div>
      </Section>
      <Section title="Audit history">
        <div className="space-y-1">
          {audit.data?.slice(0, 200).map((a) => (
            <div key={a.id} className={`flex items-center gap-3 rounded-[5px] px-3 py-1.5 text-[12.5px] ${a.undone ? 'opacity-45' : 'hover:bg-white/[0.03]'}`}>
              <span className="w-16 text-mist-400 shrink-0">{ago(a.ts)}</span>
              <Badge color={a.actor === 'agent' ? '#a78bfa' : a.actor === 'user' ? '#3ee6d4' : undefined}>{a.actor}</Badge>
              <span className="text-mist-200">{a.action.replace(/_/g, ' ')}</span>
              <span className="text-mist-400 font-mono text-[11px]">{a.target}</span>
              <span className="text-mist-400 truncate flex-1">{a.reason}</span>
              {!a.undone && ['set_record_project', 'set_project_status', 'rename_project', 'create_project', 'merge_projects', 'create_note', 'update_note', 'set_memory_status'].includes(a.action) && (
                <Button size="sm" variant="ghost" onClick={async () => { try { await api(`/audit/${a.id}/undo`, { body: {} }); toast('Undone'); audit.reload() } catch (e: any) { toast(e.message, 'err') } }}><Undo2 size={12} /> Undo</Button>
              )}
              {a.undone && <span className="text-[11px] text-mist-400">undone</span>}
            </div>
          ))}
        </div>
      </Section>
    </>
  )
}

function PrivacyTab() {
  const pv = useApi<any>('/privacy')
  const d = pv.data
  if (!d) return <Spinner />
  return (
    <>
      <div className="grid grid-cols-4 gap-3 mb-7">
        <Stat label="Storage" value={<span className="text-[14px]">Local only</span>} sub={<span className="font-mono break-all">{d.dataDir}</span>} />
        <Stat label="Telemetry" value={<span className="text-[14px]">None</span>} sub="No analytics or tracking exists in the app" />
        <Stat label="Chat model" value={<span className="text-[14px]">{d.chatExternal ? 'Cloud' : 'Local'}</span>} sub={d.chatExternal ? 'Excerpts per question are sent' : 'Nothing leaves this PC'} />
        <Stat label="Sent to cloud" value={num(d.externalRequests)} sub={`${num(d.externalChars)} characters in total`} />
      </div>
      <Section title="What Mindcorpus can read">
        <div className="space-y-1">
          {d.sources.map((s: any) => (
            <div key={s.id} className="flex items-center gap-3 text-[12.5px]"><ShieldCheck size={13} className="text-teal-glow" /><span className="text-mist-200 w-48">{s.name}</span><span className="font-mono text-[11.5px] text-mist-400 truncate">{s.path || 'items you capture'}</span><span className="ml-auto text-mist-400">{s.enabled ? 'enabled' : 'paused'}</span></div>
          ))}
        </div>
      </Section>
      <Section title="Always blocked">
        <div className="flex flex-wrap gap-1.5">{d.alwaysBlocked.map((b: string) => <Badge key={b} color="#f87171">{b}</Badge>)}{d.excludes.map((b: string) => <Badge key={b}>{b}</Badge>)}</div>
      </Section>
      <Section title="Every model request (latest 300)">
        <div className="space-y-0.5 text-[12px]">
          {d.providerLog.length === 0 && <div className="text-mist-400">No model requests yet.</div>}
          {d.providerLog.map((l: any, i: number) => (
            <div key={i} className="flex items-center gap-3 px-2 py-1 rounded hover:bg-white/[0.03]">
              <span className="w-32 text-mist-400 shrink-0">{fmtDate(l.ts, true)}</span>
              {l.external ? <Badge color="#fbbf24"><Globe size={10} /> external</Badge> : <Badge color="#3ee6d4"><Cpu size={10} /> local</Badge>}
              <span className="text-mist-200 w-40 truncate">{l.provider} · {l.model}</span>
              <span className="text-mist-300 flex-1">{l.purpose}</span>
              <span className="text-mist-400 tabular-nums">{num(l.chars)} chars · {l.records.length} records</span>
            </div>
          ))}
        </div>
      </Section>
    </>
  )
}

function DataTab() {
  const { toast, stats } = useApp()
  const [busy, setBusy] = useState('')
  const act = async (name: string, fn: () => Promise<void>) => {
    setBusy(name)
    try { await fn() } catch (e: any) { toast(e.message, 'err') } finally { setBusy('') }
  }
  return (
    <>
      <div className="grid grid-cols-4 gap-3 mb-7">
        <Stat label="Records" value={num(stats?.records || 0)} />
        <Stat label="Words" value={num(stats?.words || 0)} />
        <Stat label="Memories" value={num(stats?.memories || 0)} />
        <Stat label="Database" value={`${((stats?.dbBytes || 0) / 1e6).toFixed(0)} MB`} />
      </div>
      <Section title="Backup & restore">
        <Card className="p-4 flex flex-wrap items-center gap-3">
          <Database size={16} className="text-teal-glow" />
          <span className="text-mist-300 text-[12.5px] flex-1">A backup is a single consistent copy of the whole database (originals, memories, projects, settings — not API keys).</span>
          <Button variant="outline" disabled={!!busy} onClick={() => act('b', async () => { const d = await pickFolder(); if (!d) return; const r = await api<any>('/backup', { body: { dir: d } }); toast(`Backup saved: ${r.path}`) })}>{busy === 'b' ? <Spinner /> : null} Create backup…</Button>
          <Button variant="ghost" disabled={!!busy} onClick={() => act('r', async () => { const f = await pickFile([{ name: 'Mindcorpus backup', extensions: ['db'] }]); if (!f) return; if (!confirm('Restore this backup? The current database is kept as a copy next to it. Mindcorpus must be restarted to finish.')) return; const r = await api<any>('/restore', { body: { path: f } }); toast(`Restore staged (${r.records} records). Restart Mindcorpus to finish.`) })}>Restore…</Button>
        </Card>
      </Section>
      <Section title="Export everything">
        <Card className="p-4 flex items-center gap-3">
          <span className="text-mist-300 text-[12.5px] flex-1">Writes your whole archive as open JSON Lines: every record with its original content, summary, project and memories (with their user-stated / AI-inferred origin).</span>
          <Button variant="outline" disabled={!!busy} onClick={() => act('e', async () => { const d = await pickFolder(); if (!d) return; const r = await api<any>('/export', { body: { dir: d } }); toast(`Exported ${r.records} records to ${r.dir}`) })}>{busy === 'e' ? <Spinner /> : null} Export…</Button>
        </Card>
      </Section>
      <Section title="Maintenance">
        <Card className="p-4 flex items-center gap-3">
          <span className="text-mist-300 text-[12.5px] flex-1">Retry items the memory engine failed to read.</span>
          <Button variant="ghost" onClick={async () => { const r = await api<any>('/reprocess', { body: {} }); toast(`${r.requeued} items queued again`) }}>Retry failed</Button>
        </Card>
      </Section>
    </>
  )
}

function ExtrasTab() {
  const { toast, refreshStats } = useApp()
  const { cfg, save } = useConfig()
  const x = useApi<any>('/extras')
  const ex = useApi<any[]>('/excluded')
  const [show, setShow] = useState(false)
  const [busy, setBusy] = useState(false)
  if (!cfg || !x.data) return <Spinner />
  const stampNow = async () => {
    setBusy(true)
    try {
      const r = await api('/stamps/run', { method: 'POST' })
      toast(r.stamped ? `Stamped ${r.stamped} entries${r.calendars_failed?.length ? ` (${r.calendars_failed.length} calendar failed)` : ''}` : r.note || 'Nothing new to stamp')
      x.reload()
    } catch (e: any) { toast(e.message, 'err') } finally { setBusy(false) }
  }
  return (
    <>
      <Section title="Browser capture">
        <p className="text-[12.5px] text-mist-400 mb-2">The Mindcorpus Chrome extension (folder <span className="font-mono">browser-extension</span> in the app's source) can save your ChatGPT, Claude and Gemini chats as you have them. It only talks to this computer. Off by default.</p>
        <Toggle label="Accept chats from the browser extension" on={!!cfg.capture_enabled} onChange={(v) => save({ capture_enabled: v })} />
        <div className="flex items-center gap-2 mt-2 text-[12.5px]">
          <span className="text-mist-300">Connection code for the extension:</span>
          <code className="font-mono text-[12px] text-mist-100 bg-black border border-ink-600 rounded px-2 py-0.5">{show ? x.data.connection_code : '••••••••••••'}</code>
          <Button size="sm" variant="outline" onClick={() => setShow(!show)}>{show ? 'Hide' : 'Show'}</Button>
          <Button size="sm" variant="outline" onClick={() => navigator.clipboard.writeText(x.data.connection_code).then(() => toast('Copied'))}>Copy</Button>
        </div>
        <p className="text-[11.5px] text-mist-400 mt-1">Treat the code like a password: anything holding it can read and add to your brain.</p>
      </Section>
      <Section title="Date proofs (OpenTimestamps)">
        <p className="text-[12.5px] text-mist-400 mb-2">Once a day at 2 AM, a single fingerprint of your new or changed entries is sent to the public OpenTimestamps calendars and later anchored in Bitcoin. Only the fingerprint leaves this computer, never the text. It proves the text existed on that date. Off by default.</p>
        <Toggle label="Make a daily date proof" on={!!cfg.timestamps_enabled} onChange={(v) => save({ timestamps_enabled: v })} />
        <div className="flex items-center gap-3 mt-2 text-[12.5px] text-mist-300">
          <span>{x.data.stamped_entries} entries stamped · {x.data.stamps_confirmed} in Bitcoin · {x.data.stamps_pending} waiting</span>
          {x.data.last_digest && <span className="text-mist-400">last {fmtDate(x.data.last_digest, true)}</span>}
          <Button size="sm" variant="outline" disabled={!cfg.timestamps_enabled || busy} onClick={stampNow}>{busy ? 'Stamping…' : 'Stamp now'}</Button>
        </div>
        <p className="text-[11.5px] text-mist-400 mt-1 font-mono break-all">{x.data.timestamps_dir}</p>
      </Section>
      <Section title="Backups by AI agents">
        <Toggle label="Let connected AI apps start a backup (run_backup tool)" on={!!cfg.ai_backups_enabled} onChange={(v) => save({ ai_backups_enabled: v })} />
      </Section>
      <Section title={`Marked “not mine” (${ex.data?.length || 0})`}>
        {!ex.data?.length && <div className="text-[12.5px] text-mist-400">Nothing hidden. Use “Not mine” on an entry to hide it without deleting it.</div>}
        <div className="space-y-0.5">
          {ex.data?.map((r: any) => (
            <div key={r.id} className="flex items-center gap-3 text-[12.5px] px-2 py-1 rounded hover:bg-white/[0.03]">
              <span className="flex-1 truncate text-mist-200">{r.title}</span>
              <span className="text-mist-400">{r.reason}</span>
              <span className="text-mist-400 w-28">{r.excluded_at ? ago(r.excluded_at) : ''}</span>
              <Button size="sm" variant="outline" onClick={() => api(`/records/${r.id}/include`, { method: 'POST' }).then(() => (toast('Put back'), ex.reload(), refreshStats())).catch((e) => toast(e.message, 'err'))}>Put back</Button>
            </div>
          ))}
        </div>
      </Section>
    </>
  )
}
