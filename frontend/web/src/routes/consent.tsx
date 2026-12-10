import { useEffect, useState } from 'react'
import { useSearch } from '@tanstack/react-router'
import { Loader2 } from 'lucide-react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { ScopePicker } from '@/components/ScopePicker'
import { api, AREAS, errorText, WRITE_SCOPES, type Scope } from '@/lib/api'
import type { Schemas } from '@/lib/types'
import { cn, SEGMENTS, segmentClass } from '@/lib/utils'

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
        setPicked(new Set(r.scopes.filter((c) => c.ticked || r.scopes.length === 1).map((c) => c.scope)))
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

  if (failed)
    return (
      <Page>
        <p className="py-16 text-center text-sm text-destructive">{failed}</p>
      </Page>
    )
  if (!req)
    return (
      <Page>
        <Loader2 className="mx-auto my-16 animate-spin text-muted-foreground" />
      </Page>
    )

  const offered = req.scopes.map((c) => c.scope)
  const reads = offered.filter((s) => !WRITE_SCOPES.has(s))
  const same = (scopes: Scope[]) => scopes.length === picked.size && scopes.every((s) => picked.has(s))
  const presets = [
    { label: 'Read only', scopes: reads },
    { label: 'Full access', scopes: offered },
  ]
  const writes = AREAS.filter((a) => a.write && picked.has(a.write)).map((a) => a.label)
  // The uschool app signs in as a whole: there is nothing to pick, only yes or no.
  const app = offered.length === 1 && offered[0] === 'app'

  return (
    <Page
      footer={
        <>
          <p className="flex-1 text-xs text-muted-foreground">
            {app ? '' : picked.size === 0 ? 'Pick at least one area' : writes.length ? `Can make changes in ${writes.join(', ')}` : 'Can only read'}
          </p>
          <Button variant="secondary" disabled={busy} onClick={() => void answer(false)}>
            {app ? 'Cancel' : 'Deny'}
          </Button>
          <Button disabled={busy || (!app && picked.size === 0)} onClick={() => void answer(true)}>
            {busy && <Loader2 className="animate-spin" />} {app ? 'Sign in' : 'Allow'}
          </Button>
        </>
      }
    >
      <header className="min-w-0">
        <p className="text-sm text-muted-foreground">{app ? 'Sign in to' : 'Connect an app'}</p>
        <h1 className="mt-0.5 truncate text-xl font-semibold" title={req.name}>
          {req.name}
        </h1>
        {/* an app known by its https address comes from that site; one that registered itself only names itself */}
        <p className="mt-1 truncate text-sm text-muted-foreground">
          {req.site ? `From ${req.site}` : 'Unverified app'} · returns to <span className="text-foreground">{req.redirectHost}</span>
        </p>
      </header>

      <p className="text-sm text-muted-foreground">
        {app
          ? 'It can do everything you can do here. Sign it out any time under Settings.'
          : 'It acts as you on your school accounts. Change or remove it any time under Settings.'}
      </p>

      {!app && (
        <>
          {reads.length > 0 && reads.length < offered.length && (
            <div className={cn(SEGMENTS, 'self-start')}>
              {presets.map((p) => (
                <button key={p.label} type="button" className={segmentClass(same(p.scopes))} onClick={() => setPicked(new Set(p.scopes))}>
                  {p.label}
                </button>
              ))}
            </div>
          )}
          <ScopePicker offered={offered} picked={[...picked]} onChange={(next) => setPicked(new Set(next))} />
        </>
      )}
    </Page>
  )
}

/** The whole window scrolls (the app shell keeps the body still); the answer buttons stay at the bottom. */
function Page({ children, footer }: { children: React.ReactNode; footer?: React.ReactNode }) {
  return (
    <div className="tm-scroll flex h-full flex-col overflow-y-auto">
      <main className="mx-auto flex w-full max-w-md flex-1 flex-col gap-5 px-5 pt-10 pb-6">{children}</main>
      {footer && (
        <div className="sticky bottom-0 border-t bg-background/95 backdrop-blur">
          <div className="mx-auto flex w-full max-w-md items-center gap-2 px-5 py-3">{footer}</div>
        </div>
      )}
    </div>
  )
}
