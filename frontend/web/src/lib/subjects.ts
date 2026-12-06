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

export const subjectsQ = {
  list: () => queryOptions({ queryKey: ['subjects'], queryFn: subjectsApi.list, staleTime: 5 * 60_000 }),
}

/** The hues a subject can take, evenly around the circle so neighbours stay apart. */
export const HUES = [25, 55, 85, 115, 145, 175, 205, 235, 265, 295, 325, 355]

/** The own hue, else one picked from the name so it stays the same everywhere. */
export function hueOf(s: Pick<Subject, 'name' | 'hue'>) {
  if (s.hue != null) return s.hue
  let h = 0
  for (const c of s.name) h = (h * 31 + c.charCodeAt(0)) >>> 0
  return HUES[h % HUES.length]
}

/** CSS colors of a subject on the dark theme: a quiet tint behind, a line and readable text. */
export function tint(hue: number) {
  return {
    '--subject-bg': `oklch(0.27 0.04 ${hue})`,
    '--subject-line': `oklch(0.7 0.13 ${hue})`,
    '--subject-text': `oklch(0.88 0.08 ${hue})`,
  } as React.CSSProperties
}

/** A row's subject color: a line on the left in the subject's hue, kept clear without a subject so rows line up. */
export function subjectTint(s: Subject | undefined) {
  return s
    ? { style: tint(hueOf(s)), className: 'border-l-3 border-(--subject-line)', title: s.name }
    : { className: 'border-l-3 border-transparent' }
}

/** Lookups from a WebUntis code, a course id or a book id to its subject. */
export function useSubjectIndex() {
  const subjects = useQuery(subjectsQ.list())
  return useMemo(() => {
    const list = subjects.data?.subjects ?? []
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
 * Subjects for the WebUntis codes no subject has yet: codes with the same long name go together, and a course or
 * book joins when its name carries one of the codes or most words of the long name.
 */
export function suggest(
  codes: Schemas['subjects.Code'][],
  taken: Set<string>,
  courses: { id: string; name: string; short?: string | null }[],
  books: { id: number; name: string }[],
): SubjectInput[] {
  const byName = new Map<string, Schemas['subjects.Code'][]>()
  for (const c of codes.filter((c) => !taken.has(`untis:${c.code}`))) {
    const key = fold(c.name)
    byName.set(key, [...(byName.get(key) ?? []), c])
  }
  const used = new Set(taken)
  const fits = (name: string, group: Schemas['subjects.Code'][]) => {
    const w = words(name)
    if (group.some((c) => w.has(fold(c.code)))) return true
    const long = words(group[0].name)
    const hit = [...long].filter((x) => w.has(x)).length
    return long.size > 0 && hit / long.size >= 0.6
  }
  return [...byName.values()].map((group) => {
    const pick = <T extends { id: string | number; name: string }>(items: T[], key: (t: T) => string, name: (t: T) => string) =>
      items.filter((t) => !used.has(key(t)) && fits(name(t), group)).map((t) => (used.add(key(t)), t))
    const c = pick(courses, (t) => t.id, (t) => `${t.name} ${t.short ?? ''}`)
    const b = pick(books, (t) => `book:${t.id}`, (t) => t.name)
    return {
      name: group[0].name,
      hue: null,
      untis: group.map((g) => g.code),
      courses: c.map((t) => t.id),
      books: b.map((t) => String(t.id)),
    }
  })
}
