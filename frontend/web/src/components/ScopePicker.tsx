import { SCOPE_TEXT, WRITE_SCOPES, type Scope } from '@/lib/api'

/** What an MCP app may do: the reads, then what changes things on the school accounts. */
export function ScopePicker({ scopes, picked, onChange }: { scopes: Scope[]; picked: Set<Scope>; onChange: (next: Set<Scope>) => void }) {
  const toggle = (scope: Scope, on: boolean) => {
    const next = new Set(picked)
    if (on) next.add(scope)
    else next.delete(scope)
    onChange(next)
  }

  const group = (write: boolean) => (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 text-xs font-medium text-muted-foreground">{write ? 'Change things' : 'Read'}</legend>
      {scopes
        .filter((s) => WRITE_SCOPES.has(s) === write)
        .map((s) => (
          <label key={s} className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={picked.has(s)}
              onChange={(e) => toggle(s, e.target.checked)}
              className="size-4 accent-[var(--primary)]"
            />
            {SCOPE_TEXT[s]}
          </label>
        ))}
    </fieldset>
  )

  return (
    <>
      {group(false)}
      {group(true)}
    </>
  )
}
