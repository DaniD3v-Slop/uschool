// The user's subjects (AI-written): each with its next lesson and how much is due, the WebUntis codes no subject has
// yet, and the hidden subjects folded away.
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { ChevronRight, Plus } from 'lucide-react'
import { useMemo, useState } from 'react'
import { toast } from 'sonner'
import { ErrorView } from '@/components/ErrorView'
import { Row } from '@/components/PrefList'
import { Section } from '@/components/Section'
import { Editor, useParts } from '@/components/SubjectEditor'
import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { absencesQ, clock } from '@/lib/absences'
import { errorText } from '@/lib/api'
import { fold } from '@/lib/books'
import { q } from '@/lib/query'
import { Kbd, useShortcutList } from '@/lib/shortcuts'
import { subjectsApi, subjectsQ, subjectTint, suggest, type Subject, type SubjectInput } from '@/lib/subjects'
import { worthDoing } from '@/lib/tasks'
import { heldFrom, isoDay, useComing, type Block } from '@/lib/timetable'
import { cn } from '@/lib/utils'

const weekday = new Intl.DateTimeFormat('en-GB', { weekday: 'short' })
const dayMonth = (iso: string) => `${weekday.format(new Date(`${iso}T12:00`))} ${iso.slice(8, 10)}.${iso.slice(5, 7)}.`

export function SubjectsPage() {
  const subjects = useQuery(subjectsQ.list())
  const { parts, courses, books } = useParts()
  const coming = useComing()
  const tasks = useQuery(q.tasks())
  const agenda = useQuery(absencesQ.agenda())
  const qc = useQueryClient()
  const navigate = useNavigate()
  const [open, setOpen] = useState(false)
  const [showHidden, setShowHidden] = useState(false)
  useShortcutList([{ keys: 'c', label: 'New subject', run: () => setOpen(true) }])

  const list = subjects.data?.subjects ?? []
  const taken = useMemo(() => new Set(list.flatMap((s) => [...s.untis.map((c) => `untis:${c}`), ...s.courses, ...s.books.map((b) => `book:${b}`)])), [list])
  const proposals = useMemo(
    () => suggest(subjects.data?.untis ?? [], taken, courses, books.map((b) => ({ id: b.id, name: b.name }))),
    [subjects.data, taken, courses, books],
  )

  const today = isoDay(new Date())
  const homework = (agenda.data?.agenda.homework ?? []).filter((h) => !h.completed && h.due >= today)
  const work = (tasks.data?.items ?? []).filter((t) => worthDoing(t) && !t.hidden)
  const due = (s: Subject) => homework.filter((h) => s.untis.includes(h.subject)).length + work.filter((t) => s.courses.includes(t.course.id)).length
  const long = (s: Subject) => {
    const name = subjects.data?.untis.find((c) => s.untis.includes(c.code))?.name
    return name && fold(name) !== fold(s.name) ? name : undefined
  }
  const next = (s: Subject) => coming.lessons.find((l) => s.untis.includes(l.subject) && heldFrom(l) != null)

  const run = async (action: () => Promise<unknown>) => {
    try {
      await action()
      await qc.invalidateQueries({ queryKey: ['subjects'] })
      await qc.invalidateQueries({ queryKey: ['absences', 'attendance'] })
    } catch (e) {
      toast.error(errorText(e))
    }
  }
  const create = (v: SubjectInput) =>
    run(async () => {
      const id = await subjectsApi.create(v)
      setOpen(false)
      void navigate({ to: '/subjects/$id', params: { id: String(id) } })
    })

  const shown = list.filter((s) => !s.hidden)
  const hidden = list.filter((s) => s.hidden)

  return (
    <div className="tm-scroll mx-auto h-full max-w-2xl overflow-y-auto p-3 md:p-6">
      <div className="mb-3 flex items-center gap-2 px-2">
        <h1 className="flex-1 text-xl font-semibold">Subjects</h1>
        <Button size="sm" onClick={() => setOpen(true)}>
          <Plus /> New <Kbd keys="c" className="ml-1 max-md:hidden" />
        </Button>
      </div>

      {subjects.isError && <ErrorView error={subjects.error} retry={() => void subjects.refetch()} />}

      {open && (
        <Editor
          value={{ name: '', hue: null, untis: [], courses: [], books: [], hidden: false }}
          parts={parts}
          owner={(p) => list.find((s) => s[p.kind].includes(p.key))}
          onSave={create}
          onCancel={() => setOpen(false)}
        />
      )}

      {subjects.isPending && Array.from({ length: 6 }, (_, i) => <Skeleton key={i} className="mb-2 h-12 rounded-lg" />)}
      {shown.map((s) => (
        <SubjectRow key={s.id} s={s} long={long(s)} next={next(s)} due={due(s)} />
      ))}

      {proposals.length > 0 && (
        <Section title="In WebUntis, not set up yet" className="mt-8 px-2">
          <div className="flex flex-wrap items-center gap-1.5">
            {proposals.map((p) => (
              <Button key={p.untis.join()} variant="outline" size="sm" onClick={() => void run(() => subjectsApi.create(p))}>
                <Plus /> {p.name}
              </Button>
            ))}
            {proposals.length > 1 && (
              <Button variant="ghost" size="sm" onClick={() => void run(async () => { for (const p of proposals) await subjectsApi.create(p) })}>
                Add all {proposals.length}
              </Button>
            )}
          </div>
        </Section>
      )}

      {hidden.length > 0 && (
        <>
          <button className="mt-8 mb-1.5 flex items-center gap-1 px-2 text-sm font-medium text-muted-foreground hover:text-foreground" onClick={() => setShowHidden(!showHidden)} aria-expanded={showHidden}>
            <ChevronRight className={cn('size-3.5 transition-transform', showHidden && 'rotate-90')} /> Hidden {hidden.length}
          </button>
          {showHidden && (
            <div className="opacity-60">
              {hidden.map((s) => (
                <SubjectRow key={s.id} s={s} long={long(s)} />
              ))}
            </div>
          )}
        </>
      )}

      {subjects.data && !list.length && !open && !proposals.length && (
        <p className="p-10 text-center text-muted-foreground">Make a subject to give its lessons, courses and books one name and color</p>
      )}
    </div>
  )
}

/** A subject with its color mark, when it is next and how much is due. */
function SubjectRow({ s, long, next, due }: { s: Subject; long?: string; next?: Block; due?: number }) {
  const mark = subjectTint(s)
  const start = next && heldFrom(next)
  return (
    <Row
      {...mark}
      className={cn('px-3', mark.className)}
      lead={null}
      name={s.name}
      sub={long}
      meta={due ? <span className="text-xs text-primary">{due} due</span> : undefined}
      end={
        next && start != null ? (
          <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
            {dayMonth(next.date)} <span className="font-mono">{clock(start)}</span>
          </span>
        ) : undefined
      }
      link={{ to: '/subjects/$id', params: { id: String(s.id) } }}
    />
  )
}
