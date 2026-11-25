import { useEffect } from 'react'
import { useNavigate, useSearch } from '@tanstack/react-router'
import { Loader2 } from 'lucide-react'
import { api, ApiError } from '@/lib/api'
import { forgetMoodle } from '@/lib/moodle'

/** A path on this site, the server's `back_to` rule: visible ASCII without `\`, and not `//host`. */
const sameSite = /^\/(?!\/)[!-[\]-~]*$/

/** Sends the browser to the OIDC login, which comes back to `redirect` (AI-written). */
export function LoginPage() {
  const { redirect } = useSearch({ from: '/login' })
  const navigate = useNavigate()

  useEffect(() => {
    const to = redirect && sameSite.test(redirect) && !redirect.startsWith('/login') ? redirect : '/'
    api
      .me()
      .then(() => void navigate({ href: to, replace: true }))
      .catch((e) => {
        if (!(e instanceof ApiError && e.code === 'login_required')) return
        // Whoever signs in next may be someone else on this browser.
        forgetMoodle()
        window.location.replace(`/auth/login?redirect=${encodeURIComponent(to)}`)
      })
  }, [redirect]) // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="flex min-h-full items-center justify-center p-6">
      <Loader2 className="animate-spin text-muted-foreground" aria-label="Signing in" />
    </div>
  )
}
