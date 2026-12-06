import { useEffect, useRef } from 'react'
import { Link, Outlet, useNavigate, useRouterState } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { BookOpen, CalendarClock, CalendarX, ClipboardList, GraduationCap, Loader2, Mail, MessageSquare, Search, Settings } from 'lucide-react'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { q } from '@/lib/query'
import { indexing, useSearchStatusEvents } from '@/lib/searchStatus'
import type { Chat } from '@/lib/types'
import { cn } from '@/lib/utils'

const nav = [
  { to: '/timetable', label: 'Timetable', icon: CalendarClock },
  { to: '/search', label: 'Search', icon: Search },
  { to: '/chats', label: 'Chats', icon: MessageSquare },
  { to: '/courses', label: 'Courses', icon: GraduationCap },
  { to: '/assignments', label: 'Assignments', icon: ClipboardList },
  { to: '/mail', label: 'Mail', icon: Mail },
  { to: '/absences', label: 'Absences', icon: CalendarX },
  { to: '/books', label: 'Books', icon: BookOpen },
  { to: '/settings', label: 'Settings', icon: Settings },
] as const

type NavItem = (typeof nav)[number]

/** Courses also covers the channel and Moodle pages that open next to its list, and the subjects. */
const covers = (to: string, path: string) =>
  path === to || path.startsWith(`${to}/`) || (to === '/courses' && /^\/(teams|moodle|subjects)(\/|$)/.test(path))

function RailLink({ item, badge, active, busy }: { item: NavItem; badge: number; active: boolean; busy: boolean }) {
  const Icon = item.icon
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Link
          to={item.to}
          aria-label={item.label}
          className={cn(
            'relative flex h-11 w-full items-center justify-center text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring',
            active && 'text-foreground',
          )}
        >
          <span className={cn('absolute left-0 h-full w-0.5 bg-primary opacity-0', active && 'opacity-100')} />
          <Icon className="size-[22px]" strokeWidth={1.75} />
          {badge > 0 && <Badge n={badge} />}
          {busy && <Busy />}
        </Link>
      </TooltipTrigger>
      <TooltipContent side="right">{item.label}</TooltipContent>
    </Tooltip>
  )
}

export function AppShell() {
  const chats = useQuery(q.chats())
  const unread = chats.data?.filter((c) => c.unread).length ?? 0
  const mailUnread = useQuery(q.mailUnread()).data?.count ?? 0
  const searchStatus = useQuery(q.searchStatus()).data
  const badge = (to: string) => (to === '/chats' ? unread : to === '/mail' ? mailUnread : 0)
  useNotifications(chats.data)
  useSearchKey()
  useSearchStatusEvents()
  const busy = (to: string) => to === '/search' && indexing(searchStatus)
  useEffect(() => {
    document.title = unread ? `(${unread}) uschool` : 'uschool'
  }, [unread])
  // On phones a detail page covers the whole screen, without the bottom bar
  const path = useRouterState({ select: (s) => s.location.pathname })
  const detail = /^\/(chats|teams|mail|moodle|books|assignments\/[^/]+)\/[^/]+/.test(path)

  return (
    <div className="flex h-full flex-col md:flex-row">
      <nav className="hidden w-14 shrink-0 flex-col items-center gap-1 border-r border-sidebar-border bg-sidebar pb-2 md:flex">
        <img src="/favicon.svg" alt="" className="my-3 size-7" />
        {nav.slice(0, -1).map((item) => (
          <RailLink key={item.to} item={item} badge={badge(item.to)} active={covers(item.to, path)} busy={busy(item.to)} />
        ))}
        <div className="flex-1" />
        <RailLink item={nav[nav.length - 1]} badge={0} active={covers(nav[nav.length - 1].to, path)} busy={false} />
      </nav>
      <main className="min-h-0 min-w-0 flex-1">
        <Outlet />
      </main>
      <nav
        className={cn(
          'flex shrink-0 border-t border-sidebar-border bg-sidebar pb-[env(safe-area-inset-bottom)] md:hidden',
          detail && 'hidden',
        )}
      >
        {nav.map(({ to, label, icon: Icon }) => (
          <Link
            key={to}
            to={to}
            aria-label={label}
            className={cn('relative flex flex-1 justify-center py-3 text-muted-foreground', covers(to, path) && 'text-foreground')}
          >
            {covers(to, path) && <span className="absolute top-0 h-0.5 w-6 bg-primary" />}
            <Icon className="size-[22px]" strokeWidth={1.75} />
            {badge(to) > 0 && <Badge n={badge(to)} />}
            {busy(to) && <Busy />}
          </Link>
        ))}
      </nav>
    </div>
  )
}

/** Ctrl+K or Cmd+K opens the search from anywhere. */
function useSearchKey() {
  const navigate = useNavigate()
  useEffect(() => {
    const open = (e: KeyboardEvent) => {
      if (e.key !== 'k' || !(e.ctrlKey || e.metaKey)) return
      e.preventDefault()
      void navigate({ to: '/search' })
    }
    window.addEventListener('keydown', open)
    return () => window.removeEventListener('keydown', open)
  }, [navigate])
}

/** The search is still reading files or embedding texts. */
function Busy() {
  return <Loader2 aria-label="Indexing" className="absolute right-2 bottom-1.5 size-3 animate-spin text-primary" />
}

function Badge({ n }: { n: number }) {
  return (
    <span className="absolute top-1 right-1.5 min-w-4 rounded-sm bg-primary px-1 text-center font-mono text-[10px] leading-4 font-medium text-primary-foreground">
      {n > 99 ? '99+' : n}
    </span>
  )
}

/** Desktop notification for a new unread message while the tab is in the background. */
function useNotifications(chats: Chat[] | undefined) {
  const seen = useRef<Map<string, string> | null>(null)
  useEffect(() => {
    if (!chats) return
    const prev = seen.current
    seen.current = new Map(chats.map((c) => [c.id, c.last?.time ?? '']))
    if (!prev || typeof Notification === 'undefined' || Notification.permission !== 'granted') return
    if (document.visibilityState === 'visible') return
    for (const c of chats) {
      if (!c.unread || !c.last || c.last.mine || prev.get(c.id) === c.last.time) continue
      const n = new Notification(c.name, { body: `${c.kind === 'chat' ? '' : c.last.from + ': '}${c.last.text}`, tag: c.id })
      n.onclick = () => {
        window.focus()
        location.assign(`/chats/${encodeURIComponent(c.id)}`)
      }
    }
  }, [chats])
}
