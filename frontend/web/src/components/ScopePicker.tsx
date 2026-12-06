// Picks what an MCP app may do (AI-written): scopes grouped by what they touch, each group on or off at once.
import { useEffect, useRef } from 'react'
import { SCOPE_TEXT, WRITE_SCOPES, type Scope } from '@/lib/api'
import { cn } from '@/lib/utils'

const GROUPS: { label: string; scopes: Scope[] }[] = [
  { label: 'Classwork', scopes: ['tasks', 'courses', 'files', 'choices', 'upload', 'remove_file', 'toggle_turn_in', 'vote'] },
  { label: 'Chats', scopes: ['chats', 'messages', 'people', 'send', 'edit', 'delete'] },
  { label: 'Mail', scopes: ['mail', 'mail_send'] },
  { label: 'Absences', scopes: ['absences', 'excuse'] },
  { label: 'Books', scopes: ['books'] },
]

function Box({ checked, mixed, onChange }: { checked: boolean; mixed?: boolean; onChange: (on: boolean) => void }) {
  const ref = useRef<HTMLInputElement>(null)
  useEffect(() => {
    if (ref.current) ref.current.indeterminate = !!mixed
  }, [mixed])
  return <input ref={ref} type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} className="size-4 shrink-0 accent-[var(--primary)]" />
}

/** `offered` limits the list to what was asked for; a change hands over the whole new set. */
export function ScopePicker({ offered, picked, onChange }: { offered: Scope[]; picked: Scope[]; onChange: (next: Scope[]) => void }) {
  const set = (scopes: Scope[], on: boolean) => onChange(on ? [...new Set([...picked, ...scopes])] : picked.filter((s) => !scopes.includes(s)))

  return (
    <div className="flex flex-col gap-3">
      {GROUPS.map(({ label, scopes }) => {
        const here = scopes.filter((s) => offered.includes(s))
        if (!here.length) return null
        const on = here.filter((s) => picked.includes(s)).length
        return (
          <fieldset key={label} className="rounded-lg border p-3">
            <label className="flex items-center gap-2 text-sm font-medium">
              <Box checked={on === here.length} mixed={on > 0 && on < here.length} onChange={(v) => set(here, v)} />
              <span className="flex-1">{label}</span>
              <span className="text-xs font-normal text-muted-foreground tabular-nums">
                {on}/{here.length}
              </span>
            </label>
            <div className="mt-2 flex flex-col gap-1.5 pl-6">
              {here.map((s) => (
                <label key={s} className="flex items-center gap-2 text-sm">
                  <Box checked={picked.includes(s)} onChange={(v) => set([s], v)} />
                  <span className={cn('flex-1', !picked.includes(s) && 'text-muted-foreground')}>{SCOPE_TEXT[s]}</span>
                  {WRITE_SCOPES.has(s) && <span className="rounded-sm bg-amber-500/15 px-1.5 text-[10px] font-medium text-amber-400 uppercase">Changes</span>}
                </label>
              ))}
            </div>
          </fieldset>
        )
      })}
    </div>
  )
}
