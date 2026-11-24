import { useEffect, useMemo, useState } from 'react'
import { Link, Outlet, useNavigate, useRouterState } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { ChevronRight, Hash, Search, Users } from 'lucide-react'
import { Avatar } from '@/components/Avatar'
import { ErrorView } from '@/components/ErrorView'
import { HiddenGroup, move, NameInput, RowMenu, setPref } from '@/components/ItemMenu'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { q } from '@/lib/query'
import type { Channel, Team } from '@/lib/types'
import { cn, mainChannel } from '@/lib/utils'

const activeChannel = (path: string) => {
  const m = path.match(/^\/teams\/([^/]+)/)
  return m ? decodeURIComponent(m[1]) : null
}

export function TeamsLayout() {
  const active = useRouterState({ select: (s) => activeChannel(s.location.pathname) })
  return (
    <div className="flex h-full">
      <TeamList active={active} className={cn('w-full md:w-80 md:border-r', active && 'hidden md:flex')} />
      <section className={cn('min-w-0 flex-1', !active && 'hidden md:block')}>
        <Outlet />
      </section>
    </div>
  )
}

export function NoChannel() {
  return (
    <div className="flex h-full items-center justify-center text-muted-foreground">
      <Users className="size-10 opacity-30" />
    </div>
  )
}

/** Search finds a team or channel by its own name and by Microsoft's. */
const match = (x: Channel, t: string) => x.name.toLowerCase().includes(t) || x.original.toLowerCase().includes(t)

function TeamList({ active, className }: { active: string | null; className?: string }) {
  const teams = useQuery(q.teams())
  const chats = useQuery(q.chats())
  const [open, setOpen] = useState<Set<string>>(new Set())
  const [editing, setEditing] = useState<string | null>(null)
  const [term, setTerm] = useState('')
  const navigate = useNavigate()
  const done = () => setEditing(null)

  // channels with unread messages (only those with activity show up in the chat service list)
  const unread = useMemo(
    () => new Set(chats.data?.filter((c) => c.kind === 'channel' && c.unread).map((c) => c.id)),
    [chats.data],
  )

  // the team of the open channel starts expanded
  useEffect(() => {
    const team = active && teams.data?.find((t) => t.channels.some((c) => c.id === active))
    if (team) setOpen((s) => (s.has(team.id) ? s : new Set(s).add(team.id)))
  }, [active, teams.data])

  const { shown, hidden } = useMemo(() => {
    const t = term.trim().toLowerCase()
    const all = teams.data ?? []
    const shown = all
      .filter((team) => !team.hidden)
      .map((team) => {
        const channels = team.channels.filter((c) => !c.hidden)
        return { ...team, channels: !t || match(team, t) ? channels : channels.filter((c) => match(c, t)) }
      })
      .filter((team) => !t || match(team, t) || team.channels.length)
    // hidden teams, and hidden channels of the teams that still show
    const hidden = all
      .flatMap((team): { team: Team; channel?: Channel }[] => (team.hidden ? [{ team }] : team.channels.filter((c) => c.hidden).map((channel) => ({ team, channel }))))
      .filter((r) => !t || match(r.team, t) || (r.channel && match(r.channel, t)))
    return { shown, hidden }
  }, [teams.data, term])

  const moveTeam = (id: string, by: -1 | 1) =>
    move(
      'team',
      (teams.data ?? []).map((t) => t.id),
      shown.map((t) => t.id),
      id,
      by,
    )

  const channelRow = 'ml-6 flex items-center gap-2 rounded-lg px-3 py-1.5 text-sm transition-colors hover:bg-white/5'

  return (
    <aside className={cn('flex min-h-0 flex-col', className)}>
      <div className="p-3">
        <div className="relative">
          <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input value={term} onChange={(e) => setTerm(e.target.value)} placeholder="Search" className="h-9 pl-9" />
        </div>
      </div>
      <div className="tm-scroll min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
        {teams.isError && <ErrorView error={teams.error} retry={() => void teams.refetch()} />}
        {teams.isPending &&
          Array.from({ length: 8 }, (_, i) => (
            <div key={i} className="flex items-center gap-3 px-2 py-2">
              <Skeleton className="size-8 rounded-lg" />
              <Skeleton className="h-3.5 flex-1" />
            </div>
          ))}
        {shown.map((t, ti) => {
          const all = teams.data?.find((x) => x.id === t.id)?.channels.map((c) => c.id) ?? []
          const shownIds = t.channels.map((c) => c.id)
          const isOpen = !!term.trim() || open.has(t.id)
          const hasUnread = t.channels.some((c) => unread.has(c.id))
          return (
            <Collapsible
              key={t.id}
              open={isOpen}
              onOpenChange={(o) => {
                setOpen((s) => {
                  const n = new Set(s)
                  if (o) n.add(t.id)
                  else n.delete(t.id)
                  return n
                })
                // opening a team shows its main channel (with the class assignments next to it)
                const main = mainChannel(t.channels)
                if (o && main && !t.channels.some((c) => c.id === active)) void navigate({ to: '/teams/$id', params: { id: main.id } })
              }}
            >
              {editing === t.id ? (
                <div className="flex items-center gap-3 px-2 py-2">
                  <Avatar name={t.name} className="size-8 rounded-lg text-xs" />
                  <NameInput kind="team" item={t} onDone={done} />
                </div>
              ) : (
                <RowMenu
                  hidden={false}
                  onRename={() => setEditing(t.id)}
                  onHide={() => void setPref('team', t.id, { hidden: true })}
                  onUp={ti > 0 ? () => moveTeam(t.id, -1) : undefined}
                  onDown={ti < shown.length - 1 ? () => moveTeam(t.id, 1) : undefined}
                >
                  <CollapsibleTrigger className="flex w-full items-center gap-3 rounded-lg px-2 py-2 text-left transition-colors hover:bg-white/5">
                    <Avatar name={t.name} className="size-8 rounded-lg text-xs" />
                    <span className={cn('flex-1 truncate text-sm', hasUnread && !isOpen ? 'font-semibold' : 'font-medium')}>{t.name}</span>
                    {hasUnread && !isOpen && <span className="size-2 shrink-0 rounded-full bg-primary" />}
                    <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', isOpen && 'rotate-90')} />
                  </CollapsibleTrigger>
                </RowMenu>
              )}
              <CollapsibleContent>
                {t.channels.map((c, ci) =>
                  editing === c.id ? (
                    <div key={c.id} className="ml-6 flex items-center gap-2 px-3 py-1 text-muted-foreground">
                      <Hash className="size-4 shrink-0" />
                      <NameInput kind="channel" item={c} onDone={done} />
                    </div>
                  ) : (
                    <RowMenu
                      key={c.id}
                      hidden={false}
                      onRename={() => setEditing(c.id)}
                      onHide={() => void setPref('channel', c.id, { hidden: true })}
                      onUp={ci > 0 ? () => move('channel', all, shownIds, c.id, -1) : undefined}
                      onDown={ci < shownIds.length - 1 ? () => move('channel', all, shownIds, c.id, 1) : undefined}
                    >
                      <Link
                        to="/teams/$id"
                        params={{ id: c.id }}
                        className={cn(channelRow, unread.has(c.id) ? 'font-semibold text-foreground' : 'text-muted-foreground hover:text-foreground')}
                        activeProps={{ className: 'bg-white/10 !text-foreground' }}
                      >
                        <Hash className="size-4 shrink-0" />
                        <span className="flex-1 truncate">{c.name}</span>
                        {unread.has(c.id) && <span className="size-2 shrink-0 rounded-full bg-primary" />}
                      </Link>
                    </RowMenu>
                  ),
                )}
              </CollapsibleContent>
            </Collapsible>
          )
        })}
        <HiddenGroup count={hidden.length} forceOpen={!!term.trim()}>
              {hidden.map(({ team, channel }) => {
                const item = channel ?? team
                const kind = channel ? 'channel' : 'team'
                const target = channel ?? mainChannel(team.channels)
                const icon = channel ? <Hash className="size-4 shrink-0" /> : <Users className="size-4 shrink-0" />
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
                      {channel && <span className="ml-2 text-xs opacity-60">{team.name}</span>}
                    </span>
                  </>
                )
                const row = cn(channelRow, 'text-muted-foreground hover:text-foreground')
                return (
                  <RowMenu key={item.id} hidden onRename={() => setEditing(item.id)} onHide={() => void setPref(kind, item.id, { hidden: false })}>
                    {target ? (
                      <Link to="/teams/$id" params={{ id: target.id }} className={row} activeProps={{ className: 'bg-white/10 !text-foreground' }}>
                        {label}
                      </Link>
                    ) : (
                      <div className={row}>{label}</div>
                    )}
                  </RowMenu>
                )
              })}
        </HiddenGroup>
      </div>
    </aside>
  )
}
