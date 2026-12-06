import { useEffect, useRef, useState } from 'react'
import { closestCenter, DndContext, MouseSensor, useSensor, useSensors, type DragEndEvent } from '@dnd-kit/core'
import { SortableContext, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable'
import { Link, Outlet, useRouterState } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { CalendarClock, CalendarX, ClipboardList, GraduationCap, Keyboard, Layers, Loader2, Mail, MessageSquare, RefreshCw, Search, Settings } from 'lucide-react'
import { blockClick } from '@/components/PrefList'
import { navKey, useGlobalShortcuts } from '@/components/Shortcuts'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { Kbd, useShortcutKeys } from '@/lib/shortcuts'
import { q, reload } from '@/lib/query'
import { useCacheEvents } from '@/lib/cacheEvents'
import { indexing, useSearchStatusEvents } from '@/lib/searchStatus'
import type { Chat } from '@/lib/types'
import { cn } from '@/lib/utils'

const nav = [
  { to: '/search', label: 'Search', icon: Search },
  { to: '/timetable', label: 'Timetable', icon: CalendarClock },
  { to: '/subjects', label: 'Subjects', icon: Layers },
  { to: '/chats', label: 'Chats', icon: MessageSquare },
  { to: '/mail', label: 'Mail', icon: Mail },
  { to: '/courses', label: 'Courses', icon: GraduationCap },
  { to: '/assignments', label: 'Assignments', icon: ClipboardList },
  { to: '/absences', label: 'Absences', icon: CalendarX },
  { to: '/settings', label: 'Settings', icon: Settings },
] as const

type NavItem = (typeof nav)[number]

const ORDER = 'nav:order'

/** The pages in the order dragged into in this browser, so a phone keeps its own; Settings stays last. */
function useNav() {
  const [order, setOrder] = useState<string[]>(() => {
    try {
      return JSON.parse(localStorage.getItem(ORDER) ?? '[]')
    } catch {
      return []
    }
  })
  const pages: NavItem[] = nav.slice(0, -1)
  // pages not dragged yet keep their place after the dragged ones
  const rank = (to: string) => (order.includes(to) ? order.indexOf(to) : order.length + pages.findIndex((p) => p.to === to))
  const items = [...pages.sort((a, b) => rank(a.to) - rank(b.to)), nav[nav.length - 1]]
  const save = (ids: string[]) => {
    localStorage.setItem(ORDER, JSON.stringify(ids))
    setOrder(ids)
  }
  return { items, save }
}

function Draggable({ id, children }: { id: string; children: React.ReactNode }) {
  const { setNodeRef, listeners, transform, transition, isDragging } = useSortable({ id })
  return (
    <div
      ref={setNodeRef}
      {...listeners}
      // a link would start the browser's own drag
      onDragStart={(e) => e.preventDefault()}
      style={{ transform: transform ? `translate3d(0, ${transform.y}px, 0)` : undefined, transition }}
      className={cn('w-full', isDragging && 'relative z-10 bg-sidebar')}
    >
      {children}
    </div>
  )
}

/** Courses also covers the books and the channel and Moodle pages, which open from a course. */
const covers = (to: string, path: string) =>
  path === to || path.startsWith(`${to}/`) || (to === '/courses' && /^\/(teams|moodle|books)(\/|$)/.test(path))

function RailLink({ item, keys, badge, active, busy }: { item: NavItem; keys: string; badge: number; active: boolean; busy: boolean }) {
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
      <TooltipContent side="right" className="flex items-center gap-2">
        {item.label} <Kbd keys={keys} />
      </TooltipContent>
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
  useShortcutKeys()
  const [reloading, setReloading] = useState(false)
  const { items, save } = useNav()
  const { help, toggle } = useGlobalShortcuts(items)
  const sensors = useSensors(useSensor(MouseSensor, { activationConstraint: { distance: 6 } }))
  const unblock = useRef<() => void>(undefined)
  const pages = items.slice(0, -1)
  const settings = items[items.length - 1]
  const drop = ({ active, over }: DragEndEvent) => {
    unblock.current?.()
    if (!over || active.id === over.id) return
    const ids = pages.map((p) => p.to as string).filter((to) => to !== active.id)
    ids.splice(pages.findIndex((p) => p.to === over.id), 0, String(active.id))
    save(ids)
  }
  useSearchStatusEvents()
  useCacheEvents()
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
        <DndContext
          sensors={sensors}
          collisionDetection={closestCenter}
          onDragStart={() => (unblock.current = blockClick())}
          onDragEnd={drop}
          onDragCancel={() => unblock.current?.()}
        >
          <SortableContext items={pages.map((p) => p.to)} strategy={verticalListSortingStrategy}>
            {pages.map((item, i) => (
              <Draggable key={item.to} id={item.to}>
                <RailLink item={item} keys={navKey(i)} badge={badge(item.to)} active={covers(item.to, path)} busy={busy(item.to)} />
              </Draggable>
            ))}
          </SortableContext>
        </DndContext>
        <div className="flex-1" />
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              onClick={() => {
                setReloading(true)
                void reload().finally(() => setReloading(false))
              }}
              aria-label="Reload from school"
              className="flex h-11 w-full items-center justify-center text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
            >
              <RefreshCw className={cn('size-[22px]', reloading && 'animate-spin')} strokeWidth={1.75} />
            </button>
          </TooltipTrigger>
          <TooltipContent side="right" className="flex items-center gap-2">
            Reload from school <Kbd keys="g r" />
          </TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              onClick={toggle}
              aria-label="Keyboard shortcuts"
              className="flex h-11 w-full items-center justify-center text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
            >
              <Keyboard className="size-[22px]" strokeWidth={1.75} />
            </button>
          </TooltipTrigger>
          <TooltipContent side="right" className="flex items-center gap-2">
            Keyboard shortcuts <Kbd keys="?" />
          </TooltipContent>
        </Tooltip>
        <RailLink item={settings} keys={navKey(items.length - 1)} badge={0} active={covers(settings.to, path)} busy={false} />
      </nav>
      <main className="min-h-0 min-w-0 flex-1">
        <Outlet />
      </main>
      {help}
      <nav
        className={cn(
          'flex shrink-0 border-t border-sidebar-border bg-sidebar pb-[env(safe-area-inset-bottom)] md:hidden',
          detail && 'hidden',
        )}
      >
        {items.map(({ to, label, icon: Icon }) => (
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
