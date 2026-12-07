import { useEffect, useRef, useState } from 'react'
import { closestCenter, DndContext, MouseSensor, useSensor, useSensors, type DragEndEvent } from '@dnd-kit/core'
import { arrayMove, SortableContext, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable'
import { Link, Outlet, useRouterState } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { CalendarClock, CalendarX, ClipboardList, GraduationCap, Keyboard, Layers, Loader2, Mail, MessageSquare, RefreshCw, Search, Settings } from 'lucide-react'
import { blockClick } from '@/components/PrefList'
import { navKey, useGlobalShortcuts } from '@/components/Shortcuts'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { Kbd, useShortcutKeys } from '@/lib/shortcuts'
import { q, reload } from '@/lib/query'
import { indexing } from '@/lib/searchStatus'
import { useServerEvents } from '@/lib/serverEvents'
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
const RELOAD = 'reload'
const SHORTCUTS = 'shortcuts'
/** The empty space that pushes what follows it to the bottom of the rail. */
const GAP = 'gap'
const rail = [...nav.slice(0, -1).map((p) => p.to as string), GAP, RELOAD, SHORTCUTS, '/settings']

/** The rail in the order dragged into in this browser, so a phone keeps its own pages' order. */
function useNav() {
  const [order, setOrder] = useState<string[]>(() => {
    try {
      return JSON.parse(localStorage.getItem(ORDER) ?? '[]')
    } catch {
      return []
    }
  })
  // entries not dragged yet keep their place after the dragged ones
  const rank = (id: string) => (order.includes(id) ? order.indexOf(id) : order.length + rail.indexOf(id))
  const ids = [...rail].sort((a, b) => rank(a) - rank(b))
  const items = ids.flatMap((id) => nav.filter((p) => p.to === id))
  const save = (ids: string[]) => {
    localStorage.setItem(ORDER, JSON.stringify(ids))
    setOrder(ids)
  }
  return { ids, items, save }
}

const WIDE = 'nav:wide'
const NARROW_PX = 56
const WIDE_PX = 184

/** The rail shows icons only or icons with labels; dragging its edge snaps to the nearer one, kept in this browser. */
function useWide() {
  const [wide, setWide] = useState(() => localStorage.getItem(WIDE) === '1')
  const snap = (w: boolean) => {
    localStorage.setItem(WIDE, w ? '1' : '0')
    setWide(w)
  }
  return [wide, snap] as const
}

/** The gap itself can't be picked up, only dropped beside. */
function Draggable({ id, children }: { id: string; children?: React.ReactNode }) {
  const gap = id === GAP
  const { setNodeRef, listeners, transform, transition, isDragging } = useSortable({ id, disabled: { draggable: gap, droppable: false } })
  return (
    <div
      ref={setNodeRef}
      {...listeners}
      // a link would start the browser's own drag
      onDragStart={(e) => e.preventDefault()}
      style={{ transform: transform ? `translate3d(0, ${transform.y}px, 0)` : undefined, transition }}
      className={cn(gap ? 'min-h-6 flex-1' : 'w-full', isDragging && 'relative z-10 bg-sidebar')}
    >
      {children}
    </div>
  )
}

/** Courses also covers the books and the channel and Moodle pages, which open from a course. */
const covers = (to: string, path: string) =>
  path === to || path.startsWith(`${to}/`) || (to === '/courses' && /^\/(teams|moodle|books)(\/|$)/.test(path))

// the icon keeps its place while the rail widens, so it doesn't jump
const row =
  'relative flex h-11 w-full items-center gap-3 overflow-hidden px-[17px] text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring'

/** The label beside an icon: it fades in after the rail has widened and out before it narrows. */
function Label({ wide, children }: { wide: boolean; children: React.ReactNode }) {
  return (
    <span
      className={cn(
        'truncate text-sm transition-[opacity,visibility] motion-reduce:transition-none',
        wide ? 'visible opacity-100 delay-75 duration-200' : 'invisible opacity-0 duration-100',
      )}
    >
      {children}
    </span>
  )
}

/** Names the item and its keys; on the wide rail the label already names it. */
function RailTip({ wide, label, keys, children }: { wide: boolean; label: string; keys: string; children: React.ReactNode }) {
  return (
    <Tooltip open={wide ? false : undefined}>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent side="right" className="flex items-center gap-2">
        {label} <Kbd keys={keys} />
      </TooltipContent>
    </Tooltip>
  )
}

function RailLink({ item, keys, badge, active, busy, wide }: { item: NavItem; keys: string; badge: number; active: boolean; busy: boolean; wide: boolean }) {
  const Icon = item.icon
  return (
    <RailTip wide={wide} label={item.label} keys={keys}>
      <Link to={item.to} aria-label={item.label} className={cn(row, active && 'text-foreground')}>
        <span className={cn('absolute left-0 h-full w-0.5 bg-primary opacity-0', active && 'opacity-100')} />
        <span className="relative shrink-0">
          <Icon className="size-[22px]" strokeWidth={1.75} />
          {badge > 0 && <Badge n={badge} />}
          {busy && <Busy />}
        </span>
        <Label wide={wide}>{item.label}</Label>
      </Link>
    </RailTip>
  )
}

/** The rail's right edge: dragging it, or the arrow keys while it has focus, snap the rail narrow or wide. */
function RailEdge({ wide, snap }: { wide: boolean; snap: (wide: boolean) => void }) {
  return (
    <div
      role="separator"
      aria-label="Show or hide the page names"
      aria-orientation="vertical"
      aria-valuemin={NARROW_PX}
      aria-valuemax={WIDE_PX}
      aria-valuenow={wide ? WIDE_PX : NARROW_PX}
      tabIndex={0}
      onPointerDown={(e) => {
        e.preventDefault()
        e.currentTarget.setPointerCapture(e.pointerId)
      }}
      onPointerMove={(e) => {
        if (!e.currentTarget.hasPointerCapture(e.pointerId)) return
        const left = e.currentTarget.parentElement!.getBoundingClientRect().left
        const w = e.clientX - left > (NARROW_PX + WIDE_PX) / 2
        if (w !== wide) snap(w)
      }}
      onPointerUp={(e) => e.currentTarget.releasePointerCapture(e.pointerId)}
      onKeyDown={(e) => {
        if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return
        e.preventDefault()
        snap(e.key === 'ArrowRight' || e.key === 'End')
      }}
      className="absolute inset-y-0 -right-2 z-10 w-4 cursor-col-resize touch-none outline-none after:absolute after:top-1/2 after:left-1.5 after:h-12 after:w-1 after:-translate-y-1/2 after:rounded-sm after:bg-border after:transition-colors hover:after:bg-primary focus-visible:after:bg-primary"
    />
  )
}

export function AppShell() {
  const chats = useQuery(q.chats())
  const unread = chats.data?.filter((c) => c.unread).length ?? 0
  const mailUnread = useQuery(q.mailUnread()).data?.count ?? 0
  const searchStatus = useQuery(q.searchStatus()).data
  const badge = (to: string) => (to === '/chats' ? unread : to === '/mail' ? mailUnread : 0)
  const busy = (to: string) => to === '/search' && indexing(searchStatus)
  useNotifications(chats.data)
  useShortcutKeys()
  const [reloading, setReloading] = useState(false)
  const { ids, items, save } = useNav()
  // On phones a detail page covers the whole screen, without the bottom bar
  const path = useRouterState({ select: (s) => s.location.pathname })
  const detail = /^\/(chats|teams|mail|moodle|books|assignments\/[^/]+)\/[^/]+/.test(path)
  const [wide, snap] = useWide()
  const { help, toggle } = useGlobalShortcuts(items)
  const sensors = useSensors(useSensor(MouseSensor, { activationConstraint: { distance: 6 } }))
  const unblock = useRef<() => void>(undefined)
  const drop = ({ active, over }: DragEndEvent) => {
    unblock.current?.()
    if (!over || active.id === over.id) return
    save(arrayMove(ids, ids.indexOf(String(active.id)), ids.indexOf(String(over.id))))
  }
  const entry = (id: string) => {
    const i = items.findIndex((p) => p.to === id)
    if (i >= 0) return <RailLink item={items[i]} keys={navKey(i)} badge={badge(id)} active={covers(id, path)} busy={busy(id)} wide={wide} />
    if (id === RELOAD)
      return (
        <RailTip wide={wide} label="Reload from school" keys="g r">
          <button
            onClick={() => {
              setReloading(true)
              void reload().finally(() => setReloading(false))
            }}
            aria-label="Reload from school"
            className={row}
          >
            <RefreshCw className={cn('size-[22px] shrink-0', reloading && 'animate-spin')} strokeWidth={1.75} />
            <Label wide={wide}>Reload</Label>
          </button>
        </RailTip>
      )
    if (id === SHORTCUTS)
      return (
        <RailTip wide={wide} label="Keyboard shortcuts" keys="?">
          <button onClick={toggle} aria-label="Keyboard shortcuts" className={row}>
            <Keyboard className="size-[22px] shrink-0" strokeWidth={1.75} />
            <Label wide={wide}>Shortcuts</Label>
          </button>
        </RailTip>
      )
  }
  useServerEvents()
  useEffect(() => {
    document.title = unread ? `(${unread}) uschool` : 'uschool'
  }, [unread])

  return (
    <div className="flex h-full flex-col md:flex-row">
      <nav
        style={{ width: wide ? WIDE_PX : NARROW_PX }}
        className="relative hidden shrink-0 flex-col gap-1 border-r border-sidebar-border bg-sidebar pb-2 transition-[width] duration-[220ms] ease-in-out motion-reduce:transition-none md:flex"
      >
        <img src="/favicon.svg" alt="" className="my-3 ml-3.5 size-7" />
        <DndContext
          sensors={sensors}
          collisionDetection={closestCenter}
          onDragStart={() => (unblock.current = blockClick())}
          onDragEnd={drop}
          onDragCancel={() => unblock.current?.()}
        >
          <SortableContext items={ids} strategy={verticalListSortingStrategy}>
            {ids.map((id) => (
              <Draggable key={id} id={id}>
                {entry(id)}
              </Draggable>
            ))}
          </SortableContext>
        </DndContext>
        <RailEdge wide={wide} snap={snap} />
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
            <span className="relative">
              <Icon className="size-[22px]" strokeWidth={1.75} />
              {badge(to) > 0 && <Badge n={badge(to)} />}
              {busy(to) && <Busy />}
            </span>
          </Link>
        ))}
      </nav>
    </div>
  )
}

/** The search is still reading files or embedding texts. */
function Busy() {
  return <Loader2 aria-label="Indexing" className="absolute -right-1.5 -bottom-1.5 size-3 animate-spin text-primary" />
}

function Badge({ n }: { n: number }) {
  return (
    <span className="absolute -top-2 left-3.5 min-w-4 rounded-sm bg-primary px-1 text-center font-mono text-[10px] leading-4 font-medium text-primary-foreground">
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
