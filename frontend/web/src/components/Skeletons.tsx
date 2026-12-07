// Placeholders shaped like what loads (AI-written): rows with their icon and two lines of text, course sections, text
// pages and chat bubbles. Widths vary from row to row so a list doesn't look like a grid of bars.
import { Skeleton } from '@/components/ui/skeleton'
import { cn } from '@/lib/utils'

const WIDTHS = ['w-3/5', 'w-2/5', 'w-4/5', 'w-1/2', 'w-2/3', 'w-1/3', 'w-3/4']
const width = (i: number) => WIDTHS[i % WIDTHS.length]

const LEAD = {
  avatar: 'size-10 rounded-full',
  square: 'size-8 rounded-sm',
  icon: 'size-5 rounded',
  cover: 'h-12 w-9 rounded-sm',
  stripe: '-ml-3 w-[3px] self-stretch rounded-full',
}

/** List rows: what leads them, a title and, with two lines, a shorter line under it; `trail` adds a date or count. */
export function RowsSkeleton({
  count = 6,
  lead,
  lines = 2,
  trail,
  className,
}: {
  count?: number
  lead?: keyof typeof LEAD
  lines?: 1 | 2
  trail?: boolean
  className?: string
}) {
  return (
    <div className={className}>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className="flex items-center gap-3 px-3 py-2.5">
          {lead && <Skeleton className={cn('shrink-0', LEAD[lead])} />}
          <div className="min-w-0 flex-1">
            <Skeleton className={cn('h-3.5', width(i))} />
            {lines === 2 && <Skeleton className={cn('mt-2 h-3', width(i + 3))} />}
          </div>
          {trail && <Skeleton className="h-3 w-16 shrink-0" />}
        </div>
      ))}
    </div>
  )
}

/** Lines of running text, the last one short. */
export function LinesSkeleton({ count = 4, className }: { count?: number; className?: string }) {
  return (
    <div className={cn('space-y-2.5', className)}>
      {Array.from({ length: count }, (_, i) => (
        <Skeleton key={i} className={cn('h-3.5', i === count - 1 ? 'w-2/5' : i % 3 === 1 ? 'w-11/12' : 'w-full')} />
      ))}
    </div>
  )
}

/** A page with a title, a line under it and text. */
export function PageSkeleton({ lines = 6 }: { lines?: number }) {
  return (
    <div>
      <Skeleton className="h-6 w-2/3" />
      <Skeleton className="mt-3 h-4 w-1/3" />
      <LinesSkeleton count={lines} className="mt-6" />
    </div>
  )
}

/** Course sections as folded cards: a chevron and a heading. */
export function SectionsSkeleton({ count = 8 }: { count?: number }) {
  return (
    <>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className="mb-3 flex items-center gap-2 rounded-xl border bg-card/40 px-3 py-[15px]">
          <Skeleton className="size-4 shrink-0 rounded" />
          <Skeleton className={cn('h-4', width(i))} />
        </div>
      ))}
    </>
  )
}

/** Chat messages: an avatar and a bubble of one to three lines, every third one own on the right. */
export function BubblesSkeleton({ count = 6 }: { count?: number }) {
  return (
    <div className="space-y-4 px-4 py-3">
      {Array.from({ length: count }, (_, i) => {
        const own = i % 3 === 2
        return (
          <div key={i} className={cn('flex items-end gap-2', own && 'flex-row-reverse')}>
            {!own && <Skeleton className="size-8 shrink-0 rounded-full" />}
            <div className={cn('w-full max-w-md space-y-2 rounded-xl bg-muted/40 p-3', own && 'max-w-xs')}>
              {!own && <Skeleton className="h-3 w-24" />}
              <LinesSkeleton count={(i % 3) + 1} />
            </div>
          </div>
        )
      })}
    </div>
  )
}
