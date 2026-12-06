// One subject's page (AI-written): its lessons, exams, homework, open work, attendance, courses and books in one place.
import { Link, useNavigate, useParams } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { BookOpen, ChevronLeft, Pencil } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'
import { ErrorView } from '@/components/ErrorView'
import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { absencesQ, clock } from '@/lib/absences'
import { errorText } from '@/lib/api'
import { booksQ } from '@/lib/books'
import { courseTitle } from '@/lib/moodle'
import { q } from '@/lib/query'
import { Kbd, useShortcutList } from '@/lib/shortcuts'
import { hueOf, subjectsApi, subjectsQ, tint, type Subject } from '@/lib/subjects'
import { merged, timetableQ, type Lesson } from '@/lib/timetable'
import { TaskRow, worthDoing } from './assignments'
import { courseLink } from './courses'
import { Editor, useParts } from './subjects'

const pad = (n: number) => String(n).padStart(2, '0')
const isoDay = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
const mondayIn = (weeks: number) => {
  const d = new Date()
  d.setDate(d.getDate() - ((d.getDay() + 6) % 7) + 7 * weeks)
  return isoDay(d)
}
const when = new Intl.DateTimeFormat('en-GB', { weekday: 'short', day: 'numeric', month: 'short' })
const day = (iso: string) => when.format(new Date(`${iso}T12:00`))

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="mt-6">
      <h2 className="mb-2 text-xs font-medium text-muted-foreground uppercase">{title}</h2>
      {children}
    </section>
  )
}

/** The subject's next lessons of this and the next week, from the own timetable. */
function Lessons({ s }: { s: Subject }) {
  const now = new Date()
  // on a weekend the coming two weeks
  const first = now.getDay() % 6 === 0 ? 1 : 0
  const weeks = [useQuery(timetableQ.week('me', 0, mondayIn(first))), useQuery(timetableQ.week('me', 0, mondayIn(first + 1)))]
  const today = isoDay(now)
  const minute = now.getHours() * 60 + now.getMinutes()
  const mine = (l: Lesson) => s.untis.includes(l.subject) && (l.date > today || (l.date === today && l.end > minute))
  const lessons = merged(weeks.flatMap((w) => w.data?.lessons ?? []).filter(mine))
  if (weeks.some((w) => w.isPending)) return <Skeleton className="h-16 rounded-lg" />
  if (!lessons.length) return <p className="text-sm text-muted-foreground">No lessons in the next two weeks</p>
  return (
    <ul className="space-y-1 text-sm">
      {lessons.slice(0, 6).map((l) => (
        <li key={`${l.date}${l.start}${l.subject}`} className="flex gap-3">
          <span className="w-28 shrink-0 text-muted-foreground">{day(l.date)}</span>
          <span className="w-24 shrink-0 font-mono">
            {clock(l.start)}–{clock(l.end)}
          </span>
          <span className={l.state === 'cancelled' ? 'text-muted-foreground line-through' : ''}>
            {l.subject} {l.rooms.map((r) => r.name).join(', ')} · {l.teachers.map((t) => t.name).join(', ')}
          </span>
          {l.state !== 'normal' && <span className="text-amber-400">{l.state === 'cancelled' ? 'Cancelled' : l.note || l.state}</span>}
        </li>
      ))}
    </ul>
  )
}

export function SubjectPage() {
  const { id } = useParams({ from: '/shell/subjects/$id' })
  const subjects = useQuery(subjectsQ.list())
  const { parts } = useParts()
  const courses = useQuery(q.courses())
  const tasks = useQuery(q.tasks())
  const books = useQuery(booksQ.shelf())
  const agenda = useQuery(absencesQ.agenda())
  const attendance = useQuery(absencesQ.attendance())
  const qc = useQueryClient()
  const navigate = useNavigate()
  const [editing, setEditing] = useState(false)
  useShortcutList([
    { keys: 'e', label: 'Edit the subject', run: () => setEditing((x) => !x) },
    { keys: 'u', label: 'All subjects', run: () => void navigate({ to: '/subjects' }) },
  ])

  const list = subjects.data?.subjects ?? []
  const s = list.find((x) => String(x.id) === id)
  if (subjects.isError) return <ErrorView error={subjects.error} retry={() => void subjects.refetch()} />
  if (subjects.isPending) return <Skeleton className="m-6 h-40 rounded-lg" />
  if (!s) return <p className="p-10 text-center text-muted-foreground">No such subject</p>

  const today = isoDay(new Date())
  const exams = (agenda.data?.agenda.exams ?? []).filter((e) => s.untis.includes(e.subject) && e.date >= today)
  const homework = (agenda.data?.agenda.homework ?? []).filter((h) => s.untis.includes(h.subject) && !h.completed && h.due >= today)
  const work = (tasks.data?.items ?? []).filter((t) => s.courses.includes(t.course.id) && worthDoing(t)).map((t) => ({ ...t, name: t.title }))
  const stats = (attendance.data?.subjects ?? []).filter((r) => r.subject === s.name || s.untis.includes(r.subject))
  const ownCourses = (courses.data?.items ?? []).filter((c) => s.courses.includes(c.id))
  const ownBooks = (books.data?.books ?? []).filter((b) => s.books.includes(String(b.id)))

  const run = async (action: () => Promise<unknown>, after?: () => void) => {
    try {
      await action()
      setEditing(false)
      after?.()
      await qc.invalidateQueries({ queryKey: ['subjects'] })
      await qc.invalidateQueries({ queryKey: ['absences', 'attendance'] })
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  return (
    <div className="tm-scroll mx-auto h-full max-w-3xl overflow-y-auto px-4 pb-10" style={tint(hueOf(s))}>
      <div className="flex h-14 items-center gap-2">
        <Button variant="ghost" size="icon-sm" asChild>
          <Link to="/subjects" aria-label="All subjects">
            <ChevronLeft />
          </Link>
        </Button>
        <h1 className="flex-1 truncate text-xl font-semibold text-(--subject-text)">{s.name}</h1>
        <span className="truncate font-mono text-sm text-muted-foreground">{s.untis.join(' ')}</span>
        <Button variant="ghost" size="sm" onClick={() => setEditing(!editing)}>
          <Pencil /> Edit <Kbd keys="e" className="ml-1" />
        </Button>
      </div>
      <div className="h-1 rounded-full bg-(--subject-line)" />

      {editing && (
        <div className="mt-4">
          <Editor
            value={{ name: s.name, hue: hueOf(s), untis: s.untis, courses: s.courses, books: s.books, hidden: s.hidden }}
            parts={parts}
            owner={(p) => list.find((o) => o.id !== s.id && o[p.kind].includes(p.key))}
            onSave={(v) => run(() => subjectsApi.update(s.id, v))}
            onDelete={() => run(() => subjectsApi.remove(s.id), () => void navigate({ to: '/subjects' }))}
            onCancel={() => setEditing(false)}
          />
        </div>
      )}

      {s.untis.length > 0 && (
        <Section title="Lessons">
          <Lessons s={s} />
        </Section>
      )}

      {(exams.length > 0 || homework.length > 0) && (
        <Section title="Exams and homework">
          <ul className="space-y-1.5 text-sm">
            {exams.map((e) => (
              <li key={`e${e.id}`} className="flex gap-3">
                <span className="w-28 shrink-0 text-muted-foreground">{day(e.date)}</span>
                <span className="font-medium text-primary">{e.kind || 'Exam'}</span>
                <span className="truncate">{e.name || e.text}</span>
              </li>
            ))}
            {homework.map((h) => (
              <li key={`h${h.id}`} className="flex gap-3">
                <span className="w-28 shrink-0 text-muted-foreground">{day(h.due)}</span>
                <span className="text-amber-400">Homework</span>
                <span className="truncate" title={h.text}>
                  {h.text}
                </span>
              </li>
            ))}
          </ul>
        </Section>
      )}

      {s.courses.length > 0 && (
        <Section title="Open work">
          {tasks.isPending ? (
            <Skeleton className="h-16 rounded-lg" />
          ) : work.length ? (
            <ul className="-mx-3">
              {work.map((t) => (
                <li key={t.id}>
                  <TaskRow t={t} />
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-sm text-muted-foreground">Nothing open</p>
          )}
        </Section>
      )}

      {stats.map((r) => (
        <Section key={r.subject} title="Attendance this semester">
          <p className="text-sm">
            <span className="font-semibold tabular-nums">{r.percent == null ? '-' : `${Math.round(r.percent)} %`}</span>
            <span className="text-muted-foreground">
              {' '}
              of {r.held} lessons; {r.excused} excused, {r.unexcused} unexcused
            </span>
            <Link to="/absences" className="ml-3 text-muted-foreground underline-offset-4 hover:text-foreground hover:underline">
              Absences
            </Link>
          </p>
        </Section>
      ))}

      {(ownCourses.length > 0 || ownBooks.length > 0) && (
        <Section title="Courses and books">
          <ul className="flex flex-wrap gap-2">
            {ownCourses.map((c) => {
              const to = courseLink(c)
              const label = c.source === 'moodle' ? courseTitle(c).title : c.name
              const cls = 'block rounded-md border border-(--subject-line) bg-(--subject-bg) px-3 py-1.5 text-sm'
              return (
                <li key={c.id}>
                  {to ? (
                    <Link {...to} className={cls}>
                      {label} <span className="text-xs text-muted-foreground">{c.source === 'moodle' ? 'Moodle' : 'Teams'}</span>
                    </Link>
                  ) : (
                    <span className={cls}>{label}</span>
                  )}
                </li>
              )
            })}
            {ownBooks.map((b) => (
              <li key={b.id}>
                <Link
                  to="/books/$bookId"
                  params={{ bookId: String(b.id) }}
                  className="flex items-center gap-1.5 rounded-md border border-(--subject-line) bg-(--subject-bg) px-3 py-1.5 text-sm"
                >
                  <BookOpen className="size-3.5" /> {b.name}
                </Link>
              </li>
            ))}
          </ul>
        </Section>
      )}

      {!s.untis.length && !s.courses.length && !s.books.length && (
        <p className="mt-10 text-center text-muted-foreground">Edit the subject to add its WebUntis codes, courses and books</p>
      )}
    </div>
  )
}
