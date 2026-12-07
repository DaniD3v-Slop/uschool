// Picks what an MCP app may do (AI-written): one row per area of the school accounts, set to off, read or write at
// once, and unfolded for the single kinds where an area has several.
import { useState } from 'react'
import { ChevronRight } from 'lucide-react'
import { AREAS, SCOPE_TEXT, type Scope } from '@/lib/api'
import { cn, SEGMENTS, segmentClass } from '@/lib/utils'

type Level = 'Off' | 'Read' | 'Write'

/** `offered` limits the list to what was asked for; a change hands over the whole new set. */
export function ScopePicker({ offered, picked, onChange }: { offered: Scope[]; picked: Scope[]; onChange: (next: Scope[]) => void }) {
  const [open, setOpen] = useState<Set<string>>(new Set())
  const toggle = (label: string) =>
    setOpen((o) => {
      const n = new Set(o)
      if (!n.delete(label)) n.add(label)
      return n
    })

  return (
    <div className="divide-y overflow-hidden rounded-lg border">
      {AREAS.map((area) => {
        const reads = area.reads.filter((s) => offered.includes(s))
        const write = area.write && offered.includes(area.write) ? area.write : undefined
        const all = write ? [...reads, write] : reads
        if (!all.length) return null

        const on = all.filter((s) => picked.includes(s))
        const allReads = reads.every((s) => picked.includes(s))
        const writing = !!write && picked.includes(write)
        const level: Level | null =
          on.length === 0 ? 'Off' : allReads && writing ? 'Write' : allReads && !writing ? 'Read' : null
        const levels: Level[] = ['Off', ...(reads.length ? (['Read'] as const) : []), ...(write ? (['Write'] as const) : [])]
        const rest = picked.filter((s) => !all.includes(s))
        const set = (l: Level) => onChange(l === 'Off' ? rest : l === 'Read' ? [...rest, ...reads] : [...rest, ...all])
        const pick = (s: Scope, v: boolean) => onChange(v ? [...picked, s] : picked.filter((x) => x !== s))

        // An area with one kind says all there is with the switch.
        const folds = reads.length > 1
        const unfolded = folds && open.has(area.label)

        return (
          <div key={area.label}>
            <div className="flex items-center gap-2 py-2 pr-3 pl-2">
              <button
                type="button"
                disabled={!folds}
                aria-expanded={folds ? unfolded : undefined}
                onClick={() => toggle(area.label)}
                className="-my-2 flex min-w-0 flex-1 items-center gap-1.5 self-stretch py-2 text-left enabled:hover:text-foreground"
              >
                <ChevronRight
                  className={cn('size-4 shrink-0 text-muted-foreground transition-transform', !folds && 'invisible', unfolded && 'rotate-90')}
                />
                <span className="min-w-0">
                  <span className={cn('block text-sm font-medium', level === 'Off' && 'text-muted-foreground')}>{area.label}</span>
                  {level === null && <span className="block text-xs text-muted-foreground">Custom</span>}
                </span>
              </button>
              <div className={cn(SEGMENTS, 'shrink-0')} role="radiogroup" aria-label={area.label}>
                {levels.map((l) => (
                  <button key={l} type="button" role="radio" aria-checked={level === l} className={segmentClass(level === l)} onClick={() => set(l)}>
                    {l === 'Write' && !reads.length ? 'Allow' : l}
                  </button>
                ))}
              </div>
            </div>
            {unfolded && (
              <div className="flex flex-col pb-2">
                {all.map((s) => (
                  <label key={s} className="flex cursor-pointer items-center gap-3 py-1.5 pr-3 pl-8 text-sm hover:bg-white/5">
                    <input
                      type="checkbox"
                      checked={picked.includes(s)}
                      onChange={(e) => pick(s, e.target.checked)}
                      className="size-4 shrink-0 cursor-pointer accent-[var(--primary)]"
                    />
                    <span className={cn(!picked.includes(s) && 'text-muted-foreground')}>{SCOPE_TEXT[s]}</span>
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
