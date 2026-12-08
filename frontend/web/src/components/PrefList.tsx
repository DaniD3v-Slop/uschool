import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Link, type RegisteredRouter, type ValidateLinkOptions } from '@tanstack/react-router'
import { closestCenter, DndContext, MouseSensor, TouchSensor, useSensor, useSensors, type DragEndEvent } from '@dnd-kit/core'
import { SortableContext, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable'
import { ChevronRight, Eye, EyeOff, Pencil, Star } from 'lucide-react'
import { toast } from 'sonner'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from '@/components/ui/context-menu'
import { api, errorText, type PrefKind } from '@/lib/api'
import { queryClient } from '@/lib/query'
import { cn } from '@/lib/utils'

/** An item with an own name, a hidden flag and a place in its list. */
export type PrefItem = { id: string | number; name: string; original: string; hidden: boolean }

/** The listings that show a kind's own names, hidden flags or order. */
const SHOWN_IN: Record<PrefKind, string[][]> = {
  channel: [['courses'], ['teams'], ['chats']],
  chat: [['chats']],
  course: [['courses'], ['teams'], ['chats'], ['tasks'], ['assignment'], ['moodle', 'home']],
  book: [['books']],
  person: [['people'], ['chats'], ['messages']],
  task: [['tasks']],
}

/** Prefs live on the server, so they are the same on every device. */
async function save(kind: PrefKind, call: () => Promise<void>) {
  try {
    await call()
    await Promise.all(SHOWN_IN[kind].map((queryKey) => queryClient.invalidateQueries({ queryKey })))
  } catch (e) {
    toast.error(errorText(e))
  }
}

type Change = { name?: string | null; hidden?: boolean }

// A change shows at once and stays laid over the lists until they come back from the server, which can take seconds.
const pending = new Map<string, Change>()
const listeners = new Set<() => void>()
let version = 0
const notify = () => {
  version++
  listeners.forEach((f) => f())
}
const usePending = () =>
  useSyncExternalStore(
    (f) => {
      listeners.add(f)
      return () => listeners.delete(f)
    },
    () => version,
  )

function withPending<T extends PrefItem>(kind: PrefKind, item: T): T {
  const c = pending.get(`${kind}:${item.id}`)
  if (!c) return item
  return { ...item, hidden: c.hidden ?? item.hidden, name: c.name === undefined ? item.name : (c.name ?? item.original) }
}

async function setPref(kind: PrefKind, id: string, p: Change) {
  const key = `${kind}:${id}`
  pending.set(key, { ...pending.get(key), ...p })
  notify()
  await save(kind, () => api.setPref(kind, id, p))
  pending.delete(key)
  notify()
}

/**
 * Puts `id` where `over` is in `all` (the whole list in the server's order) and returns it up to the lower of the
 * two places. Items below keep the service's order, so new chats still come in on top of them.
 */
function moved(all: string[], id: string, over: string) {
  const order = all.filter((x) => x !== id)
  const [from, to] = [all.indexOf(id), all.indexOf(over)]
  order.splice(to, 0, id)
  return order.slice(0, Math.max(from, to) + 1)
}

/** dnd-kit keeps the click that ends a drag from React, but a link still follows it; this stops that until `done`. */
export function blockClick() {
  const block = (e: MouseEvent) => e.preventDefault()
  window.addEventListener('click', block, { capture: true, once: true })
  return () => setTimeout(() => window.removeEventListener('click', block, { capture: true }), 100)
}

/** Right click (long press on touch) on a row: Rename, Hide or Show. */
function RowMenu({
  hidden,
  onRename,
  onHide,
  extra,
  children,
}: {
  hidden: boolean
  onRename: () => void
  onHide: () => void
  extra?: React.ReactNode
  children: React.ReactNode
}) {
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      {/* the rename field takes the focus: do not hand it back to the row */}
      <ContextMenuContent onCloseAutoFocus={(e) => e.preventDefault()}>
        <ContextMenuItem onSelect={onRename}>
          <Pencil /> Rename
        </ContextMenuItem>
        <ContextMenuItem onSelect={onHide}>
          {hidden ? <Eye /> : <EyeOff />} {hidden ? 'Show' : 'Hide'}
        </ContextMenuItem>
        {extra}
      </ContextMenuContent>
    </ContextMenu>
  )
}

/** Inline rename: Enter or leaving saves, Escape cancels, empty puts the service's name back. */
function NameInput({
  kind,
  item,
  onDone,
}: {
  kind: PrefKind
  item: { id: string; name: string; original: string }
  onDone: () => void
}) {
  const ref = useRef<HTMLInputElement>(null)
  const [value, setValue] = useState(item.name)
  const state = useRef<'opening' | 'open' | 'done'>('opening')
  useEffect(() => {
    // after the menu has closed
    const t = setTimeout(() => {
      ref.current?.focus()
      ref.current?.select()
      state.current = 'open'
    }, 80)
    return () => clearTimeout(t)
  }, [])
  const finish = (save: boolean) => {
    if (state.current === 'done') return
    state.current = 'done'
    const name = value.trim()
    if (save && name !== item.name) void setPref(kind, item.id, { name: name && name !== item.original ? name : null })
    onDone()
  }
  return (
    <input
      ref={ref}
      value={value}
      placeholder={item.original}
      maxLength={80}
      onChange={(e) => setValue(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === 'Enter') finish(true)
        if (e.key === 'Escape') finish(false)
      }}
      onBlur={() => state.current === 'open' && finish(true)}
      className="min-w-0 flex-1 rounded-md border border-ring bg-transparent px-1.5 py-0.5 text-sm text-foreground outline-none"
    />
  )
}

/** The folded group of hidden rows at the end of a list; a search opens it. */
function HiddenGroup({ count, forceOpen, nested, children }: { count: number; forceOpen?: boolean; nested?: boolean; children: React.ReactNode }) {
  const [open, setOpen] = useState(false)
  if (!count) return null
  const shown = open || !!forceOpen
  return (
    <Collapsible open={shown} onOpenChange={setOpen} className={nested ? undefined : 'mt-2'}>
      <CollapsibleTrigger className={cn(rowClass(nested), 'text-muted-foreground hover:bg-white/5')}>
        <span className={cn('flex shrink-0 items-center justify-center', nested ? 'size-4' : 'size-8')}>
          <EyeOff className="size-4" />
        </span>
        <span className="flex-1 text-sm font-medium">Hidden</span>
        <span className="text-xs">{count}</span>
        <ChevronRight className={cn('size-4 shrink-0 transition-transform', shown && 'rotate-90')} />
      </CollapsibleTrigger>
      <CollapsibleContent>{children}</CollapsibleContent>
    </Collapsible>
  )
}

const rowClass = (nested?: boolean) =>
  cn('flex w-full items-center rounded-lg text-left transition-colors', nested ? 'ml-6 w-[calc(100%-1.5rem)] gap-2 px-3 py-1.5 text-sm' : 'gap-3 px-2 py-2')

type RowProps<TOptions> = {
  lead: React.ReactNode
  name: string
  /** Next to the name, e.g. the time of the last message. */
  meta?: React.ReactNode
  sub?: React.ReactNode
  end?: React.ReactNode
  unread?: boolean
  /** A channel under its team. */
  nested?: boolean
  active?: boolean
  /** A link, else a button. */
  link?: ValidateLinkOptions<RegisteredRouter, TOptions>
} & Omit<React.HTMLAttributes<HTMLElement>, 'children'> & { disabled?: boolean }

/** One row of a list. Takes the context menu's props: they go to the link or button. */
export function Row<TOptions>(props: RowProps<TOptions>): React.ReactElement
// The router's own pattern: callers get the checked link, the body the loose one.
export function Row({ lead, name, meta, sub, end, unread, nested, active, link, className, ...props }: RowProps<unknown>) {
  const look = cn(
    rowClass(nested),
    'hover:bg-white/5 disabled:opacity-60',
    nested && (unread ? 'text-foreground' : 'text-muted-foreground hover:text-foreground'),
    active && 'bg-white/10 text-foreground',
    className,
  )
  const body = (
    <>
      {lead}
      <span className="min-w-0 flex-1">
        <span className="flex items-baseline gap-2">
          <span className={cn('min-w-0 flex-1 truncate', !nested && 'text-sm', unread ? 'font-semibold' : !nested && 'font-medium')} title={name}>
            {name}
          </span>
          {meta && <span className="shrink-0 text-xs text-muted-foreground">{meta}</span>}
        </span>
        {sub && <span className={cn('block truncate text-[13px]', unread ? 'text-foreground' : 'text-muted-foreground')}>{sub}</span>}
      </span>
      {unread && <span className="size-2 shrink-0 rounded-full bg-primary" />}
      {end}
    </>
  )
  if (link)
    return (
      <Link {...props} {...link} className={look} activeProps={{ className: 'bg-white/10 !text-foreground' }}>
        {body}
      </Link>
    )
  return (
    <button type="button" {...props} className={look}>
      {body}
    </button>
  )
}

/** One row with its menu; Rename swaps the name for a field in place. */
function PrefRow<T extends PrefItem>({
  kind,
  item,
  lead,
  nested,
  menu,
  children,
}: {
  kind: PrefKind
  item: T
  lead: React.ReactNode
  nested?: boolean
  menu?: React.ReactNode
  children: React.ReactElement
}) {
  const [editing, setEditing] = useState(false)
  const id = String(item.id)
  if (editing)
    return (
      <div className={rowClass(nested)}>
        {lead}
        <NameInput kind={kind} item={{ ...item, id }} onDone={() => setEditing(false)} />
      </div>
    )
  return (
    <RowMenu hidden={item.hidden} onRename={() => setEditing(true)} onHide={() => void setPref(kind, id, { hidden: !item.hidden })} extra={menu}>
      {children}
    </RowMenu>
  )
}

/** A row that moves by dragging its own row, carrying what is below it along. */
function Sortable({ id, row, below }: { id: string; row: React.ReactNode; below: React.ReactNode }) {
  const { setNodeRef, setActivatorNodeRef, listeners, transform, transition, isDragging } = useSortable({ id })
  return (
    <div
      ref={setNodeRef}
      style={{ transform: transform ? `translate3d(0, ${transform.y}px, 0)` : undefined, transition }}
      className={cn(isDragging && 'relative z-10 rounded-lg bg-card opacity-90 shadow-lg')}
    >
      {/* a link would start the browser's own drag */}
      <div ref={setActivatorNodeRef} {...listeners} onDragStart={(e) => e.preventDefault()}>
        {row}
      </div>
      {below}
    </div>
  )
}

/**
 * A list whose items take own names and can be hidden: shown items first, then the folded Hidden group. With
 * `order`, shown items are dragged into place: with the mouse after a few pixels, on touch after holding a moment.
 */
export function PrefList<T extends PrefItem>({
  kind,
  items: listed,
  order,
  openHidden,
  nested,
  lead,
  row,
  below,
  menu,
  first,
}: {
  kind: PrefKind
  /** The rows to show, in the server's order. */
  items: T[]
  /** Every id of the list in the server's order. */
  order?: string[]
  /** Opens the Hidden group, e.g. while searching. */
  openHidden?: boolean
  nested?: boolean
  lead: (item: T) => React.ReactNode
  /** A `Row`, or another element that passes the menu's props on. */
  row: (item: T, lead: React.ReactNode) => React.ReactElement
  /** Shown under an item's row, e.g. a team's channels. */
  below?: (item: T) => React.ReactNode
  /** More entries for an item's right-click menu. */
  menu?: (item: T) => React.ReactNode
  /** With `order`, the menu entry that moves a shown item to the top, e.g. "Make default". */
  first?: string
}) {
  // The dropped order until the saved one comes back.
  const [dropped, setDropped] = useState<{ from: T[]; ids: string[] }>()
  const sensors = useSensors(
    useSensor(MouseSensor, { activationConstraint: { distance: 6 } }),
    useSensor(TouchSensor, { activationConstraint: { delay: 250, tolerance: 5 } }),
  )
  const unblock = useRef<() => void>(undefined)
  usePending()
  const items = listed.map((i) => withPending(kind, i))

  const ids = dropped?.from === listed ? dropped.ids : null
  const shown = items.filter((i) => !i.hidden).sort((a, b) => (ids ? ids.indexOf(String(a.id)) - ids.indexOf(String(b.id)) : 0))
  const hidden = items.filter((i) => i.hidden)
  const shownIds = shown.map((i) => String(i.id))

  const toFirst = (id: string) => {
    if (!order) return
    setDropped({ from: listed, ids: [id, ...shownIds.filter((x) => x !== id)] })
    void save(kind, () => api.setOrder(kind, moved(order, id, shownIds[0])))
  }

  const rowOf = (item: T) => {
    const l = lead(item)
    const id = String(item.id)
    const entries = (
      <>
        {first && order && !item.hidden && shownIds[0] !== id && (
          <ContextMenuItem onSelect={() => toFirst(id)}>
            <Star /> {first}
          </ContextMenuItem>
        )}
        {menu?.(item)}
      </>
    )
    return (
      <PrefRow kind={kind} item={item} lead={l} nested={nested} menu={entries}>
        {row(item, l)}
      </PrefRow>
    )
  }
  const render = (item: T) => (
    <div key={item.id}>
      {rowOf(item)}
      {below?.(item)}
    </div>
  )
  const drop = ({ active, over }: DragEndEvent) => {
    unblock.current?.()
    if (!order || !over || active.id === over.id) return
    const [id, to] = [String(active.id), String(over.id)]
    const next = shownIds.filter((x) => x !== id)
    next.splice(shownIds.indexOf(to), 0, id)
    setDropped({ from: listed, ids: next })
    void save(kind, () => api.setOrder(kind, moved(order, id, to)))
  }

  return (
    <>
      {order ? (
        <DndContext
          sensors={sensors}
          collisionDetection={closestCenter}
          onDragStart={() => (unblock.current = blockClick())}
          onDragEnd={drop}
          onDragCancel={() => unblock.current?.()}
        >
          <SortableContext items={shownIds} strategy={verticalListSortingStrategy}>
            {shown.map((item) => (
              <Sortable key={item.id} id={String(item.id)} row={rowOf(item)} below={below?.(item)} />
            ))}
          </SortableContext>
        </DndContext>
      ) : (
        shown.map(render)
      )}
      <HiddenGroup count={hidden.length} forceOpen={openHidden} nested={nested}>
        {hidden.map(render)}
      </HiddenGroup>
    </>
  )
}
