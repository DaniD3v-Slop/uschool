import { useEffect } from 'react'
import { useNavigate, useSearch } from '@tanstack/react-router'
import { Loader2 } from 'lucide-react'
import { api } from '@/lib/api'

/** Sends the browser to the OIDC login, which comes back to `redirect` (AI-written). */
export function LoginPage() {
  const { redirect } = useSearch({ from: '/login' })
  const navigate = useNavigate()

  useEffect(() => {
    const to = redirect && redirect.startsWith('/') && !redirect.startsWith('/login') ? redirect : '/'
    api
      .me()
      .then((r) => {
        if (r?.authenticated) void navigate({ href: to, replace: true })
        else window.location.replace(`/api/auth/login?redirect=${encodeURIComponent(to)}`)
      })
      .catch(() => {})
  }, [redirect]) // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="flex min-h-full items-center justify-center p-6">
      <Loader2 className="animate-spin text-muted-foreground" aria-label="Signing in" />
    </div>
  )
}
