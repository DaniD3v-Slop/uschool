// Picks what an MCP app may do (AI-written): scopes grouped by what they touch, each group on or off at once and
// unfolded for single scopes.
import { useEffect, useRef, useState } from 'react'
import { ChevronRight } from 'lucide-react'
import { SCOPE_TEXT, WRITE_SCOPES, type Scope } from '@/lib/api'
import { cn } from '@/lib/utils'

const GROUPS: { label: string; scopes: Scope[] }[] = [
  { label: 'Classwork', scopes: ['tasks', 'courses', 'files', 'choices', 'upload', 'remove_file', 'toggle_turn_in', 'vote'] },
  { label: 'Chats', scopes: ['chats', 'messages', 'people', 'send', 'edit', 'delete'] },
  { label: 'Mail', scopes: ['mail', 'mail_send'] },
  { label: 'Absences', scopes: ['absences', 'excuse'] },
  { label: 'Books', scopes: ['books'] },
]

function Box({ checked, mixed, onChange, label }: { checked: boolean; mixed?: boolean; onChange: (on: boolean) => void; label: string }) {
  const ref = useRef<HTMLInputElement>(null)
  useEffect(() => {
    if (ref.current) ref.current.indeterminate = !!mixed
  }, [mixed])
  return (
    <input
      ref={ref}
      type="checkbox"
      aria-label={label}
      checked={checked}
      onChange={(e) => onChange(e.target.checked)}
      className="size-4 shrink-0 cursor-pointer accent-[var(--primary)]"
    />
  )
}

const Changes = () => <span className="shrink-0 rounded-sm bg-amber-500/15 px-1.5 text-[11px] font-medium text-amber-400">Changes</span>

/** `offered` limits the list to what was asked for; a change hands over the whole new set. */
export function ScopePicker({ offered, picked, onChange }: { offered: Scope[]; picked: Scope[]; onChange: (next: Scope[]) => void }) {
  const [open, setOpen] = useState<Set<string>>(new Set())
  const set = (scopes: Scope[], on: boolean) => onChange(on ? [...new Set([...picked, ...scopes])] : picked.filter((s) => !scopes.includes(s)))
  const toggle = (label: string) =>
    setOpen((o) => {
      const n = new Set(o)
      if (!n.delete(label)) n.add(label)
      return n
    })

  return (
    <div className="divide-y overflow-hidden rounded-lg border">
      {GROUPS.map(({ label, scopes }) => {
        const here = scopes.filter((s) => offered.includes(s))
        if (!here.length) return null
        const on = here.filter((s) => picked.includes(s))
        const unfolded = open.has(label)
        const summary = on.length === 0 ? 'Nothing' : on.length === here.length ? 'All' : `${on.length} of ${here.length}`
        return (
          <div key={label}>
            <div className="flex items-center gap-3 pl-3">
              <Box label={label} checked={on.length === here.length} mixed={on.length > 0 && on.length < here.length} onChange={(v) => set(here, v)} />
              <button
                type="button"
                aria-expanded={unfolded}
                onClick={() => toggle(label)}
                className="flex min-w-0 flex-1 items-center gap-2 py-3 pr-3 text-left hover:bg-white/5"
              >
                <span className="flex-1 text-sm font-medium">{label}</span>
                {on.some((s) => WRITE_SCOPES.has(s)) && <Changes />}
                <span className="text-xs text-muted-foreground tabular-nums">{summary}</span>
                <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', unfolded && 'rotate-90')} />
              </button>
            </div>
            {unfolded && (
              <div className="flex flex-col pb-2">
                {here.map((s) => (
                  <label key={s} className="flex cursor-pointer items-center gap-3 py-1.5 pr-3 pl-10 text-sm hover:bg-white/5">
                    <Box label={SCOPE_TEXT[s]} checked={picked.includes(s)} onChange={(v) => set([s], v)} />
                    <span className={cn('flex-1', !picked.includes(s) && 'text-muted-foreground')}>{SCOPE_TEXT[s]}</span>
                    {WRITE_SCOPES.has(s) && <Changes />}
                  </label>
                ))}
              </div>
            )}
          </div>
        )
      })}
    </div>
  )
}
