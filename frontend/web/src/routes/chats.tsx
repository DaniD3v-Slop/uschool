import { useEffect, useMemo, useState } from 'react'
import { Link, Outlet, useNavigate, useRouterState } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { Loader2, MessageSquare, Search } from 'lucide-react'
import { toast } from 'sonner'
import { Avatar } from '@/components/Avatar'
import { ErrorView } from '@/components/ErrorView'
import { HiddenGroup, move, NameInput, RowMenu, setPref } from '@/components/ItemMenu'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { api, errorText } from '@/lib/api'
import { shortTime } from '@/lib/format'
import { q, queryClient } from '@/lib/query'
import type { Chat, Person } from '@/lib/types'
import { cn } from '@/lib/utils'

const FILTERS = [
  { key: 'all', label: 'All' },
  { key: 'unread', label: 'Unread' },
  { key: 'chat', label: 'Chats' },
  { key: 'meeting', label: 'Meetings' },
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
  const [editing, setEditing] = useState<string | null>(null)

  // channels have their own tab
  const all = useMemo(() => (chats.data ?? []).filter((c) => c.kind !== 'channel'), [chats.data])
  const { shown, hidden } = useMemo(() => {
    const t = term.trim().toLowerCase()
    const found = all.filter(
      (c) =>
        (filter === 'all' || (filter === 'unread' ? c.unread : c.kind === filter)) &&
        (!t || c.title.toLowerCase().includes(t) || c.original.toLowerCase().includes(t)),
    )
    return { shown: found.filter((c) => !c.hidden), hidden: found.filter((c) => c.hidden) }
  }, [all, filter, term])
  const ids = all.map((c) => c.id)
  const shownIds = shown.map((c) => c.id)

  const row = (c: Chat, i?: number) =>
    editing === c.id ? (
      <div key={c.id} className="flex items-center gap-3 px-2 py-2">
        <Avatar name={c.title} kind={c.kind} />
        <NameInput kind="chat" item={{ id: c.id, name: c.title, original: c.original }} onDone={() => setEditing(null)} />
      </div>
    ) : (
      <RowMenu
        key={c.id}
        hidden={c.hidden}
        onRename={() => setEditing(c.id)}
        onHide={() => void setPref('chat', c.id, { hidden: !c.hidden })}
        onUp={i ? () => move('chat', ids, shownIds, c.id, -1) : undefined}
        onDown={i != null && i < shown.length - 1 ? () => move('chat', ids, shownIds, c.id, 1) : undefined}
      >
        <ChatRow c={c} />
      </RowMenu>
    )

  return (
    <aside className={cn('flex min-h-0 flex-col', className)}>
      <div className="flex flex-col gap-2 p-3">
        <div className="relative">
          <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input value={term} onChange={(e) => setTerm(e.target.value)} placeholder="Search" className="h-9 pl-9" />
        </div>
        <div className="tm-scroll flex gap-1.5 overflow-x-auto">
          {FILTERS.map((f) => (
            <button
              key={f.key}
              onClick={() => setFilter(f.key)}
              className={cn(
                'shrink-0 rounded-full px-3 py-1 text-xs font-medium transition-colors',
                filter === f.key ? 'bg-primary text-primary-foreground' : 'bg-secondary text-secondary-foreground hover:bg-accent',
              )}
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
        {shown.map(row)}
        <HiddenGroup count={hidden.length} forceOpen={!!term.trim()}>
          {hidden.map((c) => row(c))}
        </HiddenGroup>
        <People term={term} />
      </div>
    </aside>
  )
}

/** People of the school matching the search: a click opens the chat with them, a new one when there is none. */
function People({ term }: { term: string }) {
  const typed = term.trim()
  const [search, setSearch] = useState(typed)
  useEffect(() => {
    const t = setTimeout(() => setSearch(typed), 250)
    return () => clearTimeout(t)
  }, [typed])
  const people = useQuery({ ...q.people(search), enabled: search.length >= 2, select: (l) => l.filter((p) => p.user) })
  const navigate = useNavigate()
  const [editing, setEditing] = useState<string | null>(null)
  const [opening, setOpening] = useState<string | null>(null)
  if (typed.length < 2) return null

  const open = async (p: Person) => {
    setOpening(p.id)
    try {
      const { id } = await api.openChat([p.id])
      await queryClient.invalidateQueries({ queryKey: ['chats'] })
      await navigate({ to: '/chats/$id', params: { id } })
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setOpening(null)
    }
  }

  const row = (p: Person) =>
    editing === p.id ? (
      <div key={p.id} className="flex items-center gap-3 px-2 py-2">
        <Avatar name={p.name} />
        <NameInput kind="person" item={p} onDone={() => setEditing(null)} />
      </div>
    ) : (
      <RowMenu
        key={p.id}
        hidden={p.hidden}
        onRename={() => setEditing(p.id)}
        onHide={() => void setPref('person', p.id, { hidden: !p.hidden })}
      >
        <PersonRow p={p} busy={opening === p.id} disabled={!!opening} onClick={() => void open(p)} />
      </RowMenu>
    )
  const list = people.data ?? []
  const hidden = list.filter((p) => p.hidden)

  return (
    <section className="mt-3">
      <h3 className="px-2 pb-1 text-xs font-medium tracking-wide text-muted-foreground uppercase">People</h3>
      {people.isError && <ErrorView error={people.error} retry={() => void people.refetch()} />}
      {(people.isPending || search !== typed) && !list.length && <Skeleton className="mx-2 h-10" />}
      {list.filter((p) => !p.hidden).map(row)}
      <HiddenGroup count={hidden.length}>{hidden.map(row)}</HiddenGroup>
      {people.isSuccess && search === typed && !list.length && <p className="px-2 py-2 text-sm text-muted-foreground">Nobody found</p>}
    </section>
  )
}

/** Takes the context menu's props: they go to the button. */
function PersonRow({ p, busy, ...props }: { p: Person; busy: boolean } & React.ComponentProps<'button'>) {
  return (
    <button
      {...props}
      className="flex w-full items-center gap-3 rounded-lg px-2 py-2 text-left transition-colors hover:bg-white/5 disabled:opacity-60"
    >
      <Avatar name={p.name} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-medium">{p.name}</span>
        {p.address && <span className="block truncate text-[13px] text-muted-foreground">{p.address}</span>}
      </span>
      {busy && <Loader2 className="size-4 shrink-0 animate-spin text-muted-foreground" />}
    </button>
  )
}

/** Takes the context menu's props: they go to the link. */
function ChatRow({ c, ...props }: { c: Chat } & React.ComponentProps<'a'>) {
  return (
    <Link
      {...props}
      to="/chats/$id"
      params={{ id: c.id }}
      className="flex items-center gap-3 rounded-lg px-2 py-2 transition-colors hover:bg-white/5"
      activeProps={{ className: 'bg-white/10' }}
    >
      <Avatar name={c.title} kind={c.kind} />
      <span className="min-w-0 flex-1">
        <span className="flex items-baseline gap-2">
          <span className={cn('flex-1 truncate text-sm', c.unread ? 'font-semibold' : 'font-medium')}>{c.title}</span>
          <span className="shrink-0 text-xs text-muted-foreground">{shortTime(c.last?.time)}</span>
        </span>
        <span className="flex items-center gap-2">
          <span className={cn('flex-1 truncate text-[13px]', c.unread ? 'text-foreground' : 'text-muted-foreground')}>
            {c.last && (c.last.mine ? 'You: ' : c.kind !== 'chat' || c.original.includes(',') ? `${c.last.from.split(' ')[0]}: ` : '')}
            {c.last?.text}
          </span>
          {c.unread && <span className="size-2 shrink-0 rounded-full bg-primary" />}
        </span>
      </span>
    </Link>
  )
}
