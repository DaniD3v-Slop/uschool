import { useEffect, useMemo, useState } from 'react'
import { RowsSkeleton } from '@/components/Skeletons'
import { Empty } from '@/components/Empty'
import { Link, Outlet, useNavigate, useRouterState } from '@tanstack/react-router'
import { useQueries, useQuery } from '@tanstack/react-query'
import { ChevronRight, GraduationCap, Hash, Users } from 'lucide-react'
import { SearchField } from '@/components/SearchField'
import { ErrorView, FailedServices } from '@/components/ErrorView'
import { PrefList, Row } from '@/components/PrefList'
import { SubjectMenu } from '@/components/SubjectMenu'
import { Button } from '@/components/ui/button'
import { courseTitle, moodleQ } from '@/lib/moodle'
import { q } from '@/lib/query'
import type { Channel, Course } from '@/lib/types'
import { subjectTint, useSubjectIndex } from '@/lib/subjects'
import { cn, mainChannel } from '@/lib/utils'
import { Heading, HitRow, type Hit } from '@/routes/moodle'
import { saveSetting, setting } from '@/lib/settings'

const detailPath = /^\/(teams|moodle)\/[^/]+/

/** Teams teams and Moodle courses in one list; a team opens its channels, a Moodle course its page. */
export function CoursesLayout() {
  const path = useRouterState({ select: (s) => s.location.pathname })
  const detail = detailPath.test(path)
  return (
    <div className="flex h-full">
      <CourseList path={path} className={cn('w-full md:w-80 md:border-r', detail && 'hidden md:flex')} />
      <section className={cn('min-w-0 flex-1', !detail && 'hidden md:block')}>
        <Outlet />
      </section>
    </div>
  )
}

/** The course opened last in this browser. */
const LAST = 'course:last'

const moodleId = (c: Course) => Number(c.id.slice('moodle:'.length))

/** Where a course opens: a team at its main channel, a Moodle course at its page. */
export function courseLink(c: Course) {
  if (c.source === 'moodle') return { to: '/moodle/$courseId', params: { courseId: String(moodleId(c)) } } as const
  const main = mainChannel(c.channels ?? [])
  return main ? ({ to: '/teams/$id', params: { id: main.id } } as const) : null
}

/** No course picked: on a wide screen the last used course opens by itself, so the tab never starts empty. */
export function NoCourse() {
  const courses = useQuery(q.courses())
  const navigate = useNavigate()
  const items = courses.data?.items ?? []
  const last = setting<string>(LAST)
  const first = items.find((c) => c.id === last && courseLink(c)) ?? items.find((c) => !c.hidden && courseLink(c))
  useEffect(() => {
    const to = first && courseLink(first)
    if (to && matchMedia('(min-width: 768px)').matches) void navigate({ ...to, replace: true })
  }, [first, navigate])
  return (
    <div className="flex h-full items-center justify-center text-muted-foreground">
      <GraduationCap className="size-10 opacity-30" />
    </div>
  )
}

/** Search finds a course or channel by its own name and by the service's. */
const match = (x: Channel, t: string) => x.name.toLowerCase().includes(t) || x.original.toLowerCase().includes(t)

function CourseList({ path, className }: { path: string; className?: string }) {
  const courses = useQuery(q.courses())
  const index = useSubjectIndex()
  // Moodle's to-dos; without Moodle there are none
  const chats = useQuery(q.chats())
  const items = useMemo(() => courses.data?.items ?? [], [courses.data])
  const moodle = items.filter((c) => c.source === 'moodle')
  const [term, setTerm] = useState('')
  // The filter covers the files of every Moodle course, so they are read once someone types.
  const contents = useQueries({ queries: moodle.map((c) => ({ ...moodleQ.course(moodleId(c)), enabled: term.trim() !== '' })) })
  const [open, setOpen] = useState<Set<string>>(new Set())
  const navigate = useNavigate()
  const t = term.trim().toLowerCase()

  // channels with unread messages (only those with activity show up in the chat service list)
  const unread = useMemo(() => new Set(chats.data?.filter((c) => c.kind === 'channel' && c.unread).map((c) => c.id)), [chats.data])

  const active = useMemo(() => {
    const m = path.match(detailPath)
    if (!m) return null
    const id = decodeURIComponent(path.split('/')[2])
    if (m[1] === 'moodle') return `moodle:${id}`
    return items.find((c) => c.channels?.some((ch) => ch.id === id))?.id ?? null
  }, [path, items])
  const activeChannel = path.startsWith('/teams/') ? decodeURIComponent(path.split('/')[2]) : null

  // the open course is the one to come back to, and its team starts expanded
  useEffect(() => {
    if (!active) return
    if (setting(LAST) !== active) saveSetting(LAST, active)
    if (active.startsWith('teams:')) setOpen((s) => (s.has(active) ? s : new Set(s).add(active)))
  }, [active])

  const hits = useMemo(() => {
    if (!t) return []
    const out: Hit[] = []
    moodle.forEach((course, i) => {
      const at = { courseId: moodleId(course), code: courseTitle(course).code }
      for (const s of contents[i]?.data?.sections ?? []) {
        for (const module of s.modules) {
          if (module.type === 'label') continue
          if (module.name.toLowerCase().includes(t)) out.push({ key: `m${module.cmid}`, ...at, module })
          else
            for (const file of module.files.filter((f) => f.name.toLowerCase().includes(t)))
              out.push({ key: `f${module.cmid}${file.name}`, ...at, module, file })
        }
      }
    })
    return out.slice(0, 60)
    // contents is a new array on every render: its data only changes when a query updates
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [t, items, contents.map((c) => c.dataUpdatedAt).join()])

  // a team shows when it or one of its channels matches; then only the matching channels show
  const found = useMemo(
    () =>
      items
        .map((c) => (!c.channels || !t || match(c, t) ? c : { ...c, channels: c.channels.filter((ch) => match(ch, t)) }))
        .filter((c) => !t || match(c, t) || c.channels?.length),
    [items, t],
  )

  const isOpen = (c: Course) => !!t || open.has(c.id)
  // a team that isn't showing opens at its default channel (with the class assignments next to it); the one showing folds
  const toggle = (c: Course) => {
    const channels = items.find((x) => x.id === c.id)?.channels ?? []
    const here = channels.some((ch) => ch.id === activeChannel)
    const opening = !here || !isOpen(c)
    setOpen((s) => {
      const n = new Set(s)
      if (opening) n.add(c.id)
      else n.delete(c.id)
      return n
    })
    const main = mainChannel(channels)
    if (!here && main) void navigate({ to: '/teams/$id', params: { id: main.id } })
  }

  const lead = (c: Course) =>
    c.source === 'moodle' ? (
      <span className="grid size-8 shrink-0 place-items-center rounded-sm border font-mono text-[10px] font-medium text-muted-foreground">{courseTitle(c).code}</span>
    ) : (
      <span className="grid size-8 shrink-0 place-items-center rounded-sm border text-muted-foreground">
        <Users className="size-4" />
      </span>
    )
  const row = (c: Course, lead: React.ReactNode) =>
    c.source === 'moodle' ? (
      <Row
        {...subjectTint(index.course(c.id))}
        link={{ to: '/moodle/$courseId', params: { courseId: String(moodleId(c)) } }}
        lead={lead}
        name={courseTitle(c).title}
        end={c.grade && <span className="shrink-0 text-xs text-muted-foreground">{c.grade}</span>}
        active={active === c.id}
      />
    ) : (
      <Row
        {...subjectTint(index.course(c.id))}
        lead={lead}
        name={c.name}
        unread={!isOpen(c) && !!c.channels?.some((ch) => unread.has(ch.id))}
        end={<ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', isOpen(c) && 'rotate-90')} />}
        aria-expanded={isOpen(c)}
        onClick={() => toggle(c)}
      />
    )
  const channels = (c: Course) =>
    c.channels &&
    isOpen(c) && (
      <PrefList
        kind="channel"
        nested
        items={c.channels}
        order={items.find((x) => x.id === c.id)?.channels?.map((ch) => ch.id)}
        first="Make default"
        openHidden={!!t}
        lead={() => <Hash className="size-4 shrink-0" />}
        row={(ch, lead) => <Row nested link={{ to: '/teams/$id', params: { id: ch.id } }} lead={lead} name={ch.name} unread={unread.has(ch.id)} />}
      />
    )

  return (
    <aside className={cn('flex min-h-0 flex-col', className)}>
      <div className="flex h-14 shrink-0 items-center gap-2 px-4">
        <h1 className="flex-1 text-xl font-semibold">Courses</h1>
      </div>
      <SearchField className="mx-3 mb-2" value={term} onChange={setTerm} />
      <div className="tm-scroll min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
        {courses.isError && <ErrorView error={courses.error} retry={() => void courses.refetch()} />}
        <FailedServices failed={courses.data?.failed} />
        {courses.isPending && <RowsSkeleton lead="square" lines={1} />}
        {courses.data && !items.length && !courses.data.failed && (
          <div className="flex flex-col items-center gap-3 p-10 text-center text-muted-foreground">
            <p>Connect Teams or Moodle to see your courses</p>
            <Button size="sm" asChild>
              <Link to="/settings">Settings</Link>
            </Button>
          </div>
        )}

        <PrefList
          kind="course"
          items={found}
          order={items.map((c) => c.id)}
          openHidden={!!t}
          lead={lead}
          row={row}
          below={channels}
          menu={(c) => <SubjectMenu course={c.id} />}
        />

        {t && hits.length > 0 && <Heading>Files and activities</Heading>}
        {hits.map((h) => (
          <HitRow key={h.key} hit={h} />
        ))}
        {t && !found.length && !hits.length && courses.data && <Empty>Nothing found</Empty>}
      </div>
    </aside>
  )
}
