// What the search finds besides indexed text (AI-written): pages, subjects, teachers, classes, rooms and the own
// lessons, each with where it leads.
import type { LinkOptions } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { useMemo } from 'react'
import { nav } from '@/components/AppShell'
import { fold } from './books'
import { useSubjectIndex, type Subject } from './subjects'
import { useTeachers } from './teachers'
import { isoDay, timetableQ, useComing, type Block } from './timetable'

export type Place = {
  key: string
  title: string
  sub?: string
  /** What it is, at the row's end. */
  kind: string
  subjects: Subject[]
  link: LinkOptions
  /** The subject the place is, its title in the subject's color. */
  subject?: Subject
  /** Words it is also found by. */
  also?: string
}

const time = (m: number) => `${Math.floor(m / 60)}:${String(m % 60).padStart(2, '0')}`

const when = (l: Block, today: string) =>
  [
    l.date === today ? '' : new Date(l.date).toLocaleDateString('de-AT', { weekday: 'short', day: 'numeric', month: 'numeric' }),
    `${time(l.start)}–${time(l.end)}`,
  ]
    .filter(Boolean)
    .join(' ')

/** How well a place matches the folded words; 0 when it doesn't. */
function score(p: Place, t: string) {
  const title = fold(p.title)
  if (title.startsWith(t)) return 4
  if (title.split(/\s+/).some((w) => w.startsWith(t))) return 3
  const all = fold(`${p.title} ${p.sub ?? ''} ${p.also ?? ''}`)
  if (all.includes(t)) return 2
  return t.split(/\s+/).every((w) => all.includes(w) || fold(p.kind).startsWith(w)) ? 1 : 0
}

/** The places matching what was typed, best first; none for empty words. */
export function usePlaces(words: string): Place[] {
  const subjects = useSubjectIndex()
  const teachers = useTeachers()
  const elements = useQuery(timetableQ.elements()).data
  const coming = useComing().lessons
  const t = fold(words.trim())

  const all = useMemo(() => {
    const now = new Date()
    const today = isoDay(now)
    const minute = now.getHours() * 60 + now.getMinutes()
    const held = coming.filter((l) => l.subject && l.state !== 'cancelled')
    const lesson = (key: string, title: string, also: string, l: Block | undefined): Place[] => {
      if (!l) return []
      const s = subjects.untis(l.subject)
      return [
        {
          key,
          title,
          sub: [s ? '' : l.subjectLong || l.subject, when(l, today), l.rooms.map((r) => r.name).join(', ')].filter(Boolean).join(' · '),
          kind: 'Lesson',
          subjects: s ? [s] : [],
          link: s ? { to: '/subjects/$id', params: { id: String(s.id) } } : { to: '/timetable' },
          also,
        },
      ]
    }
    const running = held.find((l) => l.date === today && l.start <= minute)
    const left = held.filter((l) => l.date === today)

    const out: Place[] = [
      ...lesson('now', 'Current lesson', 'now jetzt aktuelle stunde', running),
      // with none running, asking for the current one finds the next
      ...lesson('next', 'Next lesson', running ? 'nachste stunde' : 'nachste stunde current now jetzt aktuelle', held.find((l) => l !== running)),
      {
        key: 'today',
        title: 'Today',
        sub: left.length ? left.map((l) => l.subject).join(', ') : 'No more lessons',
        kind: 'Timetable',
        subjects: [],
        link: { to: '/timetable' },
        also: 'heute stundenplan',
      },
      ...nav.map((p): Place => ({ key: p.to, title: p.label, kind: 'Page', subjects: [], link: { to: p.to } })),
      { key: '/books', title: 'Books', kind: 'Page', subjects: [], link: { to: '/books' } },
      ...subjects.list.map((s): Place => ({
        key: `subject:${s.id}`,
        title: s.name,
        sub: s.untis.join(', '),
        kind: 'Subject',
        subject: s,
        subjects: [],
        link: { to: '/subjects/$id', params: { id: String(s.id) } },
      })),
      ...(elements?.teachers ?? []).map((e): Place => ({
        key: `teacher:${e.id}`,
        title: teachers.get(e.name)?.name ?? e.long,
        sub: e.name,
        kind: 'Teacher',
        subjects: teachers.subjects(e.name),
        link: { to: '/timetable', search: { kind: 'teacher', id: e.id } },
      })),
      ...(['classes', 'rooms'] as const).flatMap((group) =>
        (elements?.[group] ?? []).map((e): Place => ({
          key: `${group}:${e.id}`,
          title: e.name,
          sub: e.long === e.name ? undefined : e.long,
          kind: group === 'classes' ? 'Class' : 'Room',
          subjects: [],
          link: { to: '/timetable', search: { kind: group === 'classes' ? 'class' : 'room', id: e.id } },
        })),
      ),
    ]
    return out
  }, [coming, subjects, teachers, elements])

  return useMemo(() => {
    if (!t) return []
    return all
      .map((p, i) => ({ p, i, s: score(p, t) }))
      .filter((x) => x.s > 0)
      .sort((a, b) => b.s - a.s || a.i - b.i)
      .slice(0, 8)
      .map((x) => x.p)
  }, [all, t])
}
