// The school's teachers (AI-written): full names and school accounts by WebUntis code, and the subject each teaches
// the user.
import { queryOptions, useQuery } from '@tanstack/react-query'
import { useMemo } from 'react'
import { request } from './api'
import { hueOf, tint, useSubjectIndex, type Subject } from './subjects'
import { blocks, mondayIn, timetableQ } from './timetable'
import type { Chat, Schemas } from './types'

export type Teacher = Schemas['teachers.Teacher']

export const teachersQ = {
  list: () => queryOptions({ queryKey: ['teachers'], queryFn: () => request<Teacher[]>('/api/v1/teachers'), staleTime: 6 * 3600_000, retry: false }),
}

/** Props for a teacher's code in the color of the subject they teach the user. */
export const taught = (s?: Subject) => (s ? { style: { ...tint(hueOf(s)), color: 'var(--subject-text)' } } : {})

const nameKey = (name: string) => name.toLowerCase().split(/\s+/).sort().join(' ')

/** A teacher code's full name and account, and the subject they teach the user most in this and next week. */
export function useTeachers() {
  const list = useQuery(teachersQ.list())
  const now = useQuery(timetableQ.week('me', 0, mondayIn(0))).data
  const next = useQuery(timetableQ.week('me', 0, mondayIn(1))).data
  const subjects = useSubjectIndex()

  return useMemo(() => {
    const by = new Map((list.data ?? []).map((t) => [t.code, t]))
    const counts = new Map<string, Map<Subject, number>>()
    for (const l of blocks([...(now?.lessons ?? []), ...(next?.lessons ?? [])])) {
      const s = subjects.untis(l.subject)
      if (!s) continue
      for (const t of l.teachers) {
        const c = counts.get(t.name) ?? new Map<Subject, number>()
        c.set(s, (c.get(s) ?? 0) + 1)
        counts.set(t.name, c)
      }
    }
    const taughtBy = new Map([...counts].map(([code, c]) => [code, [...c].sort((a, b) => b[1] - a[1]).map(([s]) => s)]))
    // the chat service writes names surname first, WebUntis forename first
    const named = new Map<string, string>()
    for (const code of counts.keys()) {
      const name = by.get(code)?.name
      if (name) named.set(nameKey(name), code)
    }
    return {
      /** The codes of the user's own teachers, by code. */
      codes: [...counts.keys()].sort(),
      get: (code: string) => by.get(code),
      subject: (code: string) => taughtBy.get(code)?.[0],
      /** The subjects a teacher teaches the user, most lessons first. */
      subjects: (code: string) => taughtBy.get(code) ?? [],
      /** The subjects of the own teacher a one-to-one chat is with. */
      ofChat: (c: Pick<Chat, 'kind' | 'original'>) => {
        const code = c.kind === 'chat' && !c.original.includes(',') ? named.get(nameKey(c.original)) : undefined
        return (code && taughtBy.get(code)) || []
      },
    }
  }, [list.data, subjects, now, next])
}
