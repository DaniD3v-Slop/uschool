import { useEffect, useRef, useState } from 'react'
import { ArrowDown, ArrowUp, ChevronRight, Eye, EyeOff, Pencil } from 'lucide-react'
import { toast } from 'sonner'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger } from '@/components/ui/context-menu'
import { api, errorText, type PrefKind } from '@/lib/api'
import { queryClient } from '@/lib/query'
import { cn } from '@/lib/utils'

/** The listings that show a kind's own names, hidden flags or order. */
const SHOWN_IN: Record<PrefKind, string[][]> = {
  channel: [['courses'], ['teams'], ['chats']],
  chat: [['chats']],
  course: [['courses'], ['teams'], ['chats'], ['tasks'], ['assignment'], ['moodle', 'home']],
  book: [['books']],
  person: [['people'], ['chats'], ['messages']],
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

export const setPref = (kind: PrefKind, id: string, p: { name?: string | null; hidden?: boolean }) => save(kind, () => api.setPref(kind, id, p))

/**
 * Swaps `id` with its neighbour in `shown` (the rows on screen) and saves `all` (the whole list in the server's
 * order) up to the lower of the two. Items below keep the service's order, so new chats still come in on top of them.
 */
export function move(kind: PrefKind, all: string[], shown: string[], id: string, by: -1 | 1) {
  const other = shown[shown.indexOf(id) + by]
  if (other == null) return
  const order = [...all]
  const [a, b] = [order.indexOf(id), order.indexOf(other)]
  ;[order[a], order[b]] = [order[b], order[a]]
  void save(kind, () => api.setOrder(kind, order.slice(0, Math.max(a, b) + 1)))
}

/** Right click (long press on touch) on a row: Rename, Hide or Show, and Move up or down when there is room. */
export function RowMenu({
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
export function NameInput({
  kind,
  item,
  onDone,
  className,
}: {
  kind: PrefKind
  item: { id: string; name: string; original: string }
  onDone: () => void
  className?: string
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
      className={cn('min-w-0 flex-1 rounded-md border border-ring bg-transparent px-1.5 py-0.5 text-sm text-foreground outline-none', className)}
    />
  )
}

/** The folded group of hidden rows at the end of a list; a search opens it. */
export function HiddenGroup({ count, forceOpen, children }: { count: number; forceOpen?: boolean; children: React.ReactNode }) {
  const [open, setOpen] = useState(false)
  if (!count) return null
  const shown = open || !!forceOpen
  return (
    <Collapsible open={shown} onOpenChange={setOpen} className="mt-2">
      <CollapsibleTrigger className="flex w-full items-center gap-3 rounded-lg px-2 py-2 text-left text-muted-foreground transition-colors hover:bg-white/5">
        <span className="flex size-8 shrink-0 items-center justify-center">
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
