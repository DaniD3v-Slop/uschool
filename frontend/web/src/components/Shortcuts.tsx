// The shortcuts every page has, and the `?` overlay listing all current ones (AI-written).
import { useNavigate } from '@tanstack/react-router'
import { Section } from '@/components/Section'
import { useQueryClient } from '@tanstack/react-query'
import { X } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { Kbd, type Shortcut, useShortcut, useShortcutList, useShortcuts } from '@/lib/shortcuts'
import { reload } from '@/lib/query'
import { subjectsQ } from '@/lib/subjects'
import { isoDay, timetableQ } from '@/lib/timetable'

/** The sidebar's pages go by their place in it: `alt+1` is the first. */
export const navKey = (i: number) => `alt+${i + 1}`

/** The subject of the lesson running now, else of the next one this week. */
function useLessonSubject() {
  const qc = useQueryClient()
  const navigate = useNavigate()
  return async () => {
    const now = new Date()
    const monday = new Date(now)
    monday.setDate(now.getDate() - ((now.getDay() + 6) % 7) + (now.getDay() % 6 === 0 ? 7 : 0))
    try {
      const [week, subjects] = await Promise.all([
        qc.fetchQuery(timetableQ.week('me', 0, isoDay(monday))),
        qc.fetchQuery(subjectsQ.list()),
      ])
      const today = isoDay(now)
      const minute = now.getHours() * 60 + now.getMinutes()
      const lesson = week.lessons.find(
        (l) => l.subject && l.state !== 'cancelled' && (l.date > today || (l.date === today && l.end > minute)),
      )
      if (!lesson) return toast('No more lessons this week')
      const subject = subjects.subjects.find((s) => s.untis.includes(lesson.subject))
      if (!subject) {
        toast(`${lesson.subject} is in no subject yet`)
        return void navigate({ to: '/subjects' })
      }
      void navigate({ to: '/subjects/$id', params: { id: String(subject.id) } })
    } catch {
      toast.error('WebUntis is not reachable')
    }
  }
}

export function useGlobalShortcuts(nav: readonly { to: string; label: string }[]) {
  const navigate = useNavigate()
  const [help, setHelp] = useState(false)
  const lesson = useLessonSubject()
  const group = 'Everywhere'

  useShortcutList(
    [
      { keys: '?', label: 'Show the shortcuts', run: () => setHelp((h) => !h) },
      { keys: 'g b', label: 'Books', run: () => void navigate({ to: '/books' }) },
      { keys: 'g u', label: 'Subjects', run: () => void navigate({ to: '/subjects' }) },
      { keys: 'g l', label: 'The current lesson’s subject', run: () => void lesson() },
      { keys: 'mod+k', label: 'Jump to search', run: () => void navigate({ to: '/search' }) },
      { keys: 'g r', label: 'Reload from school', run: () => void reload() },
      ...nav.map(({ to, label }, i) => ({ keys: navKey(i), label, run: () => void navigate({ to }) })),
    ],
    { group },
  )
  return { help: help && <ShortcutHelp onClose={() => setHelp(false)} />, toggle: () => setHelp((h) => !h) }
}

/** One row per action: keys that do the same thing are alternatives on one line. */
function byLabel(shortcuts: Shortcut[]): [string, string[]][] {
  const rows = new Map<string, string[]>()
  for (const s of shortcuts) rows.set(s.label, [...(rows.get(s.label) ?? []), s.keys])
  return [...rows]
}

function ShortcutHelp({ onClose }: { onClose: () => void }) {
  const all = useShortcuts()
  useShortcut('Escape', 'Close', onClose, { group: 'Everywhere' })
  const groups = [...new Set(all.map((s) => s.group))].sort((a, b) => Number(a === 'Everywhere') - Number(b === 'Everywhere'))
  return (
    <div className="fixed inset-0 z-50 grid place-items-center bg-black/60 p-4" onClick={onClose}>
      <div className="tm-scroll max-h-[80vh] w-full max-w-lg overflow-y-auto rounded-lg border bg-popover p-5 shadow-xl" onClick={(e) => e.stopPropagation()}>
        <div className="mb-3 flex items-center">
          <h2 className="flex-1 font-semibold">Keyboard shortcuts</h2>
          <Button variant="ghost" size="icon-xs" onClick={onClose} aria-label="Close">
            <X />
          </Button>
        </div>
        {groups.map((g) => (
          <Section key={g} title={g} className="mb-4">
            <ul className="space-y-1">
              {byLabel(all.filter((s) => s.group === g && s.keys !== 'Escape')).map(([label, keys]) => (
                <li key={label} className="flex items-center justify-between gap-4 text-sm">
                  <span>{label}</span>
                  <span className="flex items-center gap-2.5">
                    {keys.map((k) => (
                      <Kbd key={k} keys={k} />
                    ))}
                  </span>
                </li>
              ))}
            </ul>
          </Section>
        ))}
      </div>
    </div>
  )
}
