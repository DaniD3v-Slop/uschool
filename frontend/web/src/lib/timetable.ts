import { queryOptions, useQuery } from '@tanstack/react-query'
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

const together = (a: Lesson, b: Lesson) =>
  a.date === b.date &&
  a.subject === b.subject &&
  names(a.rooms) === names(b.rooms) &&
  names(a.teachers) === names(b.teachers) &&
  names(a.classes) === names(b.classes) &&
  b.start >= a.end &&
  b.start - a.end <= 15

/** Double lessons and other back-to-back units of the same subject, rooms, teachers, classes and state as one block,
 * also when a parallel group's lesson sits between them. */
export function merged(lessons: Lesson[]): Lesson[] {
  const out: Lesson[] = []
  for (const s of lessons) {
    const i = out.findLastIndex((o) => o.state === s.state && together(o, s))
    if (i >= 0) out[i] = { ...out[i], end: Math.max(out[i].end, s.end), note: out[i].note || s.note }
    else out.push(s)
  }
  return out
}

/** One lesson as a student counts it: WebUntis periods merged as in `merged`, whatever their state. `state` is the
 * periods' common state, `normal` when they differ; `parts` are the periods. */
export type Block = Lesson & { parts: Lesson[] }

export function blocks(lessons: Lesson[]): Block[] {
  const out: Block[] = []
  for (const s of lessons) {
    const i = out.findLastIndex((o) => together(o, s))
    if (i < 0) out.push({ ...s, parts: [s] })
    else {
      const parts = [...out[i].parts, s]
      out[i] = { ...out[i], end: Math.max(out[i].end, s.end), note: out[i].note || s.note, parts, state: parts.every((p) => p.state === s.state) ? s.state : 'normal' }
    }
  }
  return out
}

/** The parts of a partly cancelled or changed block, back-to-back ones joined; none when the whole block is alike. */
export const oddParts = (b: Block) =>
  b.parts.some((p) => p.state !== b.parts[0].state) ? merged(b.parts.filter((p) => p.state !== 'normal')) : []

/** When a block's first held period starts; null when all of it is cancelled. */
export const heldFrom = (b: Block) => b.parts.find((p) => p.state !== 'cancelled')?.start ?? null

/** The own lessons from now to the end of next week (on a weekend: the coming two weeks), each lesson one block. */
export function useComing() {
  const now = new Date()
  const first = now.getDay() % 6 === 0 ? 1 : 0
  const weeks = [useQuery(timetableQ.week('me', 0, mondayIn(first))), useQuery(timetableQ.week('me', 0, mondayIn(first + 1)))]
  const today = isoDay(now)
  const minute = now.getHours() * 60 + now.getMinutes()
  const lessons = blocks(weeks.flatMap((w) => w.data?.lessons ?? [])).filter((l) => l.date > today || (l.date === today && l.end > minute))
  return { lessons, pending: weeks.some((w) => w.isPending), error: weeks.find((w) => w.error)?.error }
}
