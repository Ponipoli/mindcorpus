import clsx from 'clsx'
import type { ButtonHTMLAttributes, InputHTMLAttributes, ReactNode, SelectHTMLAttributes } from 'react'
import { source } from '../lib/format'
import { Bookmark, FileCode2, FileText, Image as ImageIcon, Inbox, Mic, MessagesSquare, NotebookPen, type LucideIcon } from 'lucide-react'

export function Button({ variant = 'ghost', size = 'md', className, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: 'primary' | 'ghost' | 'outline' | 'danger'; size?: 'sm' | 'md' }) {
  return (
    <button
      {...p}
      className={clsx(
        'inline-flex items-center justify-center gap-1.5 rounded-[5px] font-medium transition-colors disabled:opacity-40 disabled:pointer-events-none select-none',
        size === 'sm' ? 'h-7 px-2.5 text-[12px]' : 'h-8.5 px-3.5 text-[13px]',
        variant === 'primary' && 'bg-white text-black hover:bg-mist-200',
        variant === 'ghost' && 'text-mist-300 hover:text-white hover:bg-white/[0.06]',
        variant === 'outline' && 'border border-ink-500 text-mist-200 hover:border-ink-400 hover:text-white',
        variant === 'danger' && 'border border-bad-line text-bad-fg hover:bg-bad-bg',
        className,
      )}
    />
  )
}

export function Input({ className, ...p }: InputHTMLAttributes<HTMLInputElement>) {
  return (
    <input
      {...p}
      className={clsx(
        'h-8.5 rounded-[5px] bg-black border border-ink-600 px-3 text-[13px] text-mist-100 placeholder:text-mist-500 outline-none focus:border-ink-300 transition-colors',
        className,
      )}
    />
  )
}

export function Select({ className, children, ...p }: SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <select
      {...p}
      className={clsx('h-8 rounded-[5px] bg-black border border-ink-600 px-2 text-[12.5px] text-mist-200 outline-none focus:border-ink-300', className)}
    >
      {children}
    </select>
  )
}

export function Toggle({ on, onChange, label }: { on: boolean; onChange: (v: boolean) => void; label?: ReactNode }) {
  return (
    <label className="flex items-center justify-between gap-3 cursor-pointer select-none py-1">
      {label && <span className="text-[12.5px] text-mist-300">{label}</span>}
      <button
        type="button"
        onClick={() => onChange(!on)}
        className={clsx('relative h-[18px] w-[32px] rounded-full transition-colors shrink-0', on ? 'bg-white' : 'bg-ink-500')}
      >
        <span className={clsx('absolute top-[2px] h-[14px] w-[14px] rounded-full transition-all', on ? 'left-[16px] bg-black' : 'left-[2px] bg-ink-300')} />
      </button>
    </label>
  )
}

export function Card({ className, children, onClick }: { className?: string; children: ReactNode; onClick?: () => void }) {
  return (
    <div onClick={onClick} className={clsx('rounded-[6px] border border-ink-700 bg-ink-900', onClick && 'cursor-pointer hover:border-ink-400 transition-colors', className)}>
      {children}
    </div>
  )
}

export function Badge({ children, color, className }: { children: ReactNode; color?: string; className?: string }) {
  return (
    <span
      className={clsx('inline-flex items-center gap-1 rounded-[3px] px-1.5 py-[1px] text-[11px] whitespace-nowrap', className)}
      style={color ? { color: 'var(--color-mist-200)', background: 'var(--color-ink-800)' } : { color: 'var(--color-mist-300)', background: 'var(--color-ink-800)' }}
    >
      {children}
    </span>
  )
}

export function SourceBadge({ kind }: { kind: string }) {
  const s = source(kind)
  return (
    <Badge>
      <span className="h-1.5 w-1.5 rounded-full" style={{ background: s.color }} />
      {s.label}
    </Badge>
  )
}

export function OriginBadge({ origin, role }: { origin: string; role?: string | null }) {
  return origin === 'user_stated' ? (
    <Badge className="!text-white !bg-ink-700">{role === 'document' ? 'from your document' : 'you said'}</Badge>
  ) : (
    <Badge className="!text-mist-400 italic">{role === 'assistant' ? 'AI suggested' : 'AI-inferred'}</Badge>
  )
}

export function Spinner({ className }: { className?: string }) {
  return <span className={clsx('inline-block h-3 w-3 rounded-full border-[1.5px] border-ink-500 border-t-white animate-spin', className)} />
}

export function Empty({ icon, title, children, action }: { icon?: ReactNode; title: string; children?: ReactNode; action?: ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center text-center py-16 px-6">
      {icon && <div className="mb-4 text-mist-500">{icon}</div>}
      <div className="text-[15px] font-medium text-mist-100">{title}</div>
      {children && <div className="mt-1.5 max-w-md text-mist-400 leading-relaxed">{children}</div>}
      {action && <div className="mt-5">{action}</div>}
    </div>
  )
}

export function PageHeader({ title, subtitle, right }: { title: string; subtitle?: ReactNode; right?: ReactNode }) {
  return (
    <div className="flex items-end justify-between gap-6 px-8 pt-7 pb-5">
      <div>
        <h1 className="text-[20px] font-medium tracking-[-0.01em] text-white">{title}</h1>
        {subtitle && <div className="mt-1 text-mist-400">{subtitle}</div>}
      </div>
      {right && <div className="flex items-center gap-2">{right}</div>}
    </div>
  )
}

export function Stat({ label, value, sub }: { label: string; value: ReactNode; sub?: ReactNode }) {
  return (
    <div className="rounded-[6px] border border-ink-700 px-4 py-3">
      <div className="text-[11px] uppercase tracking-wider text-mist-400">{label}</div>
      <div className="mt-1 text-[20px] font-medium text-white tabular-nums">{value}</div>
      {sub && <div className="text-[11.5px] text-mist-400 mt-0.5">{sub}</div>}
    </div>
  )
}

export function Skeleton({ className }: { className?: string }) {
  return <div className={clsx('skeleton', className)} />
}

export function Section({ title, right, children, className }: { title: string; right?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <section className={clsx('mb-7', className)}>
      <div className="flex items-center justify-between mb-2.5">
        <h3 className="text-[10.5px] uppercase tracking-[0.1em] text-mist-400">{title}</h3>
        {right}
      </div>
      {children}
    </section>
  )
}

const KIND_ICONS: Record<string, LucideIcon> = {
  conversation: MessagesSquare, document: FileText, code: FileCode2, note: NotebookPen, bookmark: Bookmark,
  image: ImageIcon, voice_memo: Mic, capture: Inbox,
}
/** Small square icon that says what kind of entry a row is (list rows, Linear-style). */
export function KindIcon({ kind }: { kind: string }) {
  const I = KIND_ICONS[kind] || FileText
  return (
    <span className="h-7 w-7 shrink-0 rounded-[6px] border border-ink-700 bg-ink-900 grid place-items-center text-mist-400" title={kind.replace('_', ' ')}>
      <I size={14} strokeWidth={1.75} />
    </span>
  )
}
