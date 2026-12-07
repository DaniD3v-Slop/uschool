// The user's subjects (AI-written): one name and color over WebUntis codes, Moodle courses, Teams classes and books.
import { queryOptions, useQuery } from '@tanstack/react-query'
import { useMemo } from 'react'
import { post, request } from './api'
import { fold } from './books'
import type { Schemas } from './types'

export type Subject = Schemas['subjects.Subject']
export type SubjectInput = Omit<Subject, 'id'>
export type Subjects = Schemas['subjects.Subjects']

export const subjectsApi = {
  list: () => request<Subjects>('/api/v1/subjects'),
  create: (s: SubjectInput) => post<number>('/api/v1/subjects', s),
  update: (id: number, s: SubjectInput) =>
    request<void>(`/api/v1/subjects/${id}`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(s) }),
  remove: (id: number) => request<void>(`/api/v1/subjects/${id}`, { method: 'DELETE' }),
  order: (order: number[]) =>
    request<void>('/api/v1/subjects', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ order }) }),
}

/** A subject named like its WebUntis long name goes by its codes, as WebUntis shows them. */
function short(d: Subjects): Subjects {
  const long = new Map(d.untis.map((c) => [c.code, fold(c.name)]))
  const named = (s: Subject) => s.untis.length > 0 && s.untis.some((c) => long.get(c) === fold(s.name))
  return { ...d, subjects: d.subjects.map((s) => (named(s) ? { ...s, name: s.untis.join(' / ') } : s)) }
}

export const subjectsQ = {
  list: () => queryOptions({ queryKey: ['subjects'], queryFn: subjectsApi.list, select: short, staleTime: 5 * 60_000 }),
}

/** The hues a subject can take, evenly around the circle so neighbours stay apart. */
/**
 * The own hue, else one from the id: consecutive subjects step by the golden angle, so any few in a row stay far apart
 * on the circle. Without an id (not saved yet, or a lesson without a subject) the name picks one.
 */
export function hueOf(s: Pick<Subject, 'name' | 'hue'> & { id?: number }) {
  if (s.hue != null) return s.hue
  if (s.id != null) return Math.round((s.id * 137.508) % 360)
  let h = 0
  for (const c of s.name) h = (h * 31 + c.charCodeAt(0)) >>> 0
  return h % 360
}

const LINE = '0.76 0.13'

/** The hue circle in the subjects' line color, as a slider track. */
export const hueTrack = `linear-gradient(to right, ${Array.from({ length: 13 }, (_, i) => `oklch(${LINE} ${i * 30})`).join(', ')})`

/** CSS colors of a subject on the dark theme: a quiet tint behind, a line and readable text. */
export function tint(hue: number) {
  return {
    '--subject-bg': `oklch(0.265 0.04 ${hue})`,
    '--subject-line': `oklch(${LINE} ${hue})`,
    '--subject-text': `oklch(0.9 0.07 ${hue})`,
  } as React.CSSProperties
}

/** A row's subject color: a line on the left in the subject's hue, kept clear without a subject so rows line up. */
export function subjectTint(s: Subject | undefined) {
  return s
    ? { style: tint(hueOf(s)), className: 'border-l-3 border-(--subject-line)', title: s.name }
    : { className: 'border-l-3 border-transparent' }
}

/** Lookups from a WebUntis code, a course id or a book id to its subject; hidden subjects stay out. */
export function useSubjectIndex() {
  const subjects = useQuery(subjectsQ.list())
  return useMemo(() => {
    const list = (subjects.data?.subjects ?? []).filter((s) => !s.hidden)
    const by = new Map<string, Subject>()
    for (const s of list) {
      for (const c of s.untis) by.set(`untis:${c}`, s)
      for (const c of s.courses) by.set(c, s)
      for (const b of s.books) by.set(`book:${b}`, s)
    }
    return {
      list,
      untis: (code: string) => by.get(`untis:${code}`),
      course: (id: string) => by.get(id),
      book: (id: number | string) => by.get(`book:${id}`),
    }
  }, [subjects.data])
}

const words = (s: string) => new Set(fold(s).split(/[^a-z0-9]+/).filter((w) => w.length >= 2))

/**
 * One subject per WebUntis code no subject has yet, named by the code as WebUntis shows it. A course or book joins the
 * code its name carries, else the code whose long name it mostly carries, when no other code shares that long name.
 */
export function suggest(
  codes: Schemas['subjects.Code'][],
  taken: Set<string>,
  courses: { id: string; name: string; short?: string | null }[],
  books: { id: number; name: string }[],
): SubjectInput[] {
  const open = codes.filter((c) => !taken.has(`untis:${c.code}`))
  const sharing = (c: Schemas['subjects.Code']) => codes.filter((o) => fold(o.name) === fold(c.name)).length
  const byCode = (name: string) =>
    open.find((c) => new RegExp(`(^|[^a-z0-9])${fold(c.code).replace(/[^a-z0-9]/g, '\\$&')}($|[^a-z0-9])`).test(fold(name)))
  const byLong = (name: string) =>
    open.find((c) => {
      const long = words(c.name)
      const w = words(name)
      return sharing(c) === 1 && long.size > 0 && [...long].filter((x) => w.has(x)).length / long.size >= 0.6
    })
  const owner = (name: string) => byCode(name) ?? byLong(name)
  const free = <T,>(items: T[], key: (t: T) => string) => items.filter((t) => !taken.has(key(t)))
  const courseOf = new Map(free(courses, (t) => t.id).map((t) => [t.id, owner(`${t.name} ${t.short ?? ''}`)]))
  const bookOf = new Map(free(books, (t) => `book:${t.id}`).map((t) => [t.id, owner(t.name)]))

  return open.map((c) => ({
    name: c.code,
    hue: null,
    hidden: false,
    untis: [c.code],
    courses: [...courseOf].filter(([, o]) => o === c).map(([id]) => id),
    books: [...bookOf].filter(([, o]) => o === c).map(([id]) => String(id)),
  }))
}
