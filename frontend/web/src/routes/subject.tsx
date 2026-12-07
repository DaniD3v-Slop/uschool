// One subject as a room (AI-written): its next lesson on the cover, what is due, its lessons, teachers, courses,
// books and the mail its teachers sent; the subject itself is edited in place.
import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from '@tanstack/react-router'
import { Loader2, Pencil } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'
import { ErrorView } from '@/components/ErrorView'
import { Row } from '@/components/PrefList'
import { Section } from '@/components/Section'
import { Editor, useParts } from '@/components/SubjectEditor'
import { TaskList } from '@/components/TaskList'
import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { absencesQ, clock } from '@/lib/absences'
import { errorText } from '@/lib/api'
import { booksQ, fold } from '@/lib/books'
import { shortTime } from '@/lib/format'
import { courseTitle } from '@/lib/moodle'
import { q } from '@/lib/query'
import { Kbd, useShortcutList } from '@/lib/shortcuts'
import { hueOf, subjectsApi, subjectsQ, tint, type Subject } from '@/lib/subjects'
import { worthDoing } from '@/lib/tasks'
import { useTeachers } from '@/lib/teachers'
import { heldFrom, isoDay, names, oddParts, useComing, type Block } from '@/lib/timetable'
import { cn } from '@/lib/utils'
import { useOpenChat } from './chats'
import { courseLink } from './courses'

const weekday = new Intl.DateTimeFormat('en-GB', { weekday: 'short' })
const dayMonth = (iso: string) => `${weekday.format(new Date(`${iso}T12:00`))} ${iso.slice(8, 10)}.${iso.slice(5, 7)}.`

/** Today, Tomorrow, else the weekday and date. */
function dayName(iso: string) {
  const d = new Date()
  if (iso === isoDay(d)) return 'Today'
  d.setDate(d.getDate() + 1)
  return iso === isoDay(d) ? 'Tomorrow' : dayMonth(iso)
}

export function SubjectPage() {
  const { id } = useParams({ from: '/shell/subjects/$id' })
  const subjects = useQuery(subjectsQ.list())
  const s = subjects.data?.subjects.find((x) => String(x.id) === id)
  if (subjects.isError) return <ErrorView error={subjects.error} retry={() => void subjects.refetch()} />
  if (subjects.isPending) return <Skeleton className="m-6 h-40 rounded-lg" />
  if (!s) return <p className="p-10 text-center text-muted-foreground">There is no such subject</p>
  return <Room key={s.id} s={s} long={subjects.data.untis.find((c) => s.untis.includes(c.code))?.name} />
}

function Room({ s, long }: { s: Subject; long?: string }) {
  const coming = useComing()
  const lessons = coming.lessons.filter((l) => s.untis.includes(l.subject))
  const next = lessons.find((l) => heldFrom(l) != null)
  const [editing, setEditing] = useState(false)
  const navigate = useNavigate()
  useShortcutList([
    { keys: 'e', label: 'Edit the subject', run: () => setEditing((x) => !x) },
    { keys: 'u', label: 'All subjects', run: () => void navigate({ to: '/subjects' }) },
  ])

  return (
    <div className="tm-scroll h-full overflow-y-auto" style={tint(hueOf(s))}>
      <header className="bg-(--subject-bg) px-4 pt-7 pb-6 md:px-8">
        <div className="mx-auto max-w-5xl">
          <div className="flex flex-wrap items-baseline gap-x-6 gap-y-2">
            <h1 className="text-3xl font-semibold tracking-tight text-(--subject-text)">{s.name}</h1>
            {next && <Next l={next} />}
            <Button variant="ghost" size="sm" className="ml-auto self-center" onClick={() => setEditing(!editing)} aria-expanded={editing}>
              <Pencil /> Edit <Kbd keys="e" className="ml-1 max-md:hidden" />
            </Button>
          </div>
          {long && fold(long) !== fold(s.name) && <p className="mt-1 text-sm text-(--subject-text)/80">{long}</p>}
        </div>
      </header>

      {editing && <Edit s={s} done={() => setEditing(false)} />}

      <div className="mx-auto grid max-w-5xl gap-x-12 gap-y-10 px-4 py-8 md:grid-cols-[minmax(0,1.5fr)_minmax(0,1fr)] md:px-8">
        <Main s={s} />
        <aside className="space-y-10">
          <Section title="Lessons">
            <Lessons s={s} lessons={lessons} pending={coming.pending} />
          </Section>
          <Teachers s={s} />
          <CoursesAndBooks s={s} />
        </aside>
      </div>
    </div>
  )
}

/** The next lesson as one line on the cover: day, time, room, teachers. */
function Next({ l }: { l: Block }) {
  const teachers = useTeachers()
  const now = new Date()
  const start = heldFrom(l)!
  const running = l.date === isoDay(now) && start <= now.getHours() * 60 + now.getMinutes()
  return (
    <p className="order-last flex w-full flex-wrap items-baseline gap-x-3 text-sm text-(--subject-text) md:order-none md:w-auto" aria-label="Next lesson">
      <span>{running ? 'Now' : dayName(l.date)}</span>
      <span className="font-mono text-lg font-medium">{clock(start)}</span>
      <span className="font-mono">{names(l.rooms)}</span>
      <span>{l.teachers.map((t) => teachers.get(t.name)?.name ?? t.name).join(', ')}</span>
    </p>
  )
}

/** The editor under the cover; saving or deleting refreshes the subjects. */
function Edit({ s, done }: { s: Subject; done: () => void }) {
  const subjects = useQuery(subjectsQ.list())
  const { parts } = useParts()
  const qc = useQueryClient()
  const navigate = useNavigate()
  const list = subjects.data?.subjects ?? []
  const run = async (action: () => Promise<unknown>, after?: () => void) => {
    try {
      await action()
      done()
      after?.()
      await qc.invalidateQueries({ queryKey: ['subjects'] })
      await qc.invalidateQueries({ queryKey: ['absences', 'attendance'] })
    } catch (e) {
      toast.error(errorText(e))
    }
  }
  return (
    <div className="mx-auto max-w-5xl px-4 pt-6 md:px-8">
      <Editor
        value={{ name: s.name, hue: hueOf(s), untis: s.untis, courses: s.courses, books: s.books, hidden: s.hidden }}
        parts={parts}
        owner={(p) => list.find((o) => o.id !== s.id && o[p.kind].includes(p.key))}
        onSave={(v) => run(() => subjectsApi.update(s.id, v))}
        onDelete={() => run(() => subjectsApi.remove(s.id), () => void navigate({ to: '/subjects' }))}
        onCancel={done}
      />
    </div>
  )
}

/** What is due, coming exams and the teachers' mail; empty parts say so in one line below. */
function Main({ s }: { s: Subject }) {
  const tasks = useQuery(q.tasks())
  const agenda = useQuery(absencesQ.agenda())
  const inbox = useInfiniteQuery(q.mailList('inbox', ''))
  const teachers = useTeachers()
  const today = isoDay(new Date())

  const homework = (agenda.data?.agenda.homework ?? []).filter((h) => s.untis.includes(h.subject) && !h.completed && h.due >= today)
  const exams = (agenda.data?.agenda.exams ?? []).filter((e) => s.untis.includes(e.subject) && e.date >= today)
  const work = (tasks.data?.items ?? []).filter((t) => s.courses.includes(t.course.id) && worthDoing(t))
  const addresses = new Set(
    teachers.codes
      .filter((c) => teachers.subject(c)?.id === s.id)
      .map((c) => teachers.get(c)?.address?.toLowerCase())
      .filter(Boolean),
  )
  const mail = (inbox.data?.pages[0]?.messages ?? []).filter((m) => addresses.has(m.from.address.toLowerCase())).slice(0, 8)

  const loading = tasks.isPending || agenda.isPending
  const todo = homework.length + work.filter((t) => !t.hidden).length
  const quiet = [!loading && !todo && 'Nothing to do.', inbox.data && !mail.length && 'No mail from its teachers in the inbox.'].filter(Boolean).join(' ')

  return (
    <div className="space-y-10">
      {(loading || todo > 0) && (
        <Section title="To do">
          {loading ? (
            <Skeleton className="h-24 rounded-lg" />
          ) : (
            <div className="-mx-3">
              {homework.map((h) => (
                <Row lead={null}
                  key={h.id}
                  className="px-3"
                  name={h.text || 'Homework'}
                  sub="Homework from WebUntis"
                  end={<span className="shrink-0 text-xs text-muted-foreground">{dayMonth(h.due)}</span>}
                  link={{ to: '/timetable', search: { week: h.due } }}
                />
              ))}
              <TaskList items={work} bare />
            </div>
          )}
        </Section>
      )}

      {exams.length > 0 && (
        <Section title="Exams">
          <ul className="space-y-2 text-sm">
            {exams.map((e) => (
              <li key={e.id} className="flex items-baseline gap-3">
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-medium">{e.name || e.kind || 'Exam'}</span>
                  {e.text && e.text !== e.name && <span className="block truncate text-[13px] text-muted-foreground">{e.text}</span>}
                </span>
                <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                  {dayMonth(e.date)} {clock(e.start)}
                </span>
              </li>
            ))}
          </ul>
        </Section>
      )}

      {mail.length > 0 && (
        <Section title="Mail from its teachers">
          <div className="-mx-3">
            {mail.map((m) => (
              <Row lead={null}
                key={m.id}
                className="px-3"
                name={m.subject || '(no subject)'}
                sub={`${m.from.name} · ${m.preview}`}
                meta={shortTime(m.time)}
                unread={!m.read}
                link={{ to: '/mail/$id', params: { id: m.id } }}
              />
            ))}
          </div>
        </Section>
      )}

      {quiet && <p className="text-sm text-muted-foreground">{quiet}</p>}
    </div>
  )
}

/** The coming lessons, cancelled ones struck out, and how much of the subject was attended. */
function Lessons({ s, lessons, pending }: { s: Subject; lessons: Block[]; pending: boolean }) {
  const attendance = useQuery(absencesQ.attendance())
  const stats = (attendance.data?.subjects ?? []).find((r) => r.subject === s.name || s.untis.includes(r.subject))
  if (!s.untis.length) return <p className="text-sm text-muted-foreground">Add its WebUntis codes under Edit to see its lessons</p>
  if (pending) return <Skeleton className="h-24 rounded-lg" />
  return (
    <>
      {lessons.length ? (
        <ul className="space-y-1.5 text-sm tabular-nums">
          {lessons.slice(0, 6).map((l) => (
            <li key={`${l.date}${l.start}${l.subject}`}>
              <p className={cn('flex gap-4', l.state === 'cancelled' && 'text-muted-foreground line-through')}>
                <span className="w-20 shrink-0">{dayMonth(l.date)}</span>
                <span className="shrink-0 font-mono text-muted-foreground">
                  {clock(l.start)}–{clock(l.end)}
                </span>
                <span className="min-w-0 flex-1 truncate text-right font-mono">{names(l.rooms)}</span>
              </p>
              {oddParts(l).map((p) => (
                <p key={p.start} className="pl-24 text-xs text-muted-foreground">
                  <span className="font-mono">
                    {clock(p.start)}–{clock(p.end)}
                  </span>{' '}
                  {p.state}
                </p>
              ))}
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-sm text-muted-foreground">None in the next two weeks</p>
      )}
      {stats?.percent != null && (
        <p className="mt-3 text-sm text-muted-foreground">
          Attended <span className="text-foreground tabular-nums">{Math.round(stats.percent)} %</span> of {stats.held} lessons this semester.{' '}
          <Link to="/absences" className="underline underline-offset-4 hover:text-foreground">
            Absences
          </Link>
        </p>
      )}
    </>
  )
}

/** Who teaches it, with a chat or a mail to each. */
function Teachers({ s }: { s: Subject }) {
  const teachers = useTeachers()
  const { open, opening } = useOpenChat()
  const codes = teachers.codes.filter((c) => teachers.subject(c)?.id === s.id)
  if (!codes.length) return null
  return (
    <Section title="Teachers">
      <ul className="space-y-1 text-sm">
        {codes.map((code) => {
          const t = teachers.get(code)
          return (
            <li key={code} className="flex items-center gap-1">
              <span className="min-w-0 flex-1 truncate">{t?.name ?? code}</span>
              {t?.person && (
                <Button variant="ghost" size="xs" disabled={!!opening} onClick={() => void open(t.person!)}>
                  {opening === t.person && <Loader2 className="animate-spin" />} Chat
                </Button>
              )}
              {t?.address && (
                <Button variant="ghost" size="xs" asChild>
                  <Link to="/mail" search={{ compose: true, to: `${t.name} <${t.address}>` }}>
                    Mail
                  </Link>
                </Button>
              )}
            </li>
          )
        })}
      </ul>
    </Section>
  )
}

function CoursesAndBooks({ s }: { s: Subject }) {
  const courses = useQuery(q.courses())
  const books = useQuery({ ...booksQ.shelf(), enabled: s.books.length > 0 })
  const own = (courses.data?.items ?? []).filter((c) => s.courses.includes(c.id))
  const shelf = (books.data?.books ?? []).filter((b) => s.books.includes(String(b.id)))
  if (!own.length && !shelf.length) return null
  const kind = (text: string) => <span className="shrink-0 text-xs text-muted-foreground">{text}</span>
  return (
    <Section title="Courses and books">
      <div className="-mx-3">
        {own.map((c) => {
          const to = courseLink(c)
          const name = c.source === 'moodle' ? courseTitle(c).title : c.name
          const end = kind(c.source === 'moodle' ? 'Moodle' : 'Teams')
          if (to?.to === '/moodle/$courseId') return <Row lead={null} key={c.id} className="px-3" name={name} end={end} link={{ to: to.to, params: to.params }} />
          if (to) return <Row lead={null} key={c.id} className="px-3" name={name} end={end} link={{ to: to.to, params: to.params }} />
          return <Row lead={null} key={c.id} className="px-3" name={name} end={end} />
        })}
        {shelf.map((b) => (
          <Row lead={null} key={b.id} className="px-3" name={b.name} end={kind('Book')} link={{ to: '/books/$bookId', params: { bookId: String(b.id) } }} />
        ))}
      </div>
    </Section>
  )
}
