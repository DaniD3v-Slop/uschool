import { useEffect, useRef, useState } from 'react'
import { Link, type RegisteredRouter, type ValidateLinkOptions } from '@tanstack/react-router'
import { ArrowDown, ArrowUp, ChevronRight, Eye, EyeOff, Pencil } from 'lucide-react'
import { toast } from 'sonner'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger } from '@/components/ui/context-menu'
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

const setPref = (kind: PrefKind, id: string, p: { name?: string | null; hidden?: boolean }) => save(kind, () => api.setPref(kind, id, p))

/**
 * Swaps `id` with its neighbour in `shown` (the rows on screen) and saves `all` (the whole list in the server's
 * order) up to the lower of the two. Items below keep the service's order, so new chats still come in on top of them.
 */
function move(kind: PrefKind, all: string[], shown: string[], id: string, by: -1 | 1) {
  const other = shown[shown.indexOf(id) + by]
  if (other == null) return
  const order = [...all]
  const [a, b] = [order.indexOf(id), order.indexOf(other)]
  ;[order[a], order[b]] = [order[b], order[a]]
  void save(kind, () => api.setOrder(kind, order.slice(0, Math.max(a, b) + 1)))
}

/** Right click (long press on touch) on a row: Rename, Hide or Show, and Move up or down when there is room. */
function RowMenu({
  hidden,
  onRename,
  onHide,
  onUp,
  onDown,
  children,
}: {
  hidden: boolean
  onRename: () => void
  onHide: () => void
  onUp?: () => void
  onDown?: () => void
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
        {(onUp || onDown) && <ContextMenuSeparator />}
        {onUp && (
          <ContextMenuItem onSelect={onUp}>
            <ArrowUp /> Move up
          </ContextMenuItem>
        )}
        {onDown && (
          <ContextMenuItem onSelect={onDown}>
            <ArrowDown /> Move down
          </ContextMenuItem>
        )}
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
  up,
  down,
  children,
}: {
  kind: PrefKind
  item: T
  lead: React.ReactNode
  nested?: boolean
  up?: () => void
  down?: () => void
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
    <RowMenu
      hidden={item.hidden}
      onRename={() => setEditing(true)}
      onHide={() => void setPref(kind, id, { hidden: !item.hidden })}
      onUp={up}
      onDown={down}
    >
      {children}
    </RowMenu>
  )
}

/**
 * A list whose items take own names and can be hidden: shown items first, then the folded Hidden group. With
 * `order`, shown items move up and down.
 */
export function PrefList<T extends PrefItem>({
  kind,
  items,
  order,
  openHidden,
  nested,
  lead,
  row,
  below,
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
}) {
  const shown = items.filter((i) => !i.hidden)
  const hidden = items.filter((i) => i.hidden)
  const shownIds = shown.map((i) => String(i.id))
  const render = (item: T, at?: number) => {
    const id = String(item.id)
    const step = (by: -1 | 1) => (order && at != null && shown[at + by] ? () => move(kind, order, shownIds, id, by) : undefined)
    const l = lead(item)
    return (
      <div key={id}>
        <PrefRow kind={kind} item={item} lead={l} nested={nested} up={step(-1)} down={step(1)}>
          {row(item, l)}
        </PrefRow>
        {below?.(item)}
      </div>
    )
  }
  return (
    <>
      {shown.map(render)}
      <HiddenGroup count={hidden.length} forceOpen={openHidden} nested={nested}>
        {hidden.map((i) => render(i))}
      </HiddenGroup>
    </>
  )
}
