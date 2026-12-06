import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { Kbd } from '@/lib/shortcuts'

/** A tooltip naming the action and the keys that run it; several keys are alternatives. */
export function KeyTip({ label, keys = [], children }: { label: string; keys?: string[]; children: React.ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent className="flex items-center gap-2">
        {label}
        {keys.length > 0 && (
          <span className="flex items-center gap-1">
            {keys.map((k) => (
              <Kbd key={k} keys={k} />
            ))}
          </span>
        )}
      </TooltipContent>
    </Tooltip>
  )
}
