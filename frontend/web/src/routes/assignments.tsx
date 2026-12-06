import { useNavigate, useSearch } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { CheckCircle2, Search } from 'lucide-react'
import { useRef, useState } from 'react'
import { ErrorView, FailedServices } from '@/components/ErrorView'
import { PrefList, Row } from '@/components/PrefList'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { fold } from '@/lib/books'
import { dueText } from '@/lib/format'
import { q } from '@/lib/query'
import { subjectTint, useSubjectIndex } from '@/lib/subjects'
import { useShortcutList } from '@/lib/shortcuts'
import { isOpen, moodleIds, teamsIds } from '@/lib/tasks'
import type { Task } from '@/lib/types'
import { cn, tabClass } from '@/lib/utils'

const STALE = 60 * 86_400_000

/** Still worth doing: open, and not abandoned long ago. */
export const worthDoing = (t: Task) => isOpen(t) && (!t.due || Date.parse(t.due) > Date.now() - STALE)

/** The due date, or a tick once handed in. */
function DueMark({ t }: { t: Task }) {
  if (t.state !== 'open') return <CheckCircle2 className="size-5 shrink-0 text-primary" />
  const due = dueText(t.due)
  return (
    <span className={cn('shrink-0 text-right text-xs', due.late ? 'text-destructive' : due.soon ? 'text-amber-400' : 'text-muted-foreground')}>
      {due.text}
    </span>
  )
}

/** Each task opens in its own service's page; the menu's props go to the row. */
export function TaskRow({ t, ...menu }: { t: Task & { name: string } } & React.HTMLAttributes<HTMLElement>) {
  const mark = subjectTint(useSubjectIndex().course(t.course.id))
  const props = { ...menu, ...mark, className: cn('px-3', mark.className), lead: null, name: t.name, sub: t.course.name, end: <DueMark t={t} /> }
  if (t.source === 'moodle') {
    const { courseId, cmid } = moodleIds(t)
    return <Row {...props} link={{ to: '/moodle/$courseId', params: { courseId }, search: { a: cmid } }} />
  }
  return <Row {...props} link={{ to: '/assignments/$classId/$id', params: teamsIds(t) }} />
}

export function AssignmentsPage() {
  const { all } = useSearch({ from: '/shell/assignments' })
  const navigate = useNavigate()
  const list = useQuery(q.tasks())
  const index = useSubjectIndex()
  const [term, setTerm] = useState('')
  const field = useRef<HTMLInputElement>(null)
  useShortcutList([{ keys: '/', label: 'Search assignments', run: () => field.current?.focus() }])
  const t = fold(term.trim())
  const shown = (list.data?.items ?? []).filter(
    (x) => (all || worthDoing(x)) && (!t || fold(`${x.title} ${x.course.name} ${index.course(x.course.id)?.name ?? ''}`).includes(t)),
  )
  const ordered = (all ? [...shown].sort((a, b) => (b.due ?? '').localeCompare(a.due ?? '')) : shown).map((t) => ({ ...t, name: t.title }))

  return (
    <div className="tm-scroll mx-auto h-full max-w-2xl overflow-y-auto p-3 md:p-6">
      <div className="mb-3 flex items-center gap-2 px-2">
        <h1 className="flex-1 text-xl font-semibold">Assignments</h1>
        {(['Open', 'All'] as const).map((label) => {
          const active = (label === 'All') === !!all
          return (
            <button
              key={label}
              onClick={() => void navigate({ to: '/assignments', search: label === 'All' ? { all: true } : {}, replace: true })}
              className={tabClass(active)}
            >
              {label}
            </button>
          )
        })}
      </div>
      <div className="relative mb-3">
        <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input
          ref={field}
          className="pl-8"
          placeholder="Search assignments, courses, subjects"
          aria-label="Search"
          value={term}
          onChange={(e) => setTerm(e.target.value)}
        />
      </div>
      {list.isError && <ErrorView error={list.error} retry={() => void list.refetch()} />}
      <FailedServices failed={list.data?.failed} />
      {list.isPending && Array.from({ length: 6 }, (_, i) => <Skeleton key={i} className="mb-2 h-16 rounded-lg" />)}
      {list.data && ordered.every((x) => x.hidden) && <p className="p-10 text-center text-muted-foreground">{t ? 'Nothing found' : 'Nothing open'}</p>}
      <PrefList kind="task" items={ordered} lead={() => null} row={(t) => <TaskRow t={t} />} />
    </div>
  )
}
