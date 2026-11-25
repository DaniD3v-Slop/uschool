import { useEffect, useMemo, useState } from 'react'
import { Link, Outlet, useNavigate, useRouterState } from '@tanstack/react-router'
import { useQueries, useQuery } from '@tanstack/react-query'
import { ChevronRight, GraduationCap, Hash, Search, Users } from 'lucide-react'
import { Avatar } from '@/components/Avatar'
import { ErrorView, FailedServices } from '@/components/ErrorView'
import { HiddenGroup, move, NameInput, RowMenu, setPref } from '@/components/ItemMenu'
import { Button } from '@/components/ui/button'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { courseTitle, moodleQ } from '@/lib/moodle'
import { q } from '@/lib/query'
import type { Channel, Course } from '@/lib/types'
import { cn, mainChannel } from '@/lib/utils'
import { DueRow, Heading, HitRow, ReloadButton, type Hit } from '@/routes/moodle'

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
function link(c: Course) {
  if (c.source === 'moodle') return { to: '/moodle/$courseId', params: { courseId: String(moodleId(c)) } } as const
  const main = mainChannel(c.channels ?? [])
  return main ? ({ to: '/teams/$id', params: { id: main.id } } as const) : null
}

/** No course picked: on a wide screen the last used course opens by itself, so the tab never starts empty. */
export function NoCourse() {
  const courses = useQuery(q.courses())
  const navigate = useNavigate()
  const items = courses.data?.items ?? []
  const last = localStorage.getItem(LAST)
  const first = items.find((c) => c.id === last && link(c)) ?? items.find((c) => !c.hidden && link(c))
  useEffect(() => {
    const to = first && link(first)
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
  // Moodle's to-dos; without Moodle there are none
  const home = useQuery(moodleQ.home())
  const chats = useQuery(q.chats())
  const items = useMemo(() => courses.data?.items ?? [], [courses.data])
  const moodle = items.filter((c) => c.source === 'moodle')
  // Every Moodle course is read as soon as the tab opens: it opens without waiting and the search covers its files.
  const contents = useQueries({ queries: moodle.map((c) => moodleQ.course(moodleId(c))) })
  const [term, setTerm] = useState('')
  const [open, setOpen] = useState<Set<string>>(new Set())
  const [editing, setEditing] = useState<string | null>(null)
  const navigate = useNavigate()
  const t = term.trim().toLowerCase()
  const done = () => setEditing(null)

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
    localStorage.setItem(LAST, active)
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

  const { shown, hidden } = useMemo(() => {
    const shown = items
      .filter((c) => !c.hidden)
      .map((c) => {
        if (!c.channels) return c
        const channels = c.channels.filter((ch) => !ch.hidden)
        return { ...c, channels: !t || match(c, t) ? channels : channels.filter((ch) => match(ch, t)) }
      })
      .filter((c) => !t || match(c, t) || c.channels?.length)
    // hidden courses, and hidden channels of the teams that still show
    const hidden = items
      .flatMap((c): { course: Course; channel?: Channel }[] =>
        c.hidden ? [{ course: c }] : (c.channels ?? []).filter((ch) => ch.hidden).map((channel) => ({ course: c, channel })),
      )
      .filter((r) => !t || match(r.course, t) || (r.channel && match(r.channel, t)))
    return { shown, hidden }
  }, [items, t])

  const ids = items.map((c) => c.id)
  const shownIds = shown.map((c) => c.id)
  const menu = (c: Course, i: number) => ({
    hidden: false,
    onRename: () => setEditing(c.id),
    onHide: () => void setPref('course', c.id, { hidden: true }),
    onUp: i > 0 ? () => move('course', ids, shownIds, c.id, -1) : undefined,
    onDown: i < shown.length - 1 ? () => move('course', ids, shownIds, c.id, 1) : undefined,
  })
  const channelRow = 'ml-6 flex items-center gap-2 rounded-lg px-3 py-1.5 text-sm transition-colors hover:bg-white/5'

  const moodleRow = (c: Course, i: number) => {
    const { code, title } = courseTitle(c)
    const badge = <span className="grid size-8 shrink-0 place-items-center rounded-lg bg-primary/15 text-[11px] font-semibold text-primary">{code}</span>
    if (editing === c.id)
      return (
        <div key={c.id} className="flex items-center gap-3 px-2 py-2">
          {badge}
          <NameInput kind="course" item={c} onDone={done} />
        </div>
      )
    return (
      <RowMenu key={c.id} {...menu(c, i)}>
        <Link
          to="/moodle/$courseId"
          params={{ courseId: String(moodleId(c)) }}
          className={cn('flex items-center gap-3 rounded-lg px-2 py-2 transition-colors hover:bg-white/5', active === c.id && 'bg-white/10')}
        >
          {badge}
          <span className="min-w-0 flex-1 truncate text-sm font-medium">{title}</span>
          {c.grade && <span className="shrink-0 text-xs text-muted-foreground">{c.grade}</span>}
        </Link>
      </RowMenu>
    )
  }

  const teamRow = (c: Course, i: number) => {
    const channels = c.channels ?? []
    const all = items.find((x) => x.id === c.id)?.channels?.map((ch) => ch.id) ?? []
    const shownChannels = channels.map((ch) => ch.id)
    const isOpen = !!t || open.has(c.id)
    const hasUnread = channels.some((ch) => unread.has(ch.id))
    return (
      <Collapsible
        key={c.id}
        open={isOpen}
        onOpenChange={(o) => {
          setOpen((s) => {
            const n = new Set(s)
            if (o) n.add(c.id)
            else n.delete(c.id)
            return n
          })
          // opening a team shows its main channel (with the class assignments next to it)
          const main = mainChannel(channels)
          if (o && main && !channels.some((ch) => ch.id === activeChannel)) void navigate({ to: '/teams/$id', params: { id: main.id } })
        }}
      >
        {editing === c.id ? (
          <div className="flex items-center gap-3 px-2 py-2">
            <Avatar name={c.name} className="size-8 rounded-lg text-xs" />
            <NameInput kind="course" item={c} onDone={done} />
          </div>
        ) : (
          <RowMenu {...menu(c, i)}>
            <CollapsibleTrigger className="flex w-full items-center gap-3 rounded-lg px-2 py-2 text-left transition-colors hover:bg-white/5">
              <Avatar name={c.name} className="size-8 rounded-lg text-xs" />
              <span className={cn('flex-1 truncate text-sm', hasUnread && !isOpen ? 'font-semibold' : 'font-medium')}>{c.name}</span>
              {hasUnread && !isOpen && <span className="size-2 shrink-0 rounded-full bg-primary" />}
              <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', isOpen && 'rotate-90')} />
            </CollapsibleTrigger>
          </RowMenu>
        )}
        <CollapsibleContent>
          {channels.map((ch, ci) =>
            editing === ch.id ? (
              <div key={ch.id} className="ml-6 flex items-center gap-2 px-3 py-1 text-muted-foreground">
                <Hash className="size-4 shrink-0" />
                <NameInput kind="channel" item={ch} onDone={done} />
              </div>
            ) : (
              <RowMenu
                key={ch.id}
                hidden={false}
                onRename={() => setEditing(ch.id)}
                onHide={() => void setPref('channel', ch.id, { hidden: true })}
                onUp={ci > 0 ? () => move('channel', all, shownChannels, ch.id, -1) : undefined}
                onDown={ci < shownChannels.length - 1 ? () => move('channel', all, shownChannels, ch.id, 1) : undefined}
              >
                <Link
                  to="/teams/$id"
                  params={{ id: ch.id }}
                  className={cn(channelRow, unread.has(ch.id) ? 'font-semibold text-foreground' : 'text-muted-foreground hover:text-foreground')}
                  activeProps={{ className: 'bg-white/10 !text-foreground' }}
                >
                  <Hash className="size-4 shrink-0" />
                  <span className="flex-1 truncate">{ch.name}</span>
                  {unread.has(ch.id) && <span className="size-2 shrink-0 rounded-full bg-primary" />}
                </Link>
              </RowMenu>
            ),
          )}
        </CollapsibleContent>
      </Collapsible>
    )
  }

  const hiddenRow = ({ course, channel }: { course: Course; channel?: Channel }) => {
    const item = channel ?? course
    const kind = channel ? 'channel' : 'course'
    const icon = channel ? <Hash className="size-4 shrink-0" /> : course.source === 'moodle' ? <GraduationCap className="size-4 shrink-0" /> : <Users className="size-4 shrink-0" />
    if (editing === item.id)
      return (
        <div key={item.id} className="ml-6 flex items-center gap-2 px-3 py-1 text-muted-foreground">
          {icon}
          <NameInput kind={kind} item={item} onDone={done} />
        </div>
      )
    const label = (
      <>
        {icon}
        <span className="min-w-0 flex-1 truncate">
          {item.name}
          {channel && <span className="ml-2 text-xs opacity-60">{course.name}</span>}
        </span>
      </>
    )
    const row = cn(channelRow, 'text-muted-foreground hover:text-foreground')
    const to = channel ? ({ to: '/teams/$id', params: { id: channel.id } } as const) : link(course)
    return (
      <RowMenu key={item.id} hidden onRename={() => setEditing(item.id)} onHide={() => void setPref(kind, item.id, { hidden: false })}>
        {to ? (
          <Link {...to} className={row} activeProps={{ className: 'bg-white/10 !text-foreground' }}>
            {label}
          </Link>
        ) : (
          <div className={row}>{label}</div>
        )}
      </RowMenu>
    )
  }

  const due = home.data?.due ?? []
  return (
    <aside className={cn('flex min-h-0 flex-col', className)}>
      <div className="flex h-14 shrink-0 items-center gap-2 px-4">
        <h1 className="flex-1 text-xl font-semibold">Courses</h1>
        {moodle.length > 0 && <ReloadButton />}
      </div>
      <div className="relative mx-3 mb-2">
        <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input className="pl-8" placeholder="Search" aria-label="Search" value={term} onChange={(e) => setTerm(e.target.value)} />
      </div>
      <div className="tm-scroll min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
        {courses.isError && <ErrorView error={courses.error} retry={() => void courses.refetch()} />}
        <FailedServices failed={courses.data?.failed} />
        {courses.isPending && Array.from({ length: 6 }, (_, i) => <Skeleton key={i} className="mx-2 mb-2 h-12 rounded-lg" />)}
        {courses.data && !items.length && !courses.data.failed && (
          <div className="flex flex-col items-center gap-3 p-10 text-center text-muted-foreground">
            <p>Connect Teams or Moodle to see your courses</p>
            <Button size="sm" asChild>
              <Link to="/settings">Settings</Link>
            </Button>
          </div>
        )}

        {!t && due.length > 0 && (
          <>
            <Heading>Open</Heading>
            {due.map((d) => (
              <DueRow key={d.url} d={d} course />
            ))}
            <Heading>Courses</Heading>
          </>
        )}

        {shown.map((c, i) => (c.source === 'moodle' ? moodleRow(c, i) : teamRow(c, i)))}
        <HiddenGroup count={hidden.length} forceOpen={!!t}>
          {hidden.map(hiddenRow)}
        </HiddenGroup>

        {t && hits.length > 0 && <Heading>Files and activities</Heading>}
        {hits.map((h) => (
          <HitRow key={h.key} hit={h} />
        ))}
        {t && !shown.length && !hidden.length && !hits.length && courses.data && <p className="p-10 text-center text-muted-foreground">Nothing found</p>}
      </div>
    </aside>
  )
}
