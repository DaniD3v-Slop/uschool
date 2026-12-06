import { queryOptions } from '@tanstack/react-query'
import { request } from './api'
import type { Schemas } from './types'

export type Kind = 'me' | 'class' | 'teacher' | 'room'
export type Elements = Schemas['untis.Elements']
export type Element = Schemas['untis.Element']
export type Week = Schemas['untis.Week']
export type Lesson = Schemas['untis.Lesson']
export type Ref = Schemas['untis.Ref']

export const timetableApi = {
  elements: () => request<Elements>('/api/v1/untis/elements'),
  week: (kind: Kind, id: number, date: string) => request<Week>(`/api/v1/untis/week?kind=${kind}&id=${id}&date=${date}`),
}

// Each read is a WebUntis login, so a failure is not asked again on its own.
export const timetableQ = {
  elements: () => queryOptions({ queryKey: ['untis-elements'], queryFn: timetableApi.elements, staleTime: 6 * 3600_000, retry: false }),
  week: (kind: Kind, id: number, monday: string) =>
    queryOptions({
      queryKey: ['untis-week', kind, id, monday],
      queryFn: () => timetableApi.week(kind, id, monday),
      staleTime: 15 * 60_000,
      retry: false,
      // another week of the same timetable stays on screen until it is there
      placeholderData: (prev, prevQuery) => (prevQuery?.queryKey[1] === kind && prevQuery.queryKey[2] === id ? prev : undefined),
    }),
}

const pad = (n: number) => String(n).padStart(2, '0')
export const isoDay = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`

/** The Monday `weeks` weeks from this one. */
export function mondayIn(weeks: number) {
  const d = new Date()
  d.setDate(d.getDate() - ((d.getDay() + 6) % 7) + 7 * weeks)
  return isoDay(d)
}

export const names = (refs: { name: string }[]) => refs.map((r) => r.name).join(', ')

/** Double lessons and other back-to-back units of the same subject, rooms, teachers and classes as one block, also
 * when a parallel group's lesson sits between them. */
export function merged(lessons: Lesson[]): Lesson[] {
  const same = (a: Lesson, b: Lesson) =>
    a.subject === b.subject &&
    a.state === b.state &&
    names(a.rooms) === names(b.rooms) &&
    names(a.teachers) === names(b.teachers) &&
    names(a.classes) === names(b.classes)
  const out: Lesson[] = []
  for (const s of lessons) {
    const i = out.findLastIndex((o) => o.date === s.date && same(o, s) && s.start >= o.end && s.start - o.end <= 15)
    if (i >= 0) out[i] = { ...out[i], end: Math.max(out[i].end, s.end), note: out[i].note || s.note }
    else out.push(s)
  }
  return out
}
