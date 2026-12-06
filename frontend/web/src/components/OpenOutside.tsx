// The icon link that opens a page on the school's own site, e.g. a course in Moodle (AI-written).
import { ExternalLink } from 'lucide-react'
import { webHref } from '@/lib/format'
import { cn } from '@/lib/utils'

export function OpenOutside({ href, label, className }: { href: string; label: string; className?: string }) {
  return (
    <a
      href={webHref(href)}
      target="_blank"
      rel="noopener noreferrer"
      title={label}
      aria-label={label}
      className={cn('shrink-0 rounded-md p-1.5 text-muted-foreground hover:bg-white/10 hover:text-foreground', className)}
    >
      <ExternalLink className="size-4" />
    </a>
  )
}
