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
