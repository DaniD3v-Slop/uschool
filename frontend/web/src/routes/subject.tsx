// One subject's page (AI-written): its coming lessons, what is due, its teachers, the books being read, links to its
// courses and books, and the editor for its name, color, codes, courses and books.
import { useInfiniteQuery, useQueries, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from '@tanstack/react-router'
import { ChevronLeft, Loader2, Pencil } from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'
import { Empty } from '@/components/Empty'
import { ErrorView } from '@/components/ErrorView'
import { Row } from '@/components/PrefList'
import { SearchField } from '@/components/SearchField'
import { useSearchFilters } from '@/components/SearchFilters'
import { Section } from '@/components/Section'
import { Editor, useParts } from '@/components/SubjectEditor'
import { TaskList } from '@/components/TaskList'
import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { absencesQ, clock } from '@/lib/absences'
import { errorText } from '@/lib/api'
import { booksApi, booksQ, fold, lastPageKey } from '@/lib/books'
import { dueText } from '@/lib/format'
import { courseTitle } from '@/lib/moodle'
import { q } from '@/lib/query'
import { Kbd, useShortcutList } from '@/lib/shortcuts'
import { hueOf, subjectsApi, subjectsQ, tint, type Subject } from '@/lib/subjects'
import { worthDoing } from '@/lib/tasks'
import { useTeachers } from '@/lib/teachers'
import { isoDay, names, oddParts, useComing, type Block } from '@/lib/timetable'
import { cn, useDebounced } from '@/lib/utils'
import { useOpenChat } from './chats'
import { courseLink } from './courses'
import { HitRow, useCursor } from './search'
import { settingsQ } from '@/lib/settings'

const weekday = new Intl.DateTimeFormat('en-GB', { weekday: 'short' })

/** Today, Tomorrow, else the weekday and date. */
function dayText(iso: string) {
  const d = new Date()
  if (iso === isoDay(d)) return 'Today'
  d.setDate(d.getDate() + 1)
  if (iso === isoDay(d)) return 'Tomorrow'
  return `${weekday.format(new Date(`${iso}T12:00`))} ${iso.slice(8, 10)}.${iso.slice(5, 7)}.`
}

export function SubjectPage() {
  const { id } = useParams({ from: '/shell/subjects/$id' })
  const subjects = useQuery(subjectsQ.list())
  const s = subjects.data?.subjects.find((x) => String(x.id) === id)
  if (subjects.isError) return <ErrorView error={subjects.error} retry={() => void subjects.refetch()} />
  if (subjects.isPending) return <Skeleton className="m-6 h-40 rounded-lg" />
  if (!s) return <p className="p-10 text-center text-muted-foreground">There is no such subject</p>
  const long = subjects.data.untis.find((c) => s.untis.includes(c.code))?.name
  return <Page key={s.id} s={s} long={long && fold(long) !== fold(s.name) ? long : undefined} />
}

function Page({ s, long }: { s: Subject; long?: string }) {
  const [editing, setEditing] = useState(false)
  const [text, setText] = useState('')
  const term = useDebounced(text, 250)
  const found = useInfiniteQuery(q.search(term, { subject: s.id }))
  const cursor = useCursor(found.data?.pages.flatMap((p) => p.hits).length ?? 0, term)
  const filters = useSearchFilters(text, setText, { subjects: false })
  const navigate = useNavigate()
  useShortcutList([
    { keys: 'e', label: 'Edit the subject', run: () => setEditing((x) => !x) },
    { keys: 'u', label: 'All subjects', run: () => void navigate({ to: '/subjects' }) },
  ])

  return (
    <div className="tm-scroll mx-auto h-full max-w-2xl overflow-y-auto p-3 md:p-6" style={tint(hueOf(s))}>
      <div className="mb-3 flex items-center gap-2 px-2">
        <Button variant="ghost" size="icon-sm" className="-ml-2" asChild>
          <Link to="/subjects" aria-label="All subjects">
            <ChevronLeft />
          </Link>
        </Button>
        <h1 className="min-w-0 flex-1 truncate border-l-3 border-(--subject-line) pl-2 text-xl font-semibold" title={long}>
          {s.name}
          {long && <span className="ml-2 text-sm font-normal text-muted-foreground max-sm:hidden">{long}</span>}
        </h1>
        <Button variant={editing ? 'secondary' : 'ghost'} size="sm" onClick={() => setEditing(!editing)} aria-expanded={editing}>
          <Pencil /> Edit <Kbd keys="e" className="ml-1 max-md:hidden" />
        </Button>
      </div>

      {editing && <Edit s={s} done={() => setEditing(false)} />}

      <div className="mb-4 px-2">
        <div className="relative">
          <SearchField
            value={text}
            onChange={setText}
            placeholder={`Search ${s.name}`}
            shortcut={`Search ${s.name}`}
            onKeyDown={(e) => filters.onKey(e) || cursor.keys(e)}
            {...filters.field}
          />
          {filters.menu}
        </div>
        {filters.chips && <div className="mt-2">{filters.chips}</div>}
      </div>

      {term.trim().length >= 2 ? (
        <Hits s={s} term={term} at={cursor.at} />
      ) : (
        <div className="space-y-8 px-2 pt-2">
          <Lessons s={s} />
          <Due s={s} />
          <Teachers s={s} />
          <Courses s={s} />
        </div>
      )}
    </div>
  )
}

/** The subject's files, tasks and book pages that match the words. */
function Hits({ s, term, at }: { s: Subject; term: string; at: number }) {
  const found = useInfiniteQuery(q.search(term, { subject: s.id }))
  const hits = found.data?.pages.flatMap((p) => p.hits) ?? []
  if (found.error) return <ErrorView error={found.error} retry={() => void found.refetch()} />
  if (found.isPending) return <Loader2 className="mx-auto mt-10 animate-spin text-muted-foreground" />
  if (hits.length === 0) return <Empty>Nothing found in {s.name}</Empty>
  return (
    <div className="flex flex-col">
      <ul className="flex flex-col gap-1">
        {hits.map((h, i) => (
          <li key={`${h.kind}:${h.id}:${h.page ?? ''}`}>
            <HitRow hit={h} term={term} data-pick={i} data-active={at === i} />
          </li>
        ))}
      </ul>
      {found.hasNextPage && (
        <Button variant="secondary" className="mt-3 self-center" disabled={found.isFetchingNextPage} onClick={() => void found.fetchNextPage()}>
          More
        </Button>
      )}
    </div>
  )
}

/** The editor under the title; saving or deleting refreshes the subjects. */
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
    <Editor
      id={s.id}
      value={{ name: s.name, hue: s.hue, untis: s.untis, courses: s.courses, books: s.books, hidden: s.hidden }}
      parts={parts}
      owner={(p) => list.find((o) => o.id !== s.id && o[p.kind].includes(p.key))}
      onSave={(v) => run(() => subjectsApi.update(s.id, v))}
      onDelete={() => run(() => subjectsApi.remove(s.id), () => void navigate({ to: '/subjects' }))}
      onCancel={done}
    />
  )
}

/** The next lessons of the subject, the first one stressed, and how much of it was attended. */
function Lessons({ s }: { s: Subject }) {
  const coming = useComing()
  const attendance = useQuery(absencesQ.attendance())
  const lessons = coming.lessons.filter((l) => s.untis.includes(l.subject)).slice(0, 5)
  const stats = (attendance.data?.subjects ?? []).find((r) => r.subject === s.name || s.untis.includes(r.subject))
  const next = lessons.find((l) => l.state !== 'cancelled')
  const varied = new Set(lessons.map((l) => names(l.teachers))).size > 1

  return (
    <Section title="Lessons">
      {!s.untis.length ? (
        <p className="text-sm text-muted-foreground">Add its WebUntis codes under Edit to see its lessons</p>
      ) : coming.pending ? (
        <Skeleton className="h-24 rounded-lg" />
      ) : lessons.length ? (
        <ul className="text-sm tabular-nums">
          {lessons.map((l) => (
            <LessonRow key={`${l.date}${l.start}`} l={l} next={l === next} teachersVary={varied} />
          ))}
        </ul>
      ) : (
        <p className="text-sm text-muted-foreground">None in the next two weeks</p>
      )}
      {stats?.percent != null && (
        <p className="mt-2 text-xs text-muted-foreground">
          Attended {Math.round(stats.percent)} % of {stats.held} lessons this semester ·{' '}
          <Link to="/absences" search={{ tab: 'attendance' }} className="underline underline-offset-4 hover:text-foreground">
            Attendance
          </Link>
        </p>
      )}
    </Section>
  )
}

/** The teachers show only when they differ between the lessons, e.g. for a substitute. */
function LessonRow({ l, next, teachersVary }: { l: Block; next: boolean; teachersVary: boolean }) {
  const teachers = useTeachers()
  return (
    <li className={cn('py-1', l.state === 'cancelled' && 'text-muted-foreground line-through')}>
      <p className="flex items-baseline gap-3">
        <span className={cn('w-24 shrink-0', next && 'font-semibold')}>{dayText(l.date)}</span>
        <span className={cn('w-24 shrink-0 font-mono', !next && 'text-muted-foreground')}>
          {clock(l.start)}–{clock(l.end)}
        </span>
        <span className="w-16 shrink-0 font-mono">{names(l.rooms)}</span>
        {teachersVary && <span className="min-w-0 flex-1 truncate text-muted-foreground">{l.teachers.map((t) => teachers.get(t.name)?.name ?? t.name).join(', ')}</span>}
      </p>
      {oddParts(l).map((p) => (
        <p key={p.start} className="pl-27 text-xs text-muted-foreground">
          <span className="font-mono">
            {clock(p.start)}–{clock(p.end)}
          </span>{' '}
          {p.state}
        </p>
      ))}
    </li>
  )
}

/** Homework and open tasks of the subject, then its exams. */
function Due({ s }: { s: Subject }) {
  const tasks = useQuery(q.tasks())
  const agenda = useQuery(absencesQ.agenda())
  const today = isoDay(new Date())
  const exams = (agenda.data?.agenda.exams ?? []).filter((e) => s.untis.includes(e.subject) && e.date >= today)
  const homework = (agenda.data?.agenda.homework ?? []).filter((h) => s.untis.includes(h.subject) && !h.completed && h.due >= today)
  const work = (tasks.data?.items ?? []).filter((t) => s.courses.includes(t.course.id) && worthDoing(t))
  const date = (iso: string) => <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{dayText(iso)}</span>

  return (
    <Section title="Due">
      {tasks.isPending || agenda.isPending ? (
        <Skeleton className="h-20 rounded-lg" />
      ) : !exams.length && !homework.length && !work.length ? (
        <p className="text-sm text-muted-foreground">Nothing due</p>
      ) : (
        <div className="-mx-2">
          {homework.map((h) => (
            <Row lead={null} key={h.id} name={h.text || 'Homework'} sub="Homework" end={date(h.due)} link={{ to: '/timetable', search: { week: h.due } }} />
          ))}
          <TaskList items={work} bare />
          {exams.map((e) => {
            const due = dueText(`${e.date}T${clock(e.start)}`)
            return (
              <Row
                lead={null}
                key={e.id}
                name={e.name || e.kind || 'Exam'}
                sub={e.text && e.text !== e.name ? `Exam · ${e.text}` : 'Exam'}
                end={<span className={cn('shrink-0 text-xs', due.soon ? 'text-primary' : 'text-muted-foreground')}>{due.text}</span>}
                link={{ to: '/timetable', search: { week: e.date } }}
              />
            )
          })}
        </div>
      )}
    </Section>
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
      <ul className="-mx-2">
        {codes.map((code) => {
          const t = teachers.get(code)
          return (
            <li key={code} className="flex items-center gap-1 rounded-lg px-2 py-1.5 text-sm">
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

/** The page a book was last read at, with its chapter from the book's contents. */
function useReading(ids: number[]) {
  const settings = useQuery(settingsQ).data
  const at = ids.map((id) => ({ id, page: Number(settings?.[lastPageKey(id)]) })).filter((b) => b.page > 1)
  const books = useQueries({ queries: at.map((b) => ({ queryKey: ['book', 'read', b.id], queryFn: () => booksApi.book(b.id), staleTime: 10 * 60_000 })) })
  return new Map(
    at.map((b, i) => {
      const book = books[i].data
      const chapter = book?.toc.findLast((t) => t.page <= b.page)?.title
      const label = book?.pages[b.page - 1]?.label || String(b.page)
      return [b.id, [chapter, `p. ${label}`].filter(Boolean).join(' · ')]
    }),
  )
}

/** Books read before, with where reading stopped; the subject's other courses and books as plain links. */
function Courses({ s }: { s: Subject }) {
  const courses = useQuery(q.courses())
  const books = useQuery({ ...booksQ.shelf(), enabled: s.books.length > 0 })
  const own = (courses.data?.items ?? []).filter((c) => s.courses.includes(c.id))
  const shelf = (books.data?.books ?? []).filter((b) => s.books.includes(String(b.id)))
  const reading = useReading(shelf.map((b) => b.id))
  const unread = shelf.filter((b) => !reading.has(b.id))
  const link = 'underline decoration-border underline-offset-4 hover:text-foreground'

  return (
    <>
      {reading.size > 0 && (
        <Section title="Reading">
          <div className="-mx-2">
            {shelf
              .filter((b) => reading.has(b.id))
              .map((b) => (
                <Row lead={null} key={b.id} name={b.name} sub={reading.get(b.id)} link={{ to: '/books/$bookId', params: { bookId: String(b.id) } }} />
              ))}
          </div>
        </Section>
      )}
      {(own.length > 0 || unread.length > 0) && (
        <p className="flex flex-wrap gap-x-4 gap-y-1 text-sm text-muted-foreground">
          {own.map((c) => {
            const to = courseLink(c)
            const name = `${c.source === 'moodle' ? courseTitle(c).title : c.name} on ${c.source === 'moodle' ? 'Moodle' : 'Teams'}`
            if (to?.to === '/moodle/$courseId') return <Link key={c.id} className={link} to={to.to} params={to.params}>{name}</Link>
            if (to) return <Link key={c.id} className={link} to={to.to} params={to.params}>{name}</Link>
            return <span key={c.id}>{name}</span>
          })}
          {unread.map((b) => (
            <Link key={b.id} className={link} to="/books/$bookId" params={{ bookId: String(b.id) }}>
              {b.name}
            </Link>
          ))}
        </p>
      )}
    </>
  )
}
