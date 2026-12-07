import type { MailSearch } from '@/routes/mail'
import { createRootRoute, createRoute, createRouter, lazyRouteComponent, Outlet, redirect } from '@tanstack/react-router'
import { AppShell } from '@/components/AppShell'
import { RouteError } from '@/components/ErrorView'
import { queryClient } from '@/lib/query'
import { settingsQ } from '@/lib/settings'

const rootRoute = createRootRoute({ component: Outlet })

const loginRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/login',
  validateSearch: (s: Record<string, unknown>): { redirect?: string } =>
    typeof s.redirect === 'string' ? { redirect: s.redirect } : {},
  component: lazyRouteComponent(() => import('@/routes/login'), 'LoginPage'),
})

const connectRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/connect',
  component: lazyRouteComponent(() => import('@/routes/connect'), 'ConnectPage'),
})

const consentRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/consent',
  validateSearch: (s: Record<string, unknown>): { request: string } => ({ request: String(s.request ?? '') }),
  component: lazyRouteComponent(() => import('@/routes/consent'), 'ConsentPage'),
})

// The rail and the pages start from the user's settings, so nothing jumps once they arrive.
const shellRoute = createRoute({
  getParentRoute: () => rootRoute,
  id: 'shell',
  component: AppShell,
  loader: () => queryClient.ensureQueryData(settingsQ).catch(() => undefined),
})

const indexRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/',
  beforeLoad: () => {
    throw redirect({ to: '/timetable', replace: true })
  },
})

type TimetableSearch = { kind?: 'class' | 'teacher' | 'room'; id?: number; week?: string }

const timetableSearch = (s: Record<string, unknown>): TimetableSearch => {
  const out: TimetableSearch = {}
  if ((s.kind === 'class' || s.kind === 'teacher' || s.kind === 'room') && Number(s.id) > 0) {
    out.kind = s.kind
    out.id = Number(s.id)
  }
  if (typeof s.week === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(s.week)) out.week = s.week
  return out
}

const timetableRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/timetable',
  validateSearch: timetableSearch,
  component: lazyRouteComponent(() => import('@/routes/timetable'), 'TimetablePage'),
})

const chatsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/chats',
  component: lazyRouteComponent(() => import('@/routes/chats'), 'ChatsLayout'),
})

const chatsIndexRoute = createRoute({
  getParentRoute: () => chatsRoute,
  path: '/',
  component: lazyRouteComponent(() => import('@/routes/chats'), 'NoChat'),
})

const chatRoute = createRoute({
  getParentRoute: () => chatsRoute,
  path: '$id',
  component: lazyRouteComponent(() => import('@/routes/conversation'), 'ConversationPage'),
})

// Teams channels and Moodle courses open next to one course list.
const coursesRoute = createRoute({
  getParentRoute: () => shellRoute,
  id: 'courses',
  component: lazyRouteComponent(() => import('@/routes/courses'), 'CoursesLayout'),
})

const coursesIndexRoute = createRoute({
  getParentRoute: () => coursesRoute,
  path: '/courses',
  component: lazyRouteComponent(() => import('@/routes/courses'), 'NoCourse'),
})

// the former Teams and Moodle tabs
const toCourses = () => {
  throw redirect({ to: '/courses', replace: true })
}
const teamsRoute = createRoute({ getParentRoute: () => shellRoute, path: '/teams', beforeLoad: toCourses })
const moodleRoute = createRoute({ getParentRoute: () => shellRoute, path: '/moodle', beforeLoad: toCourses })

const channelRoute = createRoute({
  getParentRoute: () => coursesRoute,
  path: '/teams/$id',
  validateSearch: (s: Record<string, unknown>): { tab?: 'files' } => (s.tab === 'files' ? { tab: 'files' } : {}),
  component: lazyRouteComponent(() => import('@/routes/conversation'), 'ChannelPage'),
})

const mailSearch = (s: Record<string, unknown>): MailSearch => {
  const out: MailSearch = {}
  if (s.folder === 'sent' || s.folder === 'archive') out.folder = s.folder
  if (s.compose === true || s.compose === 'true') out.compose = true
  if (out.compose && typeof s.to === 'string' && s.to.includes('@')) out.to = s.to
  return out
}

const mailRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/mail',
  validateSearch: mailSearch,
  component: lazyRouteComponent(() => import('@/routes/mail'), 'MailLayout'),
})

const mailIndexRoute = createRoute({
  getParentRoute: () => mailRoute,
  path: '/',
  component: lazyRouteComponent(() => import('@/routes/mail'), 'NoMail'),
})

const mailItemRoute = createRoute({
  getParentRoute: () => mailRoute,
  path: '$id',
  component: lazyRouteComponent(() => import('@/routes/mail'), 'MailPage'),
})

const assignmentsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/assignments',
  validateSearch: (s: Record<string, unknown>): { all?: boolean } => (s.all === true || s.all === 'true' ? { all: true } : {}),
  component: lazyRouteComponent(() => import('@/routes/assignments'), 'AssignmentsPage'),
})

const assignmentRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/assignments/$classId/$id',
  component: lazyRouteComponent(() => import('@/routes/assignment'), 'AssignmentPage'),
})

const absencesSearch = (s: Record<string, unknown>) => {
  const out: { tab?: 'attendance'; range?: 's1' | 's2' | 'year'; from?: string; to?: string } = {}
  const day = (v: unknown) => (typeof v === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(v) ? v : undefined)
  if (s.tab === 'attendance') out.tab = 'attendance'
  if (s.range === 's1' || s.range === 's2' || s.range === 'year') out.range = s.range
  if (day(s.from) && day(s.to)) {
    out.from = day(s.from)
    out.to = day(s.to)
  }
  return out
}

const absencesRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/absences',
  validateSearch: absencesSearch,
  component: lazyRouteComponent(() => import('@/routes/absences'), 'AbsencesPage'),
})

const moodleCourseRoute = createRoute({
  getParentRoute: () => coursesRoute,
  path: '/moodle/$courseId',
  // a: the open assignment (cmid)
  validateSearch: (s: Record<string, unknown>): { a?: number; tab?: 'grades' } => {
    const out: { a?: number; tab?: 'grades' } = {}
    if (Number.isInteger(Number(s.a)) && Number(s.a) > 0) out.a = Number(s.a)
    if (s.tab === 'grades') out.tab = 'grades'
    return out
  },
  component: lazyRouteComponent(() => import('@/routes/moodle'), 'CoursePage'),
})

const booksRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/books',
  component: lazyRouteComponent(() => import('@/routes/books'), 'BooksLayout'),
})

const booksIndexRoute = createRoute({
  getParentRoute: () => booksRoute,
  path: '/',
  component: lazyRouteComponent(() => import('@/routes/books'), 'NoBook'),
})

const bookRoute = createRoute({
  getParentRoute: () => booksRoute,
  path: '$bookId',
  // p: viewer page to open, q: search words to mark
  validateSearch: (s: Record<string, unknown>): { p?: number; q?: string } => {
    const out: { p?: number; q?: string } = {}
    if (Number.isInteger(Number(s.p)) && Number(s.p) > 0) out.p = Number(s.p)
    if (typeof s.q === 'string' && s.q.trim()) out.q = s.q
    return out
  },
  component: lazyRouteComponent(() => import('@/routes/books'), 'BookPage'),
})

const searchRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/search',
  // course: only this course's hits, as `moodle:{id}` or `teams:{team}`
  validateSearch: (s: Record<string, unknown>): { q?: string; course?: string } => {
    const out: { q?: string; course?: string } = {}
    if (typeof s.q === 'string' && s.q) out.q = s.q
    if (typeof s.course === 'string' && /^(moodle|teams):./.test(s.course)) out.course = s.course
    return out
  },
  component: lazyRouteComponent(() => import('@/routes/search'), 'SearchPage'),
})

const subjectsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/subjects',
  component: lazyRouteComponent(() => import('@/routes/subjects'), 'SubjectsPage'),
})

const subjectRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/subjects/$id',
  component: lazyRouteComponent(() => import('@/routes/subject'), 'SubjectPage'),
})

const settingsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: '/settings',
  component: lazyRouteComponent(() => import('@/routes/settings'), 'SettingsPage'),
})

const routeTree = rootRoute.addChildren([
  loginRoute,
  connectRoute,
  consentRoute,
  shellRoute.addChildren([
    indexRoute,
    timetableRoute,
    searchRoute,
    subjectsRoute,
    subjectRoute,
    chatsRoute.addChildren([chatsIndexRoute, chatRoute]),
    coursesRoute.addChildren([coursesIndexRoute, channelRoute, moodleCourseRoute]),
    teamsRoute,
    moodleRoute,
    mailRoute.addChildren([mailIndexRoute, mailItemRoute]),
    assignmentsRoute,
    assignmentRoute,
    absencesRoute,
    booksRoute.addChildren([booksIndexRoute, bookRoute]),
    settingsRoute,
  ]),
])

export const router = createRouter({
  routeTree,
  defaultPreload: 'intent',
  defaultPreloadStaleTime: 0,
  defaultErrorComponent: RouteError,
  defaultPendingMs: 400,
})

declare module '@tanstack/react-router' {
  interface Register {
    router: typeof router
  }
}
