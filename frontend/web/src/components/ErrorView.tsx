import { RotateCw } from 'lucide-react'
import type { ErrorComponentProps } from '@tanstack/react-router'
import { Button } from '@/components/ui/button'
import { errorText } from '@/lib/api'
import type { Page } from '@/lib/types'

export function ErrorView({ error, retry }: { error: unknown; retry?: () => void }) {
  return (
    <div className="flex flex-col items-center gap-3 p-10 text-center text-muted-foreground">
      <p>{errorText(error)}</p>
      {retry && (
        <Button variant="secondary" size="sm" onClick={retry}>
          <RotateCw /> Retry
        </Button>
      )}
    </div>
  )
}

const SERVICE: Record<string, string> = { microsoft: 'Teams', moodle: 'Moodle' }

/** One line per service that failed in a merged list; the others still show. */
export function FailedServices({ failed }: { failed: Page<unknown>['failed'] }) {
  return failed?.map((f) => (
    <p key={f.service} className="mb-2 rounded-lg bg-destructive/10 px-3 py-2 text-sm text-destructive">
      {SERVICE[f.service ?? ''] ?? f.service}: {f.detail}
    </p>
  ))
}

export function RouteError({ error, reset }: ErrorComponentProps) {
  return <ErrorView error={error} retry={reset} />
}
