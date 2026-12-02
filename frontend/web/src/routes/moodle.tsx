import { useEffect, useMemo, useRef, useState } from 'react'
import { Link, useNavigate, useParams, useRouterState, useSearch } from '@tanstack/react-router'
import { useIsFetching, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  ArrowLeft,
  CheckCircle2,
  ChevronRight,
  ClipboardList,
  Download,
  ExternalLink,
  File,
  FileImage,
  FileSpreadsheet,
  FileText,
  FileVideo,
  Folder,
  Link2,
  ListChecks,
  Lock,
  Presentation,
  RotateCw,
} from 'lucide-react'
import { toast } from 'sonner'
import { CourseSearch } from '@/components/CourseSearch'
import { ErrorView } from '@/components/ErrorView'
import { Lightbox } from '@/components/Lightbox'
import { Skeleton } from '@/components/ui/skeleton'
import { errorText, fileUrl } from '@/lib/api'
import { dueText, safeHtml, webHref } from '@/lib/format'
import { q } from '@/lib/query'
import {
  courseTitle,
  moodleApi,
  moodleQ,
  sizeText,
  type MoodleCourseContent,
  type MoodleDue,
  type MoodleFile,
  type MoodleGrade,
  type MoodleModule,
} from '@/lib/moodle'
import { ChoiceBody, PublicationBody } from '@/routes/moodle-choice'
import { cn, useStoredOpen } from '@/lib/utils'
import { MoodleAssignmentView } from '@/routes/moodle-assignment'

/** Reload: a fresh read of Moodle's home empties the server cache, then everything on screen is read again. */
export function ReloadButton() {
  const qc = useQueryClient()
  const fetching = useIsFetching({ queryKey: ['moodle'] }) > 0
  const reload = async () => {
    try {
      await moodleApi.home(true)
      await Promise.all([qc.invalidateQueries({ queryKey: ['moodle'] }), qc.invalidateQueries({ queryKey: ['courses'] })])
    } catch (e) {
      toast.error(errorText(e))
    }
  }
  return (
    <button
      className="rounded-md p-1.5 text-muted-foreground hover:bg-white/10 hover:text-foreground"
      onClick={() => void reload()}
      aria-label="Reload"
      title="Reload"
    >
      <RotateCw className={cn('size-4', fetching && 'animate-spin')} />
    </button>
  )
}

/** A Moodle activity or file whose name matches a search. */
export type Hit = { key: string; courseId: number; code: string; module: MoodleModule; file?: MoodleFile }

/** Something still to do (timeline): an assignment opens next to its course, everything else opens in Moodle. */
export function DueRow({ d, course }: { d: MoodleDue; course?: boolean }) {
  const due = dueText(d.due)
  const body = (
    <>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-medium">{d.name}</span>
        {course && <span className="block truncate text-xs text-muted-foreground">{courseTitle({ name: d.course }).code}</span>}
      </span>
      <span className={cn('shrink-0 text-xs', due.late ? 'text-destructive' : due.soon ? 'text-amber-400' : 'text-muted-foreground')}>{due.text}</span>
    </>
  )
  const cls = cn('flex items-center gap-3 rounded-lg py-2 transition-colors hover:bg-white/5', course ? 'px-3' : 'px-2')
  return d.type === 'assign' && d.cmid != null && d.courseId != null ? (
    <Link to="/moodle/$courseId" params={{ courseId: String(d.courseId) }} search={{ a: d.cmid }} className={cls}>
      {body}
    </Link>
  ) : (
    <a href={webHref(d.url)} target="_blank" rel="noopener noreferrer" className={cls}>
      {body}
    </a>
  )
}

export function Heading({ children }: { children: React.ReactNode }) {
  return <h2 className="px-3 pt-3 pb-1 text-xs font-medium tracking-wide text-muted-foreground uppercase">{children}</h2>
}

export function HitRow({ hit }: { hit: Hit }) {
  const { courseId, code, module, file } = hit
  const Icon = file ? iconFor(file.name) : moduleIcon(module)
  const body = (
    <>
      <Icon className="size-4 shrink-0 text-muted-foreground" strokeWidth={1.75} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm">{file?.name ?? module.name}</span>
        <span className="block truncate text-xs text-muted-foreground">{code}</span>
      </span>
    </>
  )
  const cls = 'flex items-center gap-3 rounded-lg px-3 py-2 transition-colors hover:bg-white/5'
  const target = file ?? (module.files.length === 1 && module.type === 'resource' ? module.files[0] : undefined)
  const href = target ? fileUrl(target.id) : webHref(module.link)
  if (href)
    return (
      <a href={href} target="_blank" rel="noopener noreferrer" className={cls}>
        {body}
      </a>
    )
  return (
    <Link
      to="/moodle/$courseId"
      params={{ courseId: String(courseId) }}
      search={module.type === 'assign' ? { a: module.cmid } : {}}
      hash={module.type === 'assign' ? undefined : `m${module.cmid}`}
      className={cls}
    >
      {body}
    </Link>
  )
}

// ---- one course ------------------------------------------------------------------------

const ICONS: [RegExp, typeof File][] = [
  [/\.(pdf|docx?|odt|rtf|txt|md)$/i, FileText],
  [/\.(pptx?|ppsx?|odp|key)$/i, Presentation],
  [/\.(xlsx?|ods|csv)$/i, FileSpreadsheet],
  [/\.(png|jpe?g|gif|webp|heic|bmp)$/i, FileImage],
  [/\.(mp4|mov|webm|mkv|avi)$/i, FileVideo],
]
const iconFor = (name: string) => ICONS.find(([re]) => re.test(name))?.[1] ?? File

function moduleIcon(m: MoodleModule) {
  if (m.type === 'assign') return ClipboardList
  if (m.type === 'folder') return Folder
  if (m.type === 'url') return Link2
  if (m.type === 'choice') return ListChecks
  if (m.type === 'publication') return Folder
  if (m.type === 'resource' && m.files.length) return iconFor(m.files[0].name)
  if (m.type === 'page') return FileText
  return ExternalLink
}

export function CoursePage() {
  const { courseId } = useParams({ from: '/shell/courses/moodle/$courseId' })
  const { a, tab } = useSearch({ from: '/shell/courses/moodle/$courseId' })
  const id = Number(courseId)
  const navigate = useNavigate()
  const qc = useQueryClient()
  const home = useQuery(moodleQ.home())
  const course = useQuery(moodleQ.course(id))
  const meta = useQuery(q.courses()).data?.items.find((c) => c.id === `moodle:${id}`)
  const { code, title } = courseTitle({ name: meta?.name || course.data?.name || '', short: meta?.short })
  const go = (search: { a?: number; tab?: 'grades' }, replace = true) =>
    void navigate({ to: '/moodle/$courseId', params: { courseId }, search, replace })
  // Opening an assignment is its own history step, so Back (and the phone's back gesture) returns to the course.
  const stepped = useRef(false)
  const open = (cmid: number) => {
    if (a == null) stepped.current = true
    go({ a: cmid, tab }, a != null)
  }
  const close = () => {
    if (stepped.current) {
      stepped.current = false
      history.back()
    } else go(tab ? { tab } : {})
  }
  const due = (home.data?.due ?? []).filter((d) => d.courseId === id)
  const total = course.data?.total ?? meta?.grade

  return (
    <div className="flex h-full min-w-0">
      <div className={cn('flex h-full min-w-0 flex-1 flex-col', a != null && 'hidden lg:flex')}>
        <header className="flex h-14 shrink-0 items-center gap-2 border-b px-2 md:px-4">
          <Link to="/courses" className="rounded-md p-1.5 text-muted-foreground hover:bg-white/10 hover:text-foreground md:hidden" aria-label="Back">
            <ArrowLeft className="size-5" />
          </Link>
          <h1 className="min-w-0 flex-1 truncate font-semibold">
            <span className="md:hidden">{code || title}</span>
            <span className="hidden md:inline">{title}</span>
            {code && title !== code && <span className="ml-2 hidden text-sm font-normal text-muted-foreground md:inline">{code}</span>}
          </h1>
          <CourseSearch course={`moodle:${id}`} />
          {(['Course', 'Grades'] as const).map((label) => {
            const on = (label === 'Grades') === (tab === 'grades')
            return (
              <button
                key={label}
                onClick={() => go(label === 'Grades' ? { tab: 'grades' } : {})}
                className={cn(
                  'rounded-md px-3 py-1 text-sm font-medium',
                  on ? 'bg-secondary text-foreground' : 'text-muted-foreground hover:bg-white/5 hover:text-foreground',
                )}
              >
                {label}
                {label === 'Grades' && total && <span className="ml-1.5 font-semibold text-primary tabular-nums">{total}</span>}
              </button>
            )
          })}
          <a
            href={`https://moodle.spengergasse.at/course/view.php?id=${id}`}
            target="_blank"
            rel="noopener noreferrer"
            title="Open in Moodle"
            aria-label="Open in Moodle"
            className="rounded-md p-1.5 text-muted-foreground hover:bg-white/10 hover:text-foreground"
          >
            <ExternalLink className="size-4" />
          </a>
        </header>
        <div className="tm-scroll min-h-0 flex-1 overflow-y-auto">
          <div className="mx-auto max-w-3xl px-2 py-4 pb-10 md:px-6">
            {tab === 'grades' ? (
              <Grades courseId={id} open={open} />
            ) : (
              <>
                {course.isError && !course.data && <ErrorView error={course.error} retry={() => void course.refetch()} />}
                {course.isPending && Array.from({ length: 8 }, (_, i) => <Skeleton key={i} className="mt-2 h-10 rounded-lg" />)}
                {due.length > 0 && (
                  <Card title="Open" fold={`moodle-due:${id}`}>
                    {due.map((d) => (
                      <DueRow key={d.url} d={d} />
                    ))}
                  </Card>
                )}
                {course.data && (
                  <Sections
                    course={course.data}
                    active={a}
                    open={open}
                    warm={(cmid) => void qc.prefetchQuery(moodleQ.assignment(cmid, id))}
                  />
                )}
              </>
            )}
          </div>
        </div>
      </div>
      {a != null && (
        <aside className="h-full w-full min-w-0 lg:w-[26rem] lg:shrink-0 lg:border-l">
          <MoodleAssignmentView cmid={a} courseId={id} onClose={close} />
        </aside>
      )}
    </div>
  )
}

/** A course section the way Moodle shows it: a card with its name, folding on a click on the heading; it stays folded
 * under `fold`. */
function Card({ title, fold, children }: { title: string; fold: string; children: React.ReactNode }) {
  const [open, setOpen] = useStoredOpen(fold, true)
  return (
    <section className="mb-3 rounded-xl border bg-card/40">
      <button className="flex w-full items-center gap-2 px-3 py-3 text-left" onClick={() => setOpen(!open)}>
        <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', open && 'rotate-90')} />
        <h2 className="min-w-0 flex-1 font-semibold">{title}</h2>
      </button>
      {open && <div className="px-2 pb-2">{children}</div>}
    </section>
  )
}

function Sections({
  course,
  active,
  open,
  warm,
}: {
  course: MoodleCourseContent
  active?: number
  open: (cmid: number) => void
  warm: (cmid: number) => void
}) {
  const [zoom, setZoom] = useState<string | null>(null)
  // a search hit points at an activity with #m<cmid>
  const hash = useRouterState({ select: (s) => s.location.hash })
  useEffect(() => {
    // after the router's own scroll
    const t = setTimeout(() => hash && document.getElementById(hash)?.scrollIntoView({ block: 'center' }), 50)
    return () => clearTimeout(t)
  }, [hash, course.id])
  if (!course.sections.length) return <p className="p-10 text-center text-muted-foreground">Empty</p>
  return (
    <div
      onClick={(e) => {
        const el = e.target as HTMLElement
        if (el.tagName === 'IMG' && el.closest('.tm-msg')) setZoom((el as HTMLImageElement).src)
      }}
    >
      {course.sections.map((s) => (
        <Card key={s.id} title={s.name} fold={`moodle-section:${s.id}`}>
          {s.summary && <Html html={s.summary} className="px-2 pb-2 text-sm text-muted-foreground" />}
          {s.modules.map((m) => (
            <ModuleRow key={m.cmid} m={m} active={active === m.cmid} target={hash === `m${m.cmid}`} open={open} warm={warm} courseId={course.id} />
          ))}
        </Card>
      ))}
      <Lightbox src={zoom} onClose={() => setZoom(null)} />
    </div>
  )
}

function Html({ html, className }: { html: string; className?: string }) {
  const clean = useMemo(() => safeHtml(html), [html])
  if (!clean.replace(/<[^>]+>|&nbsp;|\s/g, '') && !clean.includes('<img')) return null
  return <div className={cn('tm-msg overflow-x-auto leading-relaxed', className)} dangerouslySetInnerHTML={{ __html: clean }} />
}

// activity colours like Moodle's: hand-in pink, material blue, links and talk green, the rest grey
const TONES: Record<string, string> = {
  assign: 'bg-pink-500/15 text-pink-400',
  quiz: 'bg-pink-500/15 text-pink-400',
  resource: 'bg-sky-500/15 text-sky-400',
  folder: 'bg-sky-500/15 text-sky-400',
  page: 'bg-sky-500/15 text-sky-400',
  choice: 'bg-amber-500/15 text-amber-400',
  publication: 'bg-sky-500/15 text-sky-400',
  url: 'bg-emerald-500/15 text-emerald-400',
  forum: 'bg-emerald-500/15 text-emerald-400',
  other: 'bg-white/5 text-muted-foreground',
}

function Tile({ icon: Icon, tone }: { icon: typeof File; tone: string }) {
  return (
    <span className={cn('grid size-8 shrink-0 place-items-center rounded-lg', tone)}>
      <Icon className="size-[18px]" strokeWidth={1.75} />
    </span>
  )
}

const rowCls = 'flex min-w-0 flex-1 items-center gap-3 px-2 py-2 text-left'

function FileRow({ f, indent, target }: { f: MoodleFile; indent?: boolean; target?: boolean }) {
  const Icon = iconFor(f.name)
  return (
    <div className={cn('group relative flex items-center rounded-lg text-sm transition-colors hover:bg-white/5', indent && 'ml-10', target && 'bg-white/10')}>
      <a className={rowCls} href={fileUrl(f.id)} target="_blank" rel="noopener noreferrer">
        <Tile icon={Icon} tone={TONES.resource} />
        <span className="min-w-0 flex-1 truncate">{f.name}</span>
        <span className="hidden shrink-0 text-xs text-muted-foreground group-hover:invisible sm:block">{sizeText(f.size)}</span>
      </a>
      <a
        href={fileUrl(f.id, 'download')}
        className="absolute top-1/2 right-1 hidden -translate-y-1/2 rounded p-1.5 text-muted-foreground group-hover:block hover:bg-white/10 hover:text-foreground"
        aria-label="Download"
      >
        <Download className="size-4" />
      </a>
    </div>
  )
}

function ModuleRow({
  m,
  active,
  target,
  open,
  warm,
  courseId,
}: {
  m: MoodleModule
  active: boolean
  /** a search hit points here: marked, and a folder or page opens */
  target: boolean
  open: (cmid: number) => void
  warm: (cmid: number) => void
  courseId: number
}) {
  const [expanded, setExpanded] = useStoredOpen(`moodle-module:${m.cmid}`, target || (m.type === 'folder' && m.files.length <= 6))
  useEffect(() => {
    if (target) setExpanded(true)
  }, [target])
  const id = `m${m.cmid}`
  if (m.type === 'label') return <Html html={m.description} className="px-2 py-2 text-sm" />

  const Icon = moduleIcon(m)
  const due = m.dates.find((d) => d.id === 'duedate')?.time ?? null
  const dueInfo = due ? dueText(due) : null
  const name = (
    <>
      <Tile icon={Icon} tone={TONES[m.type] ?? TONES.other} />
      <span className="min-w-0 flex-1 truncate">{m.name}</span>
    </>
  )
  const wrap = (child: React.ReactNode, below?: React.ReactNode) => (
    <div id={id}>
      <div className={cn('group flex items-center rounded-lg text-sm transition-colors hover:bg-white/5', (active || target) && 'bg-white/10')}>{child}</div>
      {below}
    </div>
  )

  if (m.restricted)
    return wrap(
      <div className={cn(rowCls, 'text-muted-foreground')} title={m.restricted}>
        <Tile icon={Lock} tone={TONES.other} />
        <span className="min-w-0 flex-1 truncate">{m.name}</span>
      </div>,
    )
  if (m.type === 'assign')
    return wrap(
      <button className={rowCls} onClick={() => open(m.cmid)} onMouseEnter={() => warm(m.cmid)}>
        {name}
        {/* one rule for the right slot: the grade, else a check when handed in, else when it is due */}
        {m.grade ? (
          <span className="shrink-0 text-sm font-semibold tabular-nums">{m.grade}</span>
        ) : m.status === 'submitted' || m.done ? (
          <CheckCircle2 className="size-4 shrink-0 text-primary" />
        ) : (
          dueInfo && (
            <span className={cn('shrink-0 text-xs', dueInfo.late ? 'text-destructive' : dueInfo.soon ? 'text-amber-400' : 'text-muted-foreground')}>
              {dueInfo.text}
            </span>
          )
        )}
      </button>,
    )
  if (m.type === 'resource' && m.files.length === 1) return <div id={id}><FileRow f={{ ...m.files[0], name: m.name }} target={target} /></div>
  if (m.type === 'folder' || (m.type === 'resource' && m.files.length > 1))
    return wrap(
      <button className={rowCls} onClick={() => setExpanded(!expanded)}>
        {name}
        <span className="shrink-0 text-xs text-muted-foreground">{m.files.length}</span>
        <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', expanded && 'rotate-90')} />
      </button>,
      expanded && m.files.map((f) => <FileRow key={f.id} f={f} indent />),
    )
  if (m.type === 'page' && m.files.length)
    return wrap(
      <button className={rowCls} onClick={() => setExpanded(!expanded)}>
        {name}
        <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', expanded && 'rotate-90')} />
      </button>,
      expanded && <PageBody file={(m.files.find((f) => f.name === 'index.html') ?? m.files[0]).id} />,
    )
  if (m.type === 'choice')
    return wrap(
      <button className={rowCls} onClick={() => setExpanded(!expanded)}>
        {name}
        <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', expanded && 'rotate-90')} />
      </button>,
      expanded && <ChoiceBody cmid={m.cmid} courseId={courseId} />,
    )
  if (m.type === 'publication')
    return wrap(
      <button className={rowCls} onClick={() => setExpanded(!expanded)}>
        {name}
        <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', expanded && 'rotate-90')} />
      </button>,
      expanded && <PublicationBody cmid={m.cmid} url={m.url} />,
    )
  // links, forums, quizzes and everything else open where they live
  return wrap(
    <a className={rowCls} href={webHref(m.link ?? m.url)} target="_blank" rel="noopener noreferrer">
      {name}
      {m.done && <CheckCircle2 className="size-4 shrink-0 text-primary" />}
    </a>,
  )
}

function PageBody({ file }: { file: string }) {
  const page = useQuery(moodleQ.page(file))
  if (page.isPending) return <Skeleton className="mx-2 my-2 ml-12 h-16 rounded-lg" />
  if (page.isError) return <ErrorView error={page.error} retry={() => void page.refetch()} />
  return <Html html={page.data.html} className="mb-2 ml-12 rounded-lg bg-card p-3 text-sm" />
}

function Grades({ courseId, open }: { courseId: number; open: (cmid: number) => void }) {
  const grades = useQuery(moodleQ.grades(courseId))
  if (grades.isError && !grades.data) return <ErrorView error={grades.error} retry={() => void grades.refetch()} />
  if (grades.isPending) return <>{Array.from({ length: 6 }, (_, i) => <Skeleton key={i} className="mt-2 h-12 rounded-lg" />)}</>
  if (!grades.data.length) return <p className="p-10 text-center text-muted-foreground">No grades</p>
  return (
    <section className="rounded-xl border bg-card/40 p-2">
      {grades.data.map((g, i) => (
        <GradeRow key={i} g={g} open={g.type === 'assign' && g.cmid ? () => open(g.cmid!) : undefined} />
      ))}
    </section>
  )
}

function GradeRow({ g, open }: { g: MoodleGrade; open?: () => void }) {
  const graded = g.grade !== '-'
  const body = (
    <>
      <span className="min-w-0 flex-1">
        <span className={cn('block truncate text-sm', g.total && 'font-semibold')}>{g.name}</span>
        {g.feedback && <span className="mt-0.5 block text-xs whitespace-pre-line text-muted-foreground">{g.feedback}</span>}
      </span>
      <span className="shrink-0 text-right">
        <span className={cn('block text-sm tabular-nums', graded ? 'font-semibold' : 'text-muted-foreground')}>{g.grade}</span>
        {graded && g.range && <span className="block text-xs text-muted-foreground tabular-nums">{g.range}</span>}
      </span>
    </>
  )
  const cls = cn('flex w-full items-start gap-3 rounded-lg px-2 py-2 text-left', g.total && 'mt-1 border-t pt-3')
  return open ? (
    <button className={cn(cls, 'transition-colors hover:bg-white/5')} onClick={open}>
      {body}
    </button>
  ) : (
    <div className={cls}>{body}</div>
  )
}
