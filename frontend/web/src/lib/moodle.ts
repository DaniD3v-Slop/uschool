// Moodle tab: API shapes (docs/API.md), calls and queries.
import { queryOptions } from '@tanstack/react-query'
import { fresh, post, request } from './api'
import type { Schemas } from './types'

export type MoodleFile = Schemas['moodle.FileLink']
export type MoodleDue = Schemas['moodle.Deadline']
export type MoodleHome = Schemas['moodle.Home']
export type MoodleModule = Schemas['moodle.Module']
export type MoodleSection = Schemas['moodle.Section']
export type MoodleGrade = Schemas['moodle.GradeRow']
export type MoodleCourseContent = Schemas['moodle.CourseDetail']
export type MoodleSubmission = Schemas['moodle.Submission']
export type MoodleAssignment = Schemas['moodle.Assignment']
export type MoodleChoice = Schemas['moodle.Choice']
export type MoodlePublication = Schemas['moodle.Publication']

const enc = encodeURIComponent
const base = '/api/v1/moodle'

export const moodleApi = {
  home: (reload = false) => request<MoodleHome>(base, reload ? fresh : undefined),
  course: (id: number) => request<MoodleCourseContent>(`${base}/courses/${id}`),
  grades: (id: number) => request<MoodleGrade[]>(`${base}/courses/${id}/grades`),
  assignment: (cmid: number, course: number) => request<MoodleAssignment>(`${base}/assignments/${cmid}?course=${course}`),
  publication: (cmid: number) => request<MoodlePublication>(`${base}/publications/${cmid}`),
  changePublication: (cmid: number, change: { add?: string[]; remove?: string[] }) => post<MoodlePublication>(`${base}/publications/${cmid}`, change),
  choice: (cmid: number, course: number) => request<MoodleChoice>(`${base}/choices/${cmid}?course=${course}`),
  answerChoice: (cmid: number, course: number, options: number[]) => post<MoodleChoice>(`${base}/choices/${cmid}?course=${course}`, { options }),
  page: (file: string) => request<Schemas['moodle.Page']>(`${base}/page?file=${enc(file)}`),
  upload: (file: File) =>
    request<Schemas['moodle.Upload']>(`${base}/uploads?name=${enc(file.name)}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/octet-stream' },
      body: file,
    }),
  change: (cmid: number, course: number, change: { add?: string[]; remove?: string[]; text?: string }) =>
    post<MoodleAssignment>(`${base}/assignments/${cmid}/submission?course=${course}`, change),
  submit: (cmid: number, course: number) => post<MoodleAssignment>(`${base}/assignments/${cmid}/submit?course=${course}`),
}

// The last answer of the slow-changing reads stays in the browser, so the tab paints at once after a reload
// and the fresh data replaces it in the background.
const KEEP = 'moodle:2:'

function kept<T>(key: string): { initialData?: T; initialDataUpdatedAt?: number } {
  try {
    const raw = localStorage.getItem(KEEP + key)
    if (!raw) return {}
    const { at, data } = JSON.parse(raw) as { at: number; data: T }
    return { initialData: data, initialDataUpdatedAt: at }
  } catch {
    return {}
  }
}

async function keep<T>(key: string, load: () => Promise<T>): Promise<T> {
  const data = await load()
  try {
    localStorage.setItem(KEEP + key, JSON.stringify({ at: Date.now(), data }))
  } catch {
    /* storage full or off */
  }
  return data
}

/** Forgets what the browser kept (the Moodle login changed). */
export function forgetMoodle() {
  for (const k of Object.keys(localStorage)) if (k.startsWith('moodle:')) localStorage.removeItem(k)
}

const STALE = 60_000

export const moodleQ = {
  home: () =>
    queryOptions({ queryKey: ['moodle', 'home'], queryFn: () => keep('home', moodleApi.home), staleTime: STALE, ...kept<MoodleHome>('home') }),
  course: (id: number) =>
    queryOptions({
      queryKey: ['moodle', 'course', id],
      queryFn: () => keep(`course:${id}`, () => moodleApi.course(id)),
      staleTime: STALE,
      ...kept<MoodleCourseContent>(`course:${id}`),
    }),
  grades: (id: number) =>
    queryOptions({
      queryKey: ['moodle', 'grades', id],
      queryFn: () => keep(`grades:${id}`, () => moodleApi.grades(id)),
      staleTime: STALE,
      ...kept<MoodleGrade[]>(`grades:${id}`),
    }),
  assignment: (cmid: number, course: number) =>
    queryOptions({ queryKey: ['moodle', 'assignment', cmid], queryFn: () => moodleApi.assignment(cmid, course), staleTime: STALE }),
  publication: (cmid: number) =>
    queryOptions({ queryKey: ['moodle', 'publication', cmid], queryFn: () => moodleApi.publication(cmid), staleTime: STALE }),
  choice: (cmid: number, course: number) =>
    queryOptions({ queryKey: ['moodle', 'choice', cmid], queryFn: () => moodleApi.choice(cmid, course), staleTime: STALE }),
  page: (file: string) => queryOptions({ queryKey: ['moodle', 'page', file], queryFn: () => moodleApi.page(file), staleTime: 5 * STALE }),
}

export function sizeText(n: number): string {
  if (!n) return ''
  if (n < 1024) return `${n} B`
  if (n < 1024 ** 2) return `${Math.round(n / 1024)} KB`
  return `${(n / 1024 ** 2).toFixed(1)} MB`
}

/** "NSCS - Netzwerksysteme und Cyber Security - 5EHIF - SJ2627" -> code "NSCS", title "Netzwerksysteme und Cyber Security" */
export function courseTitle(c: { name: string; short?: string | null }): { code: string; title: string } {
  // teachers type a hyphen or an en dash (–) between the parts
  const parts = c.name.split(/\s+[-–]\s+/)
  if (parts.length >= 2 && parts[0].length <= 8) return { code: parts[0], title: parts[1] }
  return { code: (c.short ?? c.name).split(/[_\s]/)[0].slice(0, 6), title: c.name }
}
