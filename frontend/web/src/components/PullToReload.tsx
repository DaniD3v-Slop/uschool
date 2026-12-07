// Pulling down at the top of a page reloads it from school, as on Android. Browsers do that only for a scrolling
// document, and here each page scrolls in its own box. A trackpad or wheel pulls by scrolling up past the top.
import { useRouterState } from '@tanstack/react-router'
import { RefreshCw } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { reload, useReloading } from '@/lib/query'
import { cn } from '@/lib/utils'

/** How far to pull, in px, before letting go reloads. */
const PULL = 72
const MAX = 112
/** A wheel pause this long, in ms, ends one scroll gesture. */
const GESTURE_GAP = 300

/** No scrolling box from `target` up to `root` is scrolled down. */
function atTop(target: EventTarget | null, root: HTMLElement) {
  for (let el = target instanceof Element ? target : null; el && el !== root.parentElement; el = el.parentElement)
    if (el.scrollTop > 0) return false
  return true
}

export function PullToReload({ children }: { children: React.ReactNode }) {
  const root = useRef<HTMLDivElement>(null)
  const [pull, setPull] = useState(0)
  const path = useRouterState({ select: (s) => s.location.pathname })
  // a reload belongs to the page it started on: another page doesn't show it spinning on
  const running = useReloading()
  const [startedOn, setStartedOn] = useState<string | null>(null)
  if (running && startedOn === null) setStartedOn(path)
  if (!running && startedOn !== null) setStartedOn(null)
  const reloading = running && startedOn === path

  useEffect(() => {
    const el = root.current!
    let distance = 0
    const set = (d: number) => {
      distance = d
      setPull(d)
    }
    const release = () => {
      if (distance >= PULL) void reload()
      set(0)
    }

    let start: number | null = null
    const onTouchStart = (e: TouchEvent) => {
      start = e.touches.length === 1 && atTop(e.target, el) ? e.touches[0].clientY : null
    }
    const onTouchMove = (e: TouchEvent) => {
      if (start === null) return
      const dy = e.touches[0].clientY - start
      if (dy <= 0) {
        start = null
        return set(0)
      }
      if (e.cancelable) e.preventDefault()
      set(Math.min(MAX, dy / 2))
    }
    const onTouchEnd = () => {
      if (start !== null) release()
      start = null
    }

    // A scroll that began further down only reaches the top; pulling takes a new scroll that starts there.
    let last = 0
    let armed = false
    let idle: number | undefined
    const onWheel = (e: WheelEvent) => {
      if (e.timeStamp - last > GESTURE_GAP) armed = atTop(e.target, el)
      last = e.timeStamp
      if (e.deltaY >= 0 || e.ctrlKey) {
        armed = false
        if (distance) set(0)
        return
      }
      if (!armed) return
      set(Math.min(MAX, distance - (e.deltaY * (e.deltaMode === 1 ? 16 : 1)) / 4))
      clearTimeout(idle)
      idle = window.setTimeout(() => {
        armed = false
        release()
      }, 200)
    }

    el.addEventListener('touchstart', onTouchStart, { passive: true })
    el.addEventListener('touchmove', onTouchMove, { passive: false })
    el.addEventListener('touchend', onTouchEnd)
    el.addEventListener('touchcancel', onTouchEnd)
    el.addEventListener('wheel', onWheel, { passive: true })
    return () => {
      clearTimeout(idle)
      el.removeEventListener('touchstart', onTouchStart)
      el.removeEventListener('touchmove', onTouchMove)
      el.removeEventListener('touchend', onTouchEnd)
      el.removeEventListener('touchcancel', onTouchEnd)
      el.removeEventListener('wheel', onWheel)
    }
  }, [])

  const shown = reloading ? PULL : pull
  return (
    <div ref={root} className="relative h-full">
      <div
        aria-hidden
        style={{ transform: `translate(-50%, ${shown - 44}px)`, opacity: Math.min(1, shown / PULL) }}
        className={cn(
          'pointer-events-none absolute top-0 left-1/2 z-30 rounded-full border bg-popover p-2 shadow-md',
          // follow the finger at once, ease only into rest
          !pull && 'transition-[transform,opacity] duration-200 motion-reduce:transition-none',
        )}
      >
        <RefreshCw
          className={cn('size-5', reloading && 'animate-spin', pull >= PULL ? 'text-primary' : 'text-muted-foreground')}
          style={reloading ? undefined : { transform: `rotate(${pull * 3}deg)` }}
        />
      </div>
      {children}
    </div>
  )
}
