// The timetable start page (AI-written): this or next week from WebUntis like a calendar, with exams and homework
// on their lessons, Moodle and Teams deadlines on their day, and a line at the current time.
import { Link } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { ErrorView } from '@/components/ErrorView'
import { Skeleton } from '@/components/ui/skeleton'
import { absencesApi, absencesQ, clock, type Slot } from '@/lib/absences'
import { q } from '@/lib/query'
import { moodleIds, teamsIds } from '@/lib/tasks'
import type { Schemas, Task } from '@/lib/types'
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
const startOf = (s: Pick<Slot, 'date' | 'start'>) => new Date(`${s.date}T${clock(s.start)}`)
const weekday = new Intl.DateTimeFormat('en-GB', { weekday: 'short' })
const dayMonth = (iso: string) => `${iso.slice(8, 10)}.${iso.slice(5, 7)}.`
const PX = 1.1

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

/** Double lessons and other back-to-back units of the same subject, room and teachers as one block, also when a
 * parallel group's lesson sits between them. */
function merged(slots: Slot[]): Slot[] {
  const out: Slot[] = []
  for (const s of slots) {
    const i = out.findLastIndex(
      (o) =>
        o.date === s.date &&
        o.subject === s.subject &&
        o.cancelled === s.cancelled &&
        o.rooms.join() === s.rooms.join() &&
        o.teachers.join() === s.teachers.join() &&
        s.start >= o.end &&
        s.start - o.end <= 15,
    )
    if (i >= 0) out[i] = { ...out[i], end: Math.max(out[i].end, s.end), note: out[i].note || s.note }
    else out.push(s)
  }
  return out
}

/** Lessons of one day side by side where they overlap, as column index and count. */
function lanes(slots: Slot[]) {
  const overlap = (a: Slot, b: Slot) => a.start < b.end && b.start < a.end
  const placed = slots.map((s) => ({ s, lane: 0, of: 1 }))
  for (const [i, p] of placed.entries()) {
    const before = placed.slice(0, i).filter((o) => overlap(o.s, p.s))
    while (before.some((o) => o.lane === p.lane)) p.lane++
  }
  for (const p of placed) p.of = 1 + Math.max(...placed.filter((o) => overlap(o.s, p.s)).map((o) => o.lane))
  return placed
}

const title = (s: Slot) => s.subjectLong || s.subject || s.note || 'Event'

function NextLesson({ lessons, now }: { lessons: Slot[]; now: Date }) {
  const next = lessons.find((s) => !s.cancelled && startOf(s) > now)
  if (!next) return null
  const min = Math.max(1, Math.ceil((startOf(next).getTime() - now.getTime()) / 60_000))
  return (
    <p className="truncate text-sm text-muted-foreground">
      <span className="text-foreground">{next.subject || title(next)}</span> in <span className="font-mono text-primary">{span(min)}</span>
      {next.rooms.length > 0 && <>, {next.rooms.join(', ')}</>}
    </p>
  )
}

function Deadline({ t }: { t: Task }) {
  const cls = 'block truncate rounded-sm px-1.5 py-0.5 text-xs hover:bg-accent'
  const text = `${clock(new Date(t.due!).getHours() * 60 + new Date(t.due!).getMinutes())} ${t.title}`
  if (t.source === 'moodle') {
    const { courseId, cmid } = moodleIds(t)
    return (
      <Link to="/moodle/$courseId" params={{ courseId }} search={{ a: cmid }} className={cls} title={`${t.title}, ${t.course.name}`}>
        {text}
      </Link>
    )
  }
  return (
    <Link to="/assignments/$classId/$id" params={teamsIds(t)} className={cls} title={`${t.title}, ${t.course.name}`}>
      {text}
    </Link>
  )
}

function Lesson({ s, exam, homework, past, lane, of }: { s: Slot; exam?: Exam; homework: Homework[]; past: boolean; lane: number; of: number }) {
  const height = (s.end - s.start) * PX
  return (
    <div
      className={cn(
        'absolute overflow-hidden rounded-sm border bg-card px-1.5 py-1 text-xs leading-tight',
        exam && 'border-primary',
        s.cancelled && 'border-dashed bg-transparent',
        past && 'opacity-45',
      )}
      style={{ top: 0, height: height - 2, left: `calc(${(lane / of) * 100}% + 2px)`, width: `calc(${100 / of}% - 4px)` }}
      title={[title(s), `${clock(s.start)}–${clock(s.end)}`, s.rooms.join(', '), s.teachers.join(', '), s.note].filter(Boolean).join('\n')}
    >
      <p className="flex gap-1.5">
        <span className={cn('font-semibold', s.cancelled && 'text-muted-foreground line-through', s.changed && 'text-amber-400')}>{s.subject || title(s)}</span>
        <span className="truncate text-muted-foreground">{s.rooms.join(', ')}</span>
      </p>
      {s.teachers.length > 0 && height > 40 && <p className="truncate text-muted-foreground">{s.teachers.join(', ')}</p>}
      {exam && <p className="truncate font-medium text-primary">{exam.kind || exam.name || 'Exam'}</p>}
      {homework.map((h) => (
        <p key={h.id} className="truncate text-amber-400">
          Due: {h.text || 'homework'}
        </p>
      ))}
      {(s.cancelled || (s.note && height > 60)) && <p className="truncate text-muted-foreground">{s.cancelled ? 'Cancelled' : s.note}</p>}
    </div>
  )
}

export function TodayPage() {
  const qc = useQueryClient()
  const agenda = useQuery(absencesQ.agenda())
  const tasks = useQuery(q.tasks())
  const now = useNow()
  const today = isoDay(now)
  const monday = addDays(today, -((now.getDay() + 6) % 7))
  // On a weekend the next week is the interesting one.
  const [week, setWeek] = useState(() => (now.getDay() % 6 === 0 ? 1 : 0))
  const [picked, setPicked] = useState<string>()
  const autoSynced = useRef(false)
  const status = agenda.data?.sync

  // Pull WebUntis once when the stored data is older than 30 minutes.
  useEffect(() => {
    if (status?.stale && !status.blocked && !autoSynced.current) {
      autoSynced.current = true
      void absencesApi.sync(false).then(() => qc.invalidateQueries({ queryKey: ['absences'] }))
    }
  }, [status, qc])

  const lessons = agenda.data?.agenda.lessons ?? []
  const exams = agenda.data?.agenda.exams ?? []
  const homework = (agenda.data?.agenda.homework ?? []).filter((h) => !h.completed)
  const deadlines = (tasks.data?.items ?? []).filter((t) => worthDoing(t) && t.due)

  const first = addDays(monday, week * 7)
  // Saturday only when something happens on it.
  const days = [0, 1, 2, 3, 4, 5].map((n) => addDays(first, n)).filter((d, n) => n < 5 || lessons.some((s) => s.date === d))
  const fallback = days.find((d) => d >= today) ?? days[0]
  const day = picked && days.includes(picked) ? picked : fallback
  const shown = lessons.filter((s) => days.includes(s.date))
  const from = Math.floor(Math.min(...shown.map((s) => s.start), 8 * 60) / 60) * 60
  const to = Math.ceil(Math.max(...shown.map((s) => s.end), 13 * 60) / 60) * 60
  const minute = now.getHours() * 60 + now.getMinutes()
  const later = exams.filter((e) => e.date > days.at(-1)!)

  if (agenda.isError) return <ErrorView error={agenda.error} retry={() => void agenda.refetch()} />
  if (status && !status.connected) {
    return (
      <p className="p-8 text-muted-foreground">
        Connect WebUntis in{' '}
        <Link to="/settings" className="underline underline-offset-2">
          Settings
        </Link>{' '}
        to see your timetable.
      </p>
    )
  }

  return (
    <div className="tm-scroll flex h-full flex-col overflow-y-auto px-3 py-4 md:px-6">
      <header className="flex items-center gap-2 pb-3">
        <button
          className="rounded-sm p-1 text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-30"
          disabled={week === 0}
          onClick={() => setWeek(0)}
          aria-label="This week"
        >
          <ChevronLeft className="size-4" />
        </button>
        <span className="font-mono text-sm whitespace-nowrap">
          {dayMonth(days[0])}–{dayMonth(days.at(-1)!)}
        </span>
        <button
          className="rounded-sm p-1 text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-30"
          disabled={week === 1}
          onClick={() => setWeek(1)}
          aria-label="Next week"
        >
          <ChevronRight className="size-4" />
        </button>
        <span className="flex-1" />
        <NextLesson lessons={lessons} now={now} />
      </header>

      <nav className="flex gap-4 pb-2 md:hidden">
        {days.map((d) => (
          <button key={d} className={cn(tabClass(d === day), d === today && d !== day && 'text-primary')} onClick={() => setPicked(d)}>
            {weekday.format(new Date(`${d}T12:00`))}
          </button>
        ))}
      </nav>

      {agenda.isPending ? (
        <Skeleton className="h-96 rounded-sm" />
      ) : (
        <div className="grid grid-cols-[2.5rem_minmax(0,1fr)] md:grid-cols-(--cols)" style={{ '--cols': `2.5rem repeat(${days.length},minmax(0,1fr))` } as React.CSSProperties}>
          <span />
          {days.map((d) => (
            <div key={d} className={cn('border-b px-1 pb-1', d !== day && 'hidden md:block')}>
              <p className={cn('text-sm', d === today ? 'font-semibold text-primary' : 'text-muted-foreground')}>
                {weekday.format(new Date(`${d}T12:00`))} <span className="font-mono text-xs">{dayMonth(d)}</span>
              </p>
              {deadlines
                .filter((t) => isoDay(new Date(t.due!)) === d)
                .map((t) => (
                  <Deadline key={t.id} t={t} />
                ))}
            </div>
          ))}

          <div className="relative" style={{ height: (to - from) * PX }}>
            {Array.from({ length: (to - from) / 60 }, (_, i) => (
              <span key={i} className="absolute -translate-y-1/2 font-mono text-[11px] text-muted-foreground" style={{ top: i * 60 * PX }}>
                {clock(from + i * 60)}
              </span>
            ))}
          </div>
          {days.map((d) => {
            const own = merged(lessons.filter((s) => s.date === d))
            const placed = lanes(own)
            const spare = homework.filter((h) => h.due === d && !own.some((s) => s.subject === h.subject))
            return (
              <div key={d} className={cn('relative border-l', d !== day && 'hidden md:block')} style={{ height: (to - from) * PX }}>
                {Array.from({ length: (to - from) / 60 }, (_, i) => (
                  <span key={i} className="absolute inset-x-0 border-t border-border/50" style={{ top: i * 60 * PX }} />
                ))}
                {placed.map(({ s, lane, of }) => (
                  <div key={`${s.start}${s.subject}${lane}`} className="absolute inset-x-0" style={{ top: (s.start - from) * PX }}>
                    <Lesson
                      s={s}
                      lane={lane}
                      of={of}
                      past={startOf({ date: s.date, start: s.end }) <= now}
                      exam={exams.find((e) => e.date === d && e.start < s.end && s.start < e.end && (!e.subject || e.subject === s.subject))}
                      homework={homework.filter((h) => h.due === d && h.subject === s.subject && own.find((o) => o.subject === s.subject) === s)}
                    />
                  </div>
                ))}
                {spare.map((h, i) => (
                  <p key={h.id} className="absolute inset-x-1 truncate text-xs text-amber-400" style={{ bottom: 2 + i * 16 }} title={h.text}>
                    {h.subject}: {h.text || 'homework'}
                  </p>
                ))}
                {d === today && minute >= from && minute <= to && (
                  <span className="pointer-events-none absolute inset-x-0 z-10 border-t-2 border-primary" style={{ top: (minute - from) * PX }}>
                    <span className="absolute -top-[5px] -left-[5px] size-2 rounded-full bg-primary" />
                  </span>
                )}
              </div>
            )
          })}
        </div>
      )}

      {later.length > 0 && (
        <p className="pt-4 text-sm text-muted-foreground">
          Later exams:{' '}
          {later.map((e, i) => (
            <span key={e.id}>
              {i > 0 && ', '}
              <span className="text-foreground">{e.subject}</span> {e.kind} <span className="font-mono">{dayMonth(e.date)}</span>
            </span>
          ))}
        </p>
      )}
    </div>
  )
}
