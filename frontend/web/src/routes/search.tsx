import { useEffect, useState } from 'react'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { BookOpen, ClipboardList, FileText, Loader2, Search, X } from 'lucide-react'
import { ErrorView } from '@/components/ErrorView'
import { Snippet } from '@/components/Snippet'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { fileUrl } from '@/lib/api'
import { q } from '@/lib/query'
import { moodleIds, teamsIds } from '@/lib/tasks'
import type { Schemas } from '@/lib/types'
import { cn, useDebounced } from '@/lib/utils'

type Hit = Schemas['search.Hit']

/** One search over the files and assignments of all courses and the books, or of one course. */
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

  return (
    <div className="tm-scroll mx-auto flex h-full max-w-3xl flex-col overflow-y-auto p-3 md:p-6">
      <div className="relative">
        <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input
          autoFocus
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder={course ? 'Search this course' : 'Search course files, assignments and books'}
          className="h-11 pl-9 text-base"
        />
      </div>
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
      <IndexStatus />
      {found.error ? (
        <ErrorView error={found.error} retry={() => void found.refetch()} />
      ) : term.trim().length < 2 ? (
        <p className="mt-6 text-sm text-muted-foreground">Finds files and assignments of your Teams classes and Moodle courses by name and text, and pages of your books.</p>
      ) : found.isPending ? (
        <Loader2 className="mx-auto mt-10 animate-spin text-muted-foreground" />
      ) : hits.length === 0 ? (
        <p className="mt-6 text-sm text-muted-foreground">Nothing found.</p>
      ) : (
        <ul className="mt-4 flex flex-col gap-1">
          {hits.map((h) => (
            <li key={`${h.kind}:${h.id}:${h.page ?? ''}`}>
              <HitRow hit={h} term={term} />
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

/** How many course files the search can read, and how far a running sync is. */
function IndexStatus() {
  const { data: s } = useQuery(q.searchStatus())
  if (!s) return null
  const readable = s.read + s.empty + s.waiting
  return (
    <p className="mt-3 flex items-center gap-2 text-sm text-muted-foreground">
      {s.syncing && <Loader2 className="size-4 shrink-0 animate-spin" />}
      {s.syncing
        ? `Reading course files: ${s.read + s.empty} of ${readable}, more hits may follow`
        : `${s.read} files searchable by text, ${s.names + s.empty} by name only${s.waiting ? `, ${s.waiting} wait for the next sync` : ''}`}
    </p>
  )
}

function HitRow({ hit, term }: { hit: Hit; term: string }) {
  const book = hit.kind === 'book'
  const Icon = book ? BookOpen : hit.kind === 'task' ? ClipboardList : FileText
  const body = (
    <>
      <Icon className="mt-0.5 size-5 shrink-0 text-muted-foreground" strokeWidth={1.75} />
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{hit.title}</span>
        <span className="block truncate text-xs text-muted-foreground">{book ? `Page ${hit.at}` : [hit.place, hit.at].filter(Boolean).join(' · ')}</span>
        {hit.snippet && (
          <span className="mt-1 line-clamp-2 block text-sm text-muted-foreground">
            <Snippet text={hit.snippet} />
          </span>
        )}
      </span>
    </>
  )
  const cls = cn('flex gap-3 rounded-lg px-3 py-2.5 outline-none hover:bg-white/5 focus-visible:ring-2 focus-visible:ring-ring', hit.hidden && 'opacity-50')
  if (hit.kind === 'task') {
    if (hit.id.startsWith('moodle:')) {
      const { courseId, cmid } = moodleIds(hit)
      return (
        <Link to="/moodle/$courseId" params={{ courseId }} search={{ a: cmid }} className={cls}>
          {body}
        </Link>
      )
    }
    return (
      <Link to="/assignments/$classId/$id" params={teamsIds(hit)} className={cls}>
        {body}
      </Link>
    )
  }
  return book ? (
    <Link to="/books/$bookId" params={{ bookId: hit.id }} search={{ p: hit.page ?? undefined, q: term }} className={cls}>
      {body}
    </Link>
  ) : (
    <a href={fileUrl(hit.id) + (hit.page ? `#page=${hit.page}` : '')} target="_blank" rel="noopener noreferrer" className={cls}>
      {body}
    </a>
  )
}
