// The timetable (AI-written): any week of the own timetable or of a class, teacher or room, lessons in their
// subject's color. A lesson opens its details beside the week; its classes, teachers and rooms open their timetables.
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronLeft, ChevronRight, Search, X } from 'lucide-react'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { ErrorView } from '@/components/ErrorView'
import { KeyTip } from '@/components/KeyTip'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { absencesApi, absencesQ, clock } from '@/lib/absences'
import { ApiError } from '@/lib/api'
import { fold } from '@/lib/books'
import { q } from '@/lib/query'
import { hueOf, subjectTint, tint, useSubjectIndex, type Subject } from '@/lib/subjects'
import { moodleIds, teamsIds } from '@/lib/tasks'
import { merged, names, timetableQ, type Element, type Kind, type Lesson } from '@/lib/timetable'
import type { Schemas, Task } from '@/lib/types'
import { Kbd, useShortcutList } from '@/lib/shortcuts'
import { cn, tabClass } from '@/lib/utils'
import { worthDoing } from './assignments'

type Exam = Schemas['untis.Exam']
type Homework = Schemas['untis.Homework']

const pad = (n: number) => String(n).padStart(2, '0')
const isoDay = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
const addDays = (iso: string, n: number) => {
  const d = new Date(`${iso}T12:00`)
  d.setDate(d.getDate() + n)
  return isoDay(d)
}
const mondayOf = (iso: string) => addDays(iso, -((new Date(`${iso}T12:00`).getDay() + 6) % 7))
const startOf = (s: { date: string; start: number }) => new Date(`${s.date}T${clock(s.start)}`)
const weekday = new Intl.DateTimeFormat('en-GB', { weekday: 'short' })
const longDay = new Intl.DateTimeFormat('en-GB', { weekday: 'long', day: 'numeric', month: 'long' })
const dayMonth = (iso: string) => `${iso.slice(8, 10)}.${iso.slice(5, 7)}.`
const PX = 1.1
// The week fills the screen down to this time at most; later lessons scroll.
const SHOWN_UNTIL = 20 * 60

const KIND_NAME = { class: 'Class', teacher: 'Teacher', room: 'Room' } as const

/** Where a week lies from the current one: "This week", "Next week", "In 3 weeks", "2 weeks ago". */
function relativeWeek(monday: string, today: string) {
  const n = Math.round((new Date(`${monday}T12:00`).getTime() - new Date(`${mondayOf(today)}T12:00`).getTime()) / (7 * 864e5))
  if (n === 0) return 'This week'
  if (n === 1) return 'Next week'
  if (n === -1) return 'Last week'
  return n > 0 ? `In ${n} weeks` : `${-n} weeks ago`
}

/** Re-renders every 15 seconds so the time line and the next lesson move. */
function useNow() {
  const [now, setNow] = useState(() => new Date())
  useEffect(() => {
    const t = setInterval(() => setNow(new Date()), 15_000)
    return () => clearInterval(t)
  }, [])
  return now
}

/** 7 -> "7 min", 65 -> "1 h 5 min", 3000 -> "2 days" */
function span(min: number) {
  if (min < 60) return `${min} min`
  if (min < 24 * 60) return `${Math.floor(min / 60)} h${min % 60 ? ` ${min % 60} min` : ''}`
  const days = Math.round(min / (24 * 60))
  return days === 1 ? '1 day' : `${days} days`
}

/** Lessons of one day side by side where they overlap, as column index and count. */
function lanes(lessons: Lesson[]) {
  const overlap = (a: Lesson, b: Lesson) => a.start < b.end && b.start < a.end
  const placed = lessons.map((s) => ({ s, lane: 0, of: 1 }))
  for (const [i, p] of placed.entries()) {
    const before = placed.slice(0, i).filter((o) => overlap(o.s, p.s))
    while (before.some((o) => o.lane === p.lane)) p.lane++
  }
  for (const p of placed) p.of = 1 + Math.max(...placed.filter((o) => overlap(o.s, p.s)).map((o) => o.lane))
  return placed
}

const title = (s: Lesson) => s.subjectLong || s.subject || s.note || 'Event'
const cancelled = (s: Lesson) => s.state === 'cancelled'
const keyOf = (s: Lesson) => `${s.date}${s.start}${s.subject}${names(s.classes)}`

/** The subject's own hue, else one from the WebUntis code, so every lesson has a stable color. */
function useHue() {
  const index = useSubjectIndex()
  return (code: string): { hue: number; subject?: Subject } => {
    const subject = code ? index.untis(code) : undefined
    return { hue: subject ? hueOf(subject) : hueOf({ name: code || '?', hue: null }), subject }
  }
}

function NextLesson({ lessons, now }: { lessons: Lesson[]; now: Date }) {
  const next = lessons.find((s) => !cancelled(s) && startOf(s) > now)
  if (!next) return null
  const min = Math.max(1, Math.ceil((startOf(next).getTime() - now.getTime()) / 60_000))
  return (
    <p className="truncate text-sm text-muted-foreground">
      <span className="text-foreground">{next.subject || title(next)}</span> in <span className="font-mono text-primary">{span(min)}</span>
      {next.rooms.length > 0 && <>, {names(next.rooms)}</>}
    </p>
  )
}

function Deadline({ t }: { t: Task }) {
  const mark = subjectTint(useSubjectIndex().course(t.course.id))
  const due = new Date(t.due!)
  const props = {
    style: mark.style,
    title: `${t.title}, ${t.course.name}`,
    className: cn('flex items-baseline gap-2 rounded-sm bg-muted/60 px-1.5 py-1 text-xs hover:bg-accent', mark.className),
    children: (
      <>
        <span className="min-w-0 flex-1 truncate">{t.title}</span>
        <span className="shrink-0 font-mono text-[11px] text-muted-foreground">{clock(due.getHours() * 60 + due.getMinutes())}</span>
      </>
    ),
  }
  if (t.source === 'moodle') {
    const { courseId, cmid } = moodleIds(t)
    return <Link to="/moodle/$courseId" params={{ courseId }} search={{ a: cmid }} {...props} />
  }
  return <Link to="/assignments/$classId/$id" params={teamsIds(t)} {...props} />
}

/** Who else is in a lesson, depending on whose timetable it is. */
const others = (s: Lesson, kind: Kind) =>
  kind === 'teacher' ? names(s.classes) : kind === 'room' ? `${names(s.classes)} ${names(s.teachers)}` : names(s.teachers)

function Cell({
  s,
  kind,
  hue,
  exam,
  due,
  past,
  open,
  px,
  onOpen,
}: {
  s: Lesson
  kind: Kind
  hue: number
  px: number
  exam?: Exam
  due: Homework[]
  past: boolean
  open: boolean
  onOpen: () => void
}) {
  const height = (s.end - s.start) * px
  const isExam = !!exam || s.state === 'exam'
  return (
    <button
      onClick={onOpen}
      style={tint(hue)}
      className={cn(
        'block h-full w-full overflow-hidden rounded-sm border-l-3 border-(--subject-line) bg-(--subject-bg) px-1.5 py-1 text-left text-xs leading-tight',
        cancelled(s) && 'bg-[repeating-linear-gradient(135deg,var(--subject-bg)_0_6px,transparent_6px_12px)] opacity-60',
        isExam && 'ring-1 ring-primary ring-inset',
        past && !open && 'opacity-50',
        open && 'ring-2 ring-foreground',
      )}
    >
      {isExam && (
        <p className="mb-0.5 flex min-w-0 items-center gap-1.5">
          <span className="rounded-sm bg-primary px-1 text-[10px] leading-4 font-semibold text-primary-foreground uppercase">Exam</span>
          {exam?.kind && <span className="truncate font-medium text-primary">{exam.kind}</span>}
        </p>
      )}
      <p className="flex gap-1.5">
        <span className={cn('truncate font-semibold text-(--subject-text)', cancelled(s) && 'text-muted-foreground')}>{s.subject || title(s)}</span>
        <span className="truncate text-muted-foreground">{names(s.rooms)}</span>
      </p>
      {height > 40 && <p className="truncate text-muted-foreground">{others(s, kind)}</p>}
      {exam?.name && exam.name !== s.subject && <p className="truncate">{exam.name}</p>}
      {due.map((h) => (
        <p key={h.id} className="truncate text-amber-400">
          Due: {h.text || 'homework'}
        </p>
      ))}
      {s.state === 'changed' && height > 60 && <p className="truncate text-amber-400">{s.note || 'Changed'}</p>}
      {cancelled(s) && <p className="truncate text-muted-foreground">Cancelled</p>}
    </button>
  )
}

/** Finds a timetable to open: the own one, a class, a teacher or a room. */
function Picker({ current, onPick }: { current: string; onPick: (kind: Kind, e?: Element) => void }) {
  const field = useRef<HTMLInputElement>(null)
  useShortcutList([{ keys: '/', label: 'Open a timetable', run: () => field.current?.focus() }])
  const elements = useQuery(timetableQ.elements())
  const [term, setTerm] = useState('')
  const [open, setOpen] = useState(false)
  const [at, setAt] = useState(0)
  const t = fold(term.trim())

  const hits = useMemo(() => {
    const all: { kind: Kind; e?: Element }[] = [
      { kind: 'me' },
      ...(['class', 'teacher', 'room'] as const).flatMap((kind) =>
        (elements.data?.[kind === 'class' ? 'classes' : kind === 'teacher' ? 'teachers' : 'rooms'] ?? []).map((e) => ({ kind, e })),
      ),
    ]
    if (!t) return all.slice(0, 1)
    return all.filter((h) => (h.e ? fold(`${h.e.name} ${h.e.long}`).includes(t) : fold('my timetable').includes(t))).slice(0, 30)
  }, [elements.data, t])

  const pick = (h: { kind: Kind; e?: Element }) => {
    onPick(h.kind, h.e)
    setTerm('')
    setOpen(false)
  }

  return (
    <div className="relative w-full max-w-md">
      <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
      <Input
        ref={field}
        className="pl-8 pr-8"
        placeholder={current}
        aria-label="Open a timetable"
        value={term}
        onFocus={() => setOpen(true)}
        onBlur={() => setTimeout(() => setOpen(false), 150)}
        onChange={(e) => {
          setTerm(e.target.value)
          setAt(0)
          setOpen(true)
        }}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown') setAt((i) => Math.min(i + 1, hits.length - 1))
          else if (e.key === 'ArrowUp') setAt((i) => Math.max(i - 1, 0))
          else if (e.key === 'Enter' && hits[at]) pick(hits[at])
          else if (e.key === 'Escape') e.currentTarget.blur()
          else return
          e.preventDefault()
        }}
      />
      {!term && <Kbd keys="/" className="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2" />}
      {open && (
        <ul className="absolute top-full z-30 mt-1 max-h-80 w-full overflow-y-auto rounded-md border bg-popover p-1 shadow-lg">
          {hits.map((h, i) => (
            <li key={h.e ? `${h.kind}${h.e.id}` : 'me'}>
              <button
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => pick(h)}
                className={cn('flex w-full items-baseline gap-2 rounded-sm px-2 py-1.5 text-left text-sm', i === at && 'bg-accent')}
              >
                <span className="font-medium">{h.e ? h.e.name : 'My timetable'}</span>
                {h.e && h.e.long !== h.e.name && <span className="truncate text-muted-foreground">{h.e.long}</span>}
                {h.kind !== 'me' && <span className="ml-auto shrink-0 text-xs text-muted-foreground">{KIND_NAME[h.kind]}</span>}
              </button>
            </li>
          ))}
          {t && !hits.length && <li className="px-2 py-1.5 text-sm text-muted-foreground">{elements.isPending ? 'Loading' : 'Nothing found'}</li>}
          {!t && <li className="px-2 py-1.5 text-xs text-muted-foreground">Type a class, teacher or room</li>}
        </ul>
      )}
    </div>
  )
}

/** One lesson in full, with links to the timetables of everyone in it. */
function Details({
  s,
  week,
  hue,
  subject,
  exam,
  due,
  onClose,
}: {
  s: Lesson
  week: string
  hue: number
  subject?: Subject
  exam?: Exam
  due: Homework[]
  onClose: () => void
}) {
  const people = [
    ['class', 'Classes', s.classes],
    ['teacher', 'Teachers', s.teachers],
    ['room', 'Rooms', s.rooms],
  ] as const
  return (
    <aside
      style={tint(hue)}
      className="fixed inset-x-0 bottom-0 z-40 max-h-[70vh] overflow-y-auto border-t border-(--subject-line) bg-card p-4 md:static md:z-auto md:max-h-none md:w-80 md:shrink-0 md:border-t-0 md:border-l"
    >
      <div className="flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <h2 className="font-semibold text-(--subject-text)">{title(s)}</h2>
          <p className="text-sm text-muted-foreground">
            {longDay.format(new Date(`${s.date}T12:00`))}, <span className="font-mono">{clock(s.start)}–{clock(s.end)}</span>
          </p>
        </div>
        <Button variant="ghost" size="icon-xs" onClick={onClose} aria-label="Close">
          <X />
        </Button>
      </div>

      {s.state !== 'normal' && (
        <p className={cn('mt-3 text-sm', s.state === 'cancelled' ? 'text-muted-foreground' : 'text-amber-400')}>
          {{ cancelled: 'Cancelled', changed: 'Changed', exam: 'Exam', event: 'Event' }[s.state]}
        </p>
      )}
      {s.note && <p className="mt-2 text-sm whitespace-pre-line">{s.note}</p>}

      <dl className="mt-4 space-y-2 text-sm">
        {people.map(
          ([kind, label, refs]) =>
            refs.length > 0 && (
              <div key={kind} className="flex gap-3">
                <dt className="w-20 shrink-0 text-muted-foreground">{label}</dt>
                <dd className="flex min-w-0 flex-wrap gap-x-3 gap-y-1">
                  {refs.map((r) => (
                    <span key={r.id}>
                      <Link to="/timetable" search={{ kind, id: r.id, week }} className="underline-offset-4 hover:underline" title={r.long}>
                        {r.name}
                      </Link>
                      {r.was && <span className="ml-1 text-muted-foreground line-through">{r.was}</span>}
                    </span>
                  ))}
                </dd>
              </div>
            ),
        )}
      </dl>

      {exam && (
        <section className="mt-4 text-sm">
          <h3 className="font-medium text-primary">{exam.kind || 'Exam'}</h3>
          <p>{exam.name}</p>
          {exam.text && <p className="text-muted-foreground">{exam.text}</p>}
        </section>
      )}
      {due.map((h) => (
        <section key={h.id} className="mt-4 text-sm">
          <h3 className="font-medium text-amber-400">Homework due</h3>
          <p className="whitespace-pre-line">{h.text}</p>
          {h.remark && <p className="text-muted-foreground">{h.remark}</p>}
        </section>
      ))}

      {s.subject && (
        <p className="mt-5 border-t pt-3 text-sm">
          {subject ? (
            <Link to="/subjects/$id" params={{ id: String(subject.id) }} className="text-(--subject-text) underline-offset-4 hover:underline">
              {subject.name}
            </Link>
          ) : (
            <Link to="/subjects" className="text-muted-foreground underline-offset-4 hover:text-foreground hover:underline">
              Add {s.subject} to a subject
            </Link>
          )}
        </p>
      )}
    </aside>
  )
}

export function TimetablePage() {
  const search = useSearch({ from: '/shell/timetable' })
  const navigate = useNavigate({ from: '/timetable' })
  const qc = useQueryClient()
  const now = useNow()
  const today = isoDay(now)
  // on a weekend the next week is the interesting one
  const thisWeek = addDays(mondayOf(today), now.getDay() % 6 === 0 ? 7 : 0)
  const monday = search.week ? mondayOf(search.week) : thisWeek
  const kind: Kind = search.kind ?? 'me'
  const own = kind === 'me'

  const week = useQuery(timetableQ.week(kind, search.id ?? 0, monday))
  const agenda = useQuery({ ...absencesQ.agenda(), enabled: own })
  const tasks = useQuery({ ...q.tasks(), enabled: own })
  const elements = useQuery(timetableQ.elements())
  const colorOf = useHue()
  const [picked, setPicked] = useState<string>()
  const [openKey, setOpenKey] = useState<string>()
  const autoSynced = useRef(false)
  const scroller = useRef<HTMLDivElement>(null)
  const body = useRef<HTMLDivElement>(null)
  const [px, setPx] = useState(PX)
  const status = agenda.data?.sync

  // Pull WebUntis once when the stored exams and homework are older than 30 minutes.
  useEffect(() => {
    if (own && status?.stale && !status.blocked && !autoSynced.current) {
      autoSynced.current = true
      void absencesApi.sync(false).then(() => qc.invalidateQueries({ queryKey: ['absences'] }))
    }
  }, [own, status, qc])

  const lessons = useMemo(() => week.data?.lessons ?? [], [week.data])
  const exams = own ? (agenda.data?.agenda.exams ?? []) : []
  const homework = own ? (agenda.data?.agenda.homework ?? []).filter((h) => !h.completed) : []
  const deadlines = own ? (tasks.data?.items ?? []).filter((t) => worthDoing(t) && t.due) : []

  // Saturday only when something happens on it.
  const days = [0, 1, 2, 3, 4, 5].map((n) => addDays(monday, n)).filter((d, n) => n < 5 || lessons.some((s) => s.date === d))
  const fallback = days.find((d) => d >= today) ?? days[0]
  const day = picked && days.includes(picked) ? picked : fallback
  const from = Math.floor(Math.min(...lessons.map((s) => s.start), 8 * 60) / 60) * 60
  const to = Math.ceil(Math.max(...lessons.map((s) => s.end), 13 * 60) / 60) * 60
  const minute = now.getHours() * 60 + now.getMinutes()

  // Stretch the hours so the screen ends at SHOWN_UNTIL at the latest.
  const fit = () => {
    const box = scroller.current
    const top = body.current
    if (!box || !top) return
    const above = top.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop
    setPx(Math.max(PX, (box.clientHeight - above - 16) / (Math.min(to, SHOWN_UNTIL) - from)))
  }
  useLayoutEffect(fit)
  useEffect(() => {
    const box = scroller.current
    if (!box) return
    const watch = new ResizeObserver(() => fit())
    watch.observe(box)
    return () => watch.disconnect()
  })

  const examOf = (s: Lesson) => exams.find((e) => e.date === s.date && e.start < s.end && s.start < e.end && (!e.subject || e.subject === s.subject))
  const dueOf = (s: Lesson, dayLessons: Lesson[]) =>
    homework.filter((h) => h.due === s.date && h.subject === s.subject && dayLessons.find((o) => o.subject === s.subject) === s)

  const blocks = days.map((d) => merged(lessons.filter((s) => s.date === d)))
  const opened = blocks.flat().find((s) => keyOf(s) === openKey)
  const list = elements.data && search.kind && elements.data[search.kind === 'class' ? 'classes' : search.kind === 'teacher' ? 'teachers' : 'rooms']
  const element = list?.find((e) => e.id === search.id)
  const heading = own ? 'My timetable' : element ? `${element.name}${element.long !== element.name ? ` · ${element.long}` : ''}` : week.data?.name || KIND_NAME[kind]

  const go = (w: string) => void navigate({ search: (s) => ({ ...s, week: w === thisWeek ? undefined : w }) })
  const open = (k: Kind, e?: Element) =>
    void navigate({ search: (s) => (k === 'me' || !e ? { week: s.week } : { kind: k, id: e.id, week: s.week }) })

  useShortcutList([
    { keys: 'p', label: 'Week before', run: () => go(addDays(monday, -7)) },
    { keys: 'n', label: 'Week after', run: () => go(addDays(monday, 7)) },
    { keys: 'ArrowLeft', label: 'Week before', run: () => go(addDays(monday, -7)) },
    { keys: 'ArrowRight', label: 'Week after', run: () => go(addDays(monday, 7)) },
    { keys: 'w', label: 'This week', run: () => go(thisWeek) },
    { keys: 'm', label: 'My timetable', run: () => open('me') },
  ])
  useShortcutList([{ keys: 'Escape', label: 'Close the lesson', run: () => setOpenKey(undefined) }], { enabled: !!opened })

  const notConnected = week.error instanceof ApiError && week.error.status === 409
  return (
    <div className="flex h-full">
      <div ref={scroller} className="tm-scroll flex min-w-0 flex-1 flex-col overflow-y-auto px-3 py-3 md:px-6">
        <div className="pb-3">
          <Picker current={own ? 'Class, teacher or room' : 'My timetable, class, teacher, room'} onPick={open} />
        </div>
        <header className="flex flex-wrap items-center gap-x-3 gap-y-2 pb-3">
          <h1 className="truncate text-xl font-semibold">{heading}</h1>
          <div className="flex items-center gap-1">
            <KeyTip label="Week before" keys={['p', 'ArrowLeft']}>
              <Button variant="ghost" size="icon-sm" onClick={() => go(addDays(monday, -7))} aria-label="Week before">
                <ChevronLeft />
              </Button>
            </KeyTip>
            <KeyTip label="This week" keys={['w']}>
              <button onClick={() => go(thisWeek)} className="flex items-baseline gap-2 text-sm whitespace-nowrap hover:text-primary">
                <span className="font-mono">
                  {dayMonth(days[0])}–{dayMonth(days.at(-1)!)}
                </span>
                <span
                  className={cn(
                    'rounded-sm px-1.5 text-xs',
                    monday === mondayOf(today) ? 'bg-primary font-medium text-primary-foreground' : 'bg-muted text-muted-foreground',
                  )}
                >
                  {relativeWeek(monday, today)}
                </span>
              </button>
            </KeyTip>
            <KeyTip label="Week after" keys={['n', 'ArrowRight']}>
              <Button variant="ghost" size="icon-sm" onClick={() => go(addDays(monday, 7))} aria-label="Week after">
                <ChevronRight />
              </Button>
            </KeyTip>
          </div>
          {own && <NextLesson lessons={lessons} now={now} />}
        </header>

        <nav className="flex gap-4 pb-2 md:hidden">
          {days.map((d) => (
            <button key={d} className={cn(tabClass(d === day), d === today && d !== day && 'text-primary')} onClick={() => setPicked(d)}>
              {weekday.format(new Date(`${d}T12:00`))}
            </button>
          ))}
        </nav>

        {notConnected ? (
          <p className="p-8 text-muted-foreground">
            Connect WebUntis in{' '}
            <Link to="/settings" className="underline underline-offset-2">
              Settings
            </Link>{' '}
            to see timetables.
          </p>
        ) : week.isError ? (
          <ErrorView error={week.error} retry={() => void week.refetch()} />
        ) : week.isPending ? (
          <Skeleton className="h-96 rounded-sm" />
        ) : (
          <div
            className={cn('grid grid-cols-[2.5rem_minmax(0,1fr)] md:grid-cols-(--cols)', week.isPlaceholderData && 'opacity-60')}
            style={{ '--cols': `2.5rem repeat(${days.length},minmax(0,1fr))` } as React.CSSProperties}
          >
            <span />
            {days.map((d) => (
              <div key={d} className={cn('border-b px-1 pb-1', d !== day && 'hidden md:block')}>
                <p className={cn('text-sm', d === today ? 'font-semibold text-primary' : 'text-muted-foreground')}>
                  {weekday.format(new Date(`${d}T12:00`))} <span className="font-mono text-xs">{dayMonth(d)}</span>
                </p>
                <div className="mt-1.5 space-y-1 empty:hidden">
                  {deadlines
                    .filter((t) => isoDay(new Date(t.due!)) === d)
                    .map((t) => (
                      <Deadline key={t.id} t={t} />
                    ))}
                </div>
              </div>
            ))}

            <div ref={body} className="relative" style={{ height: (to - from) * px }}>
              {Array.from({ length: (to - from) / 60 }, (_, i) => (
                <span key={i} className="absolute -translate-y-1/2 font-mono text-[11px] text-muted-foreground" style={{ top: i * 60 * px }}>
                  {clock(from + i * 60)}
                </span>
              ))}
            </div>
            {days.map((d, n) => {
              const dayLessons = blocks[n]
              const spare = homework.filter((h) => h.due === d && !dayLessons.some((s) => s.subject === h.subject))
              return (
                <div key={d} className={cn('relative border-l', d !== day && 'hidden md:block')} style={{ height: (to - from) * px }}>
                  {Array.from({ length: (to - from) / 60 }, (_, i) => (
                    <span key={i} className="absolute inset-x-0 border-t border-border/50" style={{ top: i * 60 * px }} />
                  ))}
                  {lanes(dayLessons).map(({ s, lane, of }) => (
                    <div
                      key={keyOf(s)}
                      className="absolute p-px"
                      style={{ top: (s.start - from) * px, height: (s.end - s.start) * px, left: `${(lane / of) * 100}%`, width: `${100 / of}%` }}
                    >
                      <Cell
                        s={s}
                        kind={kind}
                        hue={colorOf(s.subject).hue}
                        exam={examOf(s)}
                        due={dueOf(s, dayLessons)}
                        past={startOf({ date: s.date, start: s.end }) <= now}
                        open={keyOf(s) === openKey}
                        px={px}
                        onOpen={() => setOpenKey(keyOf(s) === openKey ? undefined : keyOf(s))}
                      />
                    </div>
                  ))}
                  {spare.map((h, i) => (
                    <p key={h.id} className="absolute inset-x-1 truncate text-xs text-amber-400" style={{ bottom: 2 + i * 16 }} title={h.text}>
                      {h.subject}: {h.text || 'homework'}
                    </p>
                  ))}
                  {d === today && minute >= from && minute <= to && (
                    <span className="pointer-events-none absolute inset-x-0 z-10 border-t-2 border-primary" style={{ top: (minute - from) * px }}>
                      <span className="absolute -top-[5px] -left-[5px] size-2 rounded-full bg-primary" />
                    </span>
                  )}
                </div>
              )
            })}
          </div>
        )}
        {week.data && !lessons.length && <p className="p-6 text-center text-muted-foreground">No lessons this week</p>}
      </div>

      {opened && (
        <Details
          s={opened}
          week={monday}
          {...colorOf(opened.subject)}
          exam={examOf(opened)}
          due={dueOf(opened, blocks[days.indexOf(opened.date)] ?? [])}
          onClose={() => setOpenKey(undefined)}
        />
      )}
    </div>
  )
}
