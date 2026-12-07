import { useEffect, useState, type KeyboardEvent } from 'react'
import { Empty } from '@/components/Empty'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { BookOpen, ClipboardList, FileText, Loader2, X } from 'lucide-react'
import { ErrorView } from '@/components/ErrorView'
import { SearchField } from '@/components/SearchField'
import { Snippet } from '@/components/Snippet'
import { Taught } from '@/components/Teachers'
import { Button } from '@/components/ui/button'
import { fileUrl } from '@/lib/api'
import { usePlaces, type Place } from '@/lib/places'
import { q } from '@/lib/query'
import { hueOf, tint, useSubjectIndex, type Subject } from '@/lib/subjects'
import { moodleIds, teamsIds } from '@/lib/tasks'
import type { Schemas } from '@/lib/types'
import { cn, useDebounced } from '@/lib/utils'

type Hit = Schemas['search.Hit']

const TAG = /^\w+:\S*$/

/** The word that narrows the search to a subject, as the server takes it. */
const subjectTag = (s: Subject) => `subject:${s.untis[0] ?? s.name}`

/** Puts a subject's tag into the query, or takes it out when it is there. */
function toggled(text: string, s: Subject) {
  const tag = subjectTag(s)
  const rest = text.split(/\s+/).filter((w) => w && !w.startsWith('subject:'))
  return [...rest, ...(text.split(/\s+/).includes(tag) ? [] : [tag])].join(' ')
}

/** Arrows move through the results, Enter opens the picked one. */
function useCursor(count: number, reset: unknown) {
  const [at, setAt] = useState(0)
  useEffect(() => setAt(0), [reset])
  const row = (i: number) => document.querySelector<HTMLElement>(`[data-pick="${i}"]`)
  const keys = (e: KeyboardEvent) => {
    const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0
    if (step) {
      const next = Math.max(0, Math.min(at + step, count - 1))
      setAt(next)
      row(next)?.scrollIntoView({ block: 'nearest' })
    } else if (e.key === 'Enter') row(at)?.click()
    else return
    e.preventDefault()
  }
  return { at: Math.min(at, count - 1), keys }
}

/** Places and one search over the files and assignments of all courses and the books, or of one course. */
export function SearchPage() {
  const { q: term = '', course } = useSearch({ from: '/shell/search' })
  const navigate = useNavigate()
  const [text, setText] = useState(term)
  const typed = useDebounced(text, 250)
  useEffect(() => {
    if (typed !== term) void navigate({ to: '/search', search: { q: typed.trim() ? typed : undefined, course }, replace: true })
  }, [typed, term, course, navigate])
  const scope = useQuery({ ...q.courses(), enabled: !!course }).data?.items.find((c) => c.id === course)

  const found = useInfiniteQuery(q.search(term, course))
  const pages = found.data?.pages ?? []
  const hits = pages.flatMap((p) => p.hits)
  const subjects = useSubjectIndex()
  const places = usePlaces(course ? '' : text.split(/\s+/).filter((w) => !TAG.test(w)).join(' '))
  const cursor = useCursor(places.length + hits.length, text)
  const picked = (i: number) => ({ 'data-pick': i, 'data-active': cursor.at === i })
  const subjectOf = (h: Hit) =>
    subjects.list.find((s) => s.id === h.subject?.id) ?? (h.kind === 'book' ? subjects.book(h.id) : h.course ? subjects.course(h.course) : undefined)

  return (
    <div className="tm-scroll mx-auto flex h-full max-w-3xl flex-col overflow-y-auto p-3 md:p-6">
      <SearchField
        size="lg"
        autoFocus
        value={text}
        onChange={setText}
        placeholder={course ? 'Search this course' : 'Search or go to'}
        onKeyDown={cursor.keys}
      />
      {!course && (
        <div className="tm-scroll mt-2 flex shrink-0 gap-1 overflow-x-auto pb-1">
          {subjects.list.map((s) => {
            const on = text.split(/\s+/).includes(subjectTag(s))
            return (
              <button
                key={s.id}
                type="button"
                onClick={() => setText(toggled(text, s))}
                aria-pressed={on}
                style={tint(hueOf(s))}
                className={cn(
                  'shrink-0 rounded-full px-2.5 py-0.5 text-xs font-medium text-(--subject-line) hover:bg-(--subject-bg)',
                  on && 'bg-(--subject-bg) text-(--subject-text)',
                )}
              >
                {s.name}
              </button>
            )
          })}
        </div>
      )}
      {course && (
        <Link
          to="/search"
          search={{ q: term || undefined }}
          replace
          className="mt-2 flex w-fit max-w-full items-center gap-1.5 rounded-full bg-secondary py-1 pr-2 pl-3 text-sm hover:bg-secondary/70"
          aria-label="Search everything"
        >
          <span className="truncate">{scope?.name ?? 'One course'}</span>
          <X className="size-3.5 shrink-0" />
        </Link>
      )}
      {places.length > 0 && (
        <ul className="mt-3 flex flex-col border-b pb-2">
          {places.map((p, i) => (
            <li key={p.key}>
              <PlaceRow place={p} {...picked(i)} />
            </li>
          ))}
        </ul>
      )}
      {found.error ? (
        <ErrorView error={found.error} retry={() => void found.refetch()} />
      ) : term.trim().length < 2 ? null : found.isPending ? (
        <Loader2 className="mx-auto mt-10 animate-spin text-muted-foreground" />
      ) : hits.length === 0 ? (
        places.length === 0 && <Empty>Nothing found</Empty>
      ) : (
        <ul className="mt-4 flex flex-col gap-1">
          {hits.map((h, i) => (
            <li key={`${h.kind}:${h.id}:${h.page ?? ''}`}>
              <HitRow hit={h} term={term} subject={subjectOf(h)} {...picked(places.length + i)} />
            </li>
          ))}
        </ul>
      )}
      {found.hasNextPage && (
        <Button variant="secondary" className="mt-3 self-center" disabled={found.isFetchingNextPage} onClick={() => void found.fetchNextPage()}>
          More
        </Button>
      )}
    </div>
  )
}

type Picked = { 'data-pick': number; 'data-active': boolean }

const ROW = 'flex gap-3 rounded-lg px-3 py-2.5 outline-none hover:bg-accent/50 focus-visible:ring-2 focus-visible:ring-ring data-[active=true]:bg-accent'

function PlaceRow({ place, ...pick }: { place: Place } & Picked) {
  return (
    <Link {...place.link} {...pick} className={cn(ROW, 'items-baseline py-2')}>
      <span className="min-w-0 flex-1 truncate">
        <span className={cn('font-medium', place.subject && 'text-(--subject-line)')} style={place.subject && tint(hueOf(place.subject))}>
          {place.title}
        </span>
        {place.sub && <span className="ml-2 text-sm text-muted-foreground">{place.sub}</span>}
      </span>
      <span className="flex shrink-0 items-baseline gap-2">
        <Taught subjects={place.subjects} />
        <span className="text-xs text-muted-foreground">{place.kind}</span>
      </span>
    </Link>
  )
}

function HitRow({ hit, term, subject, ...pick }: { hit: Hit; term: string; subject?: Subject } & Picked) {
  const book = hit.kind === 'book'
  const Icon = book ? BookOpen : hit.kind === 'task' ? ClipboardList : FileText
  const body = (
    <>
      <Icon className="mt-0.5 size-5 shrink-0 text-muted-foreground" strokeWidth={1.75} />
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{hit.title}</span>
        <span className="flex gap-2 text-xs text-muted-foreground">
          {subject && <Taught subjects={[subject]} />}
          <span className="truncate">{book ? `Page ${hit.at}` : [hit.place !== subject?.name && hit.place, hit.at, hit.author].filter(Boolean).join(' · ')}</span>
        </span>
        {hit.snippet && (
          <span className="mt-1 line-clamp-2 block text-sm text-muted-foreground">
            <Snippet text={hit.snippet} />
          </span>
        )}
      </span>
    </>
  )
  const cls = cn(ROW, hit.hidden && 'opacity-50')
  if (hit.kind === 'task') {
    if (hit.id.startsWith('moodle:')) {
      const { courseId, cmid } = moodleIds(hit)
      return (
        <Link to="/moodle/$courseId" params={{ courseId }} search={{ a: cmid }} className={cls} {...pick}>
          {body}
        </Link>
      )
    }
    return (
      <Link to="/assignments/$classId/$id" params={teamsIds(hit)} className={cls} {...pick}>
        {body}
      </Link>
    )
  }
  return book ? (
    <Link to="/books/$bookId" params={{ bookId: hit.id }} search={{ p: hit.page ?? undefined, q: term }} className={cls} {...pick}>
      {body}
    </Link>
  ) : (
    <a href={fileUrl(hit.id) + (hit.page ? `#page=${hit.page}` : '')} target="_blank" rel="noopener noreferrer" className={cls} {...pick}>
      {body}
    </a>
  )
}
