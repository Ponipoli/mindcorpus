import { useState } from 'react'
import { CHANGING_TOOLS, undoStep, type ToolStep } from '../lib/api'

/** What the assistant did while answering: lookups in grey, changes in white with an Undo button. */
export function ToolSteps({ steps, onChange }: { steps: ToolStep[]; onChange?: () => void }) {
  if (!steps.length) return null
  return (
    <div className="mb-2 space-y-1">
      {steps.map((s, i) => <Row key={i} step={s} onChange={onChange} />)}
    </div>
  )
}

function Row({ step, onChange }: { step: ToolStep; onChange?: () => void }) {
  const [state, setState] = useState<'idle' | 'busy' | 'undone' | string>(step.undone ? 'undone' : 'idle')
  const changes = CHANGING_TOOLS.has(step.name) && step.audit.length > 0
  const color = !step.ok ? 'text-bad-fg' : changes ? 'text-mist-100' : 'text-mist-500'
  return (
    <div className={`flex items-start gap-2 text-[11.5px] leading-snug ${color}`}>
      <span className="mt-[5px] h-[5px] w-[5px] shrink-0 rounded-full" style={{ background: !step.ok ? 'var(--color-bad-fg)' : changes ? 'var(--color-white)' : 'var(--color-ink-400)' }} />
      <span className={`flex-1 ${state === 'undone' ? 'line-through opacity-50' : ''}`}>{step.label}</span>
      {changes && state !== 'undone' && (
        <button
          disabled={state === 'busy'}
          onClick={async () => {
            setState('busy')
            try {
              await undoStep(step)
              step.undone = true
              setState('undone')
              onChange?.()
            } catch (e: any) {
              setState(String(e.message || e))
            }
          }}
          className="shrink-0 text-mist-400 hover:text-white underline-offset-2 hover:underline"
        >
          {state === 'busy' ? 'Undoing…' : 'Undo'}
        </button>
      )}
      {state === 'undone' && <span className="shrink-0 text-mist-500">undone</span>}
      {state !== 'idle' && state !== 'busy' && state !== 'undone' && <span className="shrink-0 text-bad-fg" title={state}>undo failed</span>}
    </div>
  )
}
