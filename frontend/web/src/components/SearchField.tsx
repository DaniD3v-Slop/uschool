// The one search field (AI-written): a magnifier, a clear button once something is typed, and optionally `/` to focus it.
import { useRef } from 'react'
import { Search, X } from 'lucide-react'
import { Input } from '@/components/ui/input'
import { Kbd, useShortcutList } from '@/lib/shortcuts'
import { cn } from '@/lib/utils'

const SIZE = {
  sm: { input: 'h-7 pl-7 pr-7 text-xs md:text-xs', icon: 'left-2 size-3.5', end: 'right-1.5' },
  md: { input: 'h-9 pl-8 pr-8', icon: 'left-2.5 size-4', end: 'right-2' },
  lg: { input: 'h-11 pl-10 pr-10 text-base md:text-base', icon: 'left-3.5 size-4', end: 'right-3' },
}

type Props = Omit<React.ComponentProps<'input'>, 'value' | 'onChange' | 'size'> & {
  value: string
  onChange: (value: string) => void
  size?: keyof typeof SIZE
  /** What `/` does on this page, for the shortcut list; without it `/` stays free. */
  shortcut?: string
}

export function SearchField({ value, onChange, size = 'md', shortcut, className, placeholder = 'Search', ...input }: Props) {
  const field = useRef<HTMLInputElement>(null)
  const s = SIZE[size]
  useShortcutList(shortcut ? [{ keys: '/', label: shortcut, run: () => field.current?.focus() }] : [], { enabled: !!shortcut })

  return (
    <div className={cn('relative', className)}>
      <Search className={cn('pointer-events-none absolute top-1/2 -translate-y-1/2 text-muted-foreground', s.icon)} />
      <Input
        ref={field}
        className={s.input}
        placeholder={placeholder}
        aria-label={input['aria-label'] ?? placeholder}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        {...input}
      />
      {value ? (
        <button
          type="button"
          className={cn('absolute top-1/2 -translate-y-1/2 rounded p-0.5 text-muted-foreground hover:text-foreground', s.end)}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => {
            onChange('')
            field.current?.focus()
          }}
          aria-label="Clear"
        >
          <X className="size-3.5" />
        </button>
      ) : (
        shortcut && <Kbd keys="/" className={cn('pointer-events-none absolute top-1/2 -translate-y-1/2', s.end)} />
      )}
    </div>
  )
}
