import { useEffect, useState } from 'react'
import { useSearch } from '@tanstack/react-router'
import { Loader2 } from 'lucide-react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { api, errorText, SCOPE_TEXT, type Scope } from '@/lib/api'
import type { Schemas } from '@/lib/types'

/** An app asks to use the MCP for this user: pick what it may do, then go back to the app. */
export function ConsentPage() {
  const { request: id } = useSearch({ from: '/consent' })
  const [req, setReq] = useState<Schemas['oauth.Request'] | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  const [picked, setPicked] = useState<Set<Scope>>(new Set())
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    api
      .oauthRequest(id)
      .then((r) => {
        setReq(r)
        setPicked(new Set(r.scopes.filter((c) => c.ticked).map((c) => c.scope)))
      })
      .catch((e) => setFailed(errorText(e)))
  }, [id])

  const answer = async (allow: boolean) => {
    setBusy(true)
    try {
      const { redirect } = allow ? await api.oauthAllow(id, [...picked]) : await api.oauthDeny(id)
      window.location.assign(redirect)
    } catch (e) {
      toast.error(errorText(e))
      setBusy(false)
    }
  }

  const toggle = (scope: Scope, on: boolean) =>
    setPicked((p) => {
      const next = new Set(p)
      if (on) next.add(scope)
      else next.delete(scope)
      return next
    })

  if (failed)
    return (
      <Centered>
        <p className="text-sm text-destructive">{failed}</p>
      </Centered>
    )
  if (!req)
    return (
      <Centered>
        <Loader2 className="animate-spin text-muted-foreground" />
      </Centered>
    )

  const group = (write: boolean) => (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 text-xs font-medium text-muted-foreground">{write ? 'Change things' : 'Read'}</legend>
      {req.scopes
        .filter((c) => c.write === write)
        .map((c) => (
          <label key={c.scope} className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={picked.has(c.scope)}
              onChange={(e) => toggle(c.scope, e.target.checked)}
              className="size-4 accent-[var(--primary)]"
            />
            {SCOPE_TEXT[c.scope]}
          </label>
        ))}
    </fieldset>
  )

  return (
    <Centered>
      <div className="flex w-full flex-col gap-5 rounded-xl bg-card p-5">
        <div>
          <h1 className="text-lg font-semibold">{req.name}</h1>
          <p className="text-sm text-muted-foreground">
            {req.site ? `From ${req.site}` : 'Unverified app'}. It wants to act for you and sends you back to{' '}
            <span className="font-medium text-foreground">{req.redirectHost}</span>.
          </p>
        </div>
        {group(false)}
        {group(true)}
        <div className="flex gap-2">
          <Button variant="secondary" className="flex-1" disabled={busy} onClick={() => void answer(false)}>
            Deny
          </Button>
          <Button className="flex-1" disabled={busy || picked.size === 0} onClick={() => void answer(true)}>
            {busy && <Loader2 className="animate-spin" />} Allow
          </Button>
        </div>
      </div>
    </Centered>
  )
}

function Centered({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex min-h-full items-center justify-center p-6">
      <div className="flex w-full max-w-sm flex-col items-center">{children}</div>
    </div>
  )
}
