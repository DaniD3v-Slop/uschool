import { useEffect, useMemo, useState } from 'react'
import { Outlet, useNavigate, useRouterState } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { Loader2, MessageSquare } from 'lucide-react'
import { toast } from 'sonner'
import { Avatar } from '@/components/Avatar'
import { RowsSkeleton } from '@/components/Skeletons'
import { SearchField } from '@/components/SearchField'
import { ErrorView } from '@/components/ErrorView'
import { PrefList, Row } from '@/components/PrefList'
import { Skeleton } from '@/components/ui/skeleton'
import { Taught } from '@/components/Teachers'
import { api, errorText } from '@/lib/api'
import { shortTime } from '@/lib/format'
import { q, queryClient } from '@/lib/query'
import type { Subject } from '@/lib/subjects'
import { useTeachers } from '@/lib/teachers'
import type { Chat } from '@/lib/types'
import { cn, tabClass } from '@/lib/utils'

const FILTERS = [
  { key: 'all', label: 'All' },
  { key: 'unread', label: 'Unread' },
  { key: 'chat', label: 'Chats' },
] as const

type Filter = (typeof FILTERS)[number]['key']

export function ChatsLayout() {
  const open = useRouterState({ select: (s) => s.location.pathname !== '/chats' && s.location.pathname !== '/chats/' })
  return (
    <div className="flex h-full">
      <ChatList className={cn('w-full md:w-80 md:border-r', open && 'hidden md:flex')} />
      <section className={cn('min-w-0 flex-1', !open && 'hidden md:block')}>
        <Outlet />
      </section>
    </div>
  )
}

export function NoChat() {
  return (
    <div className="flex h-full items-center justify-center text-muted-foreground">
      <MessageSquare className="size-10 opacity-30" />
    </div>
  )
}

function ChatList({ className }: { className?: string }) {
  const chats = useQuery(q.chats())
  const [filter, setFilter] = useState<Filter>('all')
  const [term, setTerm] = useState('')
  const teachers = useTeachers()

  // channels have their own tab
  const all = useMemo(() => (chats.data ?? []).filter((c) => c.kind !== 'channel'), [chats.data])
  const found = useMemo(() => {
    const t = term.trim().toLowerCase()
    return all.filter(
      (c) =>
        (filter === 'all' || (filter === 'unread' ? c.unread : c.kind === filter)) &&
        (!t || c.name.toLowerCase().includes(t) || c.original.toLowerCase().includes(t)),
    )
  }, [all, filter, term])

  return (
    <aside className={cn('flex min-h-0 flex-col', className)}>
      <div className="flex flex-col gap-2 p-3">
        <SearchField value={term} onChange={setTerm} />
        <div className="tm-scroll flex gap-4 overflow-x-auto px-1">
          {FILTERS.map((f) => (
            <button
              key={f.key}
              onClick={() => setFilter(f.key)}
              className={tabClass(filter === f.key)}
            >
              {f.label}
            </button>
          ))}
        </div>
      </div>
      <div className="tm-scroll min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
        {chats.isError && <ErrorView error={chats.error} retry={() => void chats.refetch()} />}
        {chats.isPending &&
          Array.from({ length: 8 }, (_, i) => (
            <div key={i} className="flex items-center gap-3 px-2 py-2">
              <Skeleton className="size-10 rounded-full" />
              <div className="flex-1">
                <Skeleton className="h-3.5 w-1/2" />
                <Skeleton className="mt-2 h-3 w-3/4" />
              </div>
            </div>
          ))}
        <PrefList
          kind="chat"
          items={found}
          order={all.map((c) => c.id)}
          openHidden={!!term.trim()}
          lead={(c) => <Avatar name={c.name} kind={c.kind} />}
          row={(c, lead) => <ChatRow c={c} lead={lead} subjects={teachers.ofChat(c)} />}
        />
        <People term={term} chats={all} />
      </div>
    </aside>
  )
}

/** Opens the one-to-one chat with a school account, starting it when there is none yet. */
export function useOpenChat() {
  const navigate = useNavigate()
  const [opening, setOpening] = useState<string | null>(null)
  const open = async (person: string) => {
    setOpening(person)
    try {
      const { id } = await api.openChat([person])
      await queryClient.invalidateQueries({ queryKey: ['chats'] })
      await navigate({ to: '/chats/$id', params: { id } })
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setOpening(null)
    }
  }
  return { open, opening }
}

/** Characters and pause before the school's people are searched: shorter, it finds half the school. */
const PEOPLE_FROM = 3
const PEOPLE_PAUSE = 600
/** People shown before "More people". */
const PEOPLE_FIRST = 5

/** People of the school matching the search, once the search is long enough and typing paused: a click opens a new
 * chat with them. Who already has a chat with the own one, named after them, is left out, since that chat is in the
 * list above. */
function People({ term, chats }: { term: string; chats: Chat[] }) {
  const typed = term.trim()
  const [search, setSearch] = useState('')
  const [all, setAll] = useState(false)
  useEffect(() => {
    const t = setTimeout(() => setSearch(typed), PEOPLE_PAUSE)
    setAll(false)
    return () => clearTimeout(t)
  }, [typed])
  const people = useQuery({ ...q.people(search), enabled: search.length >= PEOPLE_FROM, select: (l) => l.filter((p) => p.user) })
  const { open, opening } = useOpenChat()
  if (typed.length < PEOPLE_FROM || search !== typed) return null

  const named = new Set(chats.filter((c) => c.kind === 'chat').map((c) => c.original.toLowerCase()))
  const found = (people.data ?? []).filter((p) => !named.has(p.name.toLowerCase()))
  if (found.length === 0 && (people.data?.length ?? 0) > 0) return null
  const list = all ? found : found.slice(0, PEOPLE_FIRST)

  return (
    <section className="mt-3">
      <h3 className="px-2 pb-1 text-sm font-semibold text-muted-foreground">People</h3>
      {people.isError && <ErrorView error={people.error} retry={() => void people.refetch()} />}
      {people.isPending && <RowsSkeleton count={2} lead="avatar" />}
      <PrefList
        kind="person"
        items={list}
        lead={(p) => <Avatar name={p.name} />}
        row={(p, lead) => (
          <Row
            lead={lead}
            name={p.name}
            sub={p.address}
            end={opening === p.id && <Loader2 className="size-4 shrink-0 animate-spin text-muted-foreground" />}
            disabled={!!opening}
            onClick={() => void open(p.id)}
          />
        )}
      />
      {found.length > list.length && (
        <button className="px-2 py-1.5 text-sm text-muted-foreground hover:text-foreground" onClick={() => setAll(true)}>
          {found.length - list.length} more people
        </button>
      )}
      {people.isSuccess && !list.length && <p className="px-2 py-2 text-sm text-muted-foreground">Nobody found</p>}
    </section>
  )
}

/** Takes the context menu's props: they go to the link. */
function ChatRow({ c, lead, subjects, ...props }: { c: Chat; lead: React.ReactNode; subjects: Subject[] } & React.HTMLAttributes<HTMLElement>) {
  const from = c.last && (c.last.mine ? 'You: ' : c.last.from && (c.kind !== 'chat' || c.original.includes(',')) ? `${c.last.from.split(' ')[0]}: ` : '')
  return (
    <Row
      {...props}
      link={{ to: '/chats/$id', params: { id: c.id } }}
      lead={lead}
      name={c.name}
      meta={
        <>
          <Taught subjects={subjects} /> {shortTime(c.last?.time)}
        </>
      }
      sub={c.last && `${from}${c.last.text}`}
      unread={c.unread}
    />
  )
}
