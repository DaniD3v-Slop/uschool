// The message view mail and chats share (AI-written): a thread with day lines, bubbles and attachments.
import { Fragment, useState, type ReactNode } from 'react'
import { FileText, Paperclip, Video } from 'lucide-react'
import { Avatar } from '@/components/Avatar'
import { KeyTip } from '@/components/KeyTip'
import { HtmlFile, isHtml } from '@/components/MailFrame'
import { ContextMenu, ContextMenuContent, ContextMenuTrigger } from '@/components/ui/context-menu'
import { dayLabel, fileSize, longTime, webHref } from '@/lib/format'
import { cn } from '@/lib/utils'

const clock = new Intl.DateTimeFormat('de-AT', { hour: '2-digit', minute: '2-digit' })
const day = (iso?: string | null) => new Date(iso ?? 0).toDateString()

/** A conversation's scroll area: the newest at the bottom, a line where the day changes. */
export function MessageList<T extends { id: string; time?: string | null }>({
  items,
  top,
  bottom,
  children,
}: {
  items: T[]
  top?: ReactNode
  bottom?: ReactNode
  children: (m: T, i: number) => ReactNode
}) {
  return (
    <div className="tm-scroll flex min-h-0 flex-1 flex-col-reverse overflow-y-auto px-3 py-3 md:px-6">
      <div className="mx-auto flex w-full max-w-4xl flex-col">
        {top}
        {items.map((m, i) => (
          <Fragment key={m.id}>
            {(i === 0 || day(m.time) !== day(items[i - 1].time)) && (
              <div className="mt-4 mb-1 text-center text-xs text-muted-foreground">{dayLabel(m.time)}</div>
            )}
            {children(m, i)}
          </Fragment>
        ))}
        {bottom}
      </div>
    </div>
  )
}

/** One message; `grouped` continues the sender's previous one without a header, `wide` fills the thread (mail). */
export function MessageBubble({
  own,
  name,
  time,
  edited,
  grouped,
  pending,
  wide,
  head,
  menu,
  onMenu,
  children,
}: {
  own: boolean
  name?: string
  time?: string | null
  edited?: boolean
  grouped?: boolean
  pending?: boolean
  wide?: boolean
  head?: ReactNode
  menu?: ReactNode
  onMenu?: (open: boolean) => void
  children: ReactNode
}) {
  const avatar = !own && !!name
  const bubble = (
    <div
      className={cn(
        'min-w-0 rounded-lg px-3.5 py-2 text-[15px] leading-relaxed break-words',
        wide ? 'w-full' : 'max-w-[85%] md:max-w-[70%]',
        own ? 'bg-accent' : 'bg-card',
        pending && 'opacity-60',
      )}
    >
      {children}
    </div>
  )

  return (
    <div className={cn('flex gap-2.5', own && 'flex-row-reverse', grouped ? 'mt-0.5' : 'mt-3', wide && (own ? 'pl-8 md:pl-20' : 'pr-8 md:pr-20'))}>
      {avatar && (grouped ? <span className="w-8 shrink-0" /> : <Avatar name={name} className="mt-5 size-8 text-xs" />)}
      <div className={cn('flex min-w-0 flex-1 flex-col', own ? 'items-end' : 'items-start')}>
        {!grouped && (
          <div className={cn('mb-1 flex max-w-full items-baseline gap-2 px-1 text-xs text-muted-foreground', own && 'flex-row-reverse')}>
            {avatar && <span className="shrink-0 font-medium text-foreground/80">{name}</span>}
            <KeyTip label={longTime(time)}>
              <span className="shrink-0">{time ? clock.format(new Date(time)) : ''}</span>
            </KeyTip>
            {edited && <span>edited</span>}
            {head}
          </div>
        )}
        {menu ? (
          <ContextMenu onOpenChange={onMenu}>
            <ContextMenuTrigger asChild>{bubble}</ContextMenuTrigger>
            <ContextMenuContent>{menu}</ContextMenuContent>
          </ContextMenu>
        ) : (
          bubble
        )}
      </div>
    </div>
  )
}

export type Attachment = { name: string; type: string; size?: number | null; url?: string | null }

/** A message's files as cards: a picture shows a thumbnail, a Teams recording a camera. An HTML file opens cleaned in a
 * dialog instead of as a page. */
export function Attachments({ files }: { files: Attachment[] }) {
  const [page, setPage] = useState<Attachment | null>(null)
  return (
    <div className="mt-2 flex flex-wrap gap-2">
      <HtmlFile file={page} onClose={() => setPage(null)} />
      {files.map((f, i) => {
        const image = f.url && f.type.startsWith('image/') && !f.type.includes('svg')
        const Icon = f.type === 'recording' ? Video : f.type.includes('/') ? Paperclip : FileText
        const body = (
          <>
            {image ? (
              <img src={f.url!} alt="" loading="lazy" className="size-9 shrink-0 rounded object-cover" />
            ) : (
              <span className="flex size-9 shrink-0 items-center justify-center rounded bg-secondary">
                <Icon className="size-4 text-muted-foreground" />
              </span>
            )}
            <span className="min-w-0">
              <span className="block truncate">{f.name}</span>
              {!!f.size && <span className="block text-xs text-muted-foreground">{fileSize(f.size)}</span>}
            </span>
          </>
        )
        const cls = 'flex max-w-64 items-center gap-2.5 rounded-lg bg-background/60 p-1.5 pr-3 text-sm'
        return f.url ? (
          <a
            key={i}
            href={webHref(f.url)}
            target="_blank"
            rel="noopener noreferrer"
            className={cn(cls, 'hover:bg-background')}
            onClick={(e) => {
              if (e.ctrlKey || e.metaKey || !isHtml(f)) return
              e.preventDefault()
              setPage(f)
            }}
          >
            {body}
          </a>
        ) : (
          <div key={i} className={cls}>
            {body}
          </div>
        )
      })}
    </div>
  )
}
