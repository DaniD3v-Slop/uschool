// A mail body or an HTML file in a sandboxed frame (AI-written), and the dialog that shows a mailed or posted HTML file.
import { useEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Download, ImageOff, Loader2, Moon, Sun, X } from 'lucide-react'
import { Dialog as DialogPrimitive } from 'radix-ui'
import { ErrorView } from '@/components/ErrorView'
import type { Attachment } from '@/components/Messages'
import { mailHtml } from '@/lib/format'
import { cn } from '@/lib/utils'

// Inside the frame. Dark: the whole mail is inverted and turned back in hue (light backgrounds get dark, dark text light,
// colors keep their hue), pictures are turned back to normal. That is what Outlook and Gmail do for HTML mail in dark mode.
const FRAME_BASE =
  "html{color-scheme:light}body{margin:0;padding:1px 0;color:#111;background:transparent;font:14px/1.55 'Inter Variable',system-ui,-apple-system,'Segoe UI',sans-serif;overflow-wrap:break-word}" +
  'img{max-width:100%;height:auto}table{max-width:100%}a{color:#0b57d0}pre{white-space:pre-wrap}' +
  'blockquote{margin:0 0 0 .4em;padding-left:.8em;border-left:3px solid #c8c8c8}'
const FRAME_DARK =
  'body{filter:invert(1) hue-rotate(180deg)}' +
  'img,picture,video,[background],[style*="background-image"],[style*="url("]{filter:invert(1) hue-rotate(180deg)}'

/** An HTML file this site serves, by its type or, for files typed as plain bytes, its name. */
export const isHtml = (f: Attachment) =>
  !!f.url?.startsWith('/') && (/^(text\/html|application\/xhtml\+xml)\b/i.test(f.type) || /\.x?html?$/i.test(f.name))

/** The text of an HTML file in the charset its type or `<meta>` names, UTF-8 when it names none. */
async function htmlText(res: Response): Promise<string> {
  const bytes = await res.arrayBuffer()
  const utf8 = new TextDecoder().decode(bytes)
  const named = /charset=["']?([\w.:-]+)/i.exec(res.headers.get('Content-Type') ?? '')?.[1] ?? /<meta[^>]+charset=["']?([\w.:-]+)/i.exec(utf8)?.[1]
  try {
    return named ? new TextDecoder(named).decode(bytes) : utf8
  } catch {
    return utf8
  }
}

/** An HTML file, cleaned like a mail and shown in the same frame instead of on this site's origin. */
export function HtmlFile({ file, onClose }: { file: Attachment | null; onClose: () => void }) {
  const [images, setImages] = useState(false)
  const [light, setLight] = useState(true)
  const html = useQuery({
    queryKey: ['mail-html', file?.url],
    enabled: !!file?.url,
    staleTime: Infinity,
    queryFn: async () => {
      const res = await fetch(`${file!.url}${file!.url!.includes('?') ? '&' : '?'}download=true`)
      if (!res.ok) throw new Error(`The file did not load (${res.status})`)
      return htmlText(res)
    },
  })
  const body = useMemo(() => html.data !== undefined && mailHtml(html.data, { images, collapse: false, styled: true }), [html.data, images])
  const btn = 'grid size-9 place-items-center rounded-full bg-white/10 text-white/85 hover:bg-white/20 hover:text-white'

  return (
    <DialogPrimitive.Root open={!!file} onOpenChange={(o) => !o && onClose()}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-50 bg-black/80" />
        <DialogPrimitive.Content aria-describedby={undefined} className="fixed inset-3 z-50 flex flex-col gap-2 outline-none md:inset-x-[10%]">
          <div className="flex items-center gap-2">
            <DialogPrimitive.Title className="min-w-0 flex-1 truncate text-sm text-white/85">{file?.name}</DialogPrimitive.Title>
            {body && body.blocked > 0 && (
              <button className={cn(btn, 'flex w-auto gap-1.5 px-3 text-xs')} onClick={() => setImages(true)}>
                <ImageOff className="size-3.5" /> Show images
              </button>
            )}
            <button className={btn} onClick={() => setLight(!light)} aria-label={light ? 'Dark' : 'Original colors'}>
              {light ? <Moon className="size-4" /> : <Sun className="size-4" />}
            </button>
            <a href={file?.url ?? undefined} download aria-label="Download" className={btn}>
              <Download className="size-4" />
            </a>
            <DialogPrimitive.Close aria-label="Close" className={btn}>
              <X className="size-4" />
            </DialogPrimitive.Close>
          </div>
          <div className={cn('tm-scroll min-h-0 flex-1 overflow-y-auto rounded-lg p-4', light ? 'bg-white' : 'bg-background')}>
            {html.isPending && <Loader2 className="mx-auto my-10 animate-spin text-muted-foreground" />}
            {html.isError && <ErrorView error={html.error} retry={() => void html.refetch()} />}
            {body && <MailFrame html={body.main + body.quoted} css={body.css} images={images} dark={!light} />}
          </div>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  )
}

/**
 * A mail body (already through mailHtml) in a sandboxed frame: the sender's CSS stays inside it, no scripts run
 * (no allow-scripts), and the CSP only lets in our attachment routes and data: images unless remote images are allowed.
 * The frame grows with its content.
 */
export function MailFrame({ html, css, images, dark }: { html: string; css: string; images: boolean; dark: boolean }) {
  const ref = useRef<HTMLIFrameElement>(null)
  const [height, setHeight] = useState(0)
  const doc = useMemo(() => {
    const remote = images ? ' https: http:' : ''
    const csp = `default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:${remote}; font-src data:${remote}`
    return (
      `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${csp}">` +
      `<base target="_blank"><style>${FRAME_BASE}${dark ? FRAME_DARK : ''}</style><style>${css}</style></head><body>${html}</body></html>`
    )
  }, [html, css, images, dark])

  const ro = useRef<ResizeObserver | null>(null)
  useEffect(() => () => ro.current?.disconnect(), [])
  const fit = () => {
    const d = ref.current?.contentDocument
    if (!d?.body) return
    const measure = () => {
      const sideways = d.documentElement.scrollWidth > d.documentElement.clientWidth ? 18 : 0
      setHeight(Math.ceil(d.body.getBoundingClientRect().height) + sideways)
    }
    ro.current?.disconnect()
    ro.current = new ResizeObserver(measure) // late images and a narrower pane change the height
    ro.current.observe(d.body)
    measure()
  }

  return (
    <iframe
      ref={ref}
      srcDoc={doc}
      sandbox="allow-same-origin allow-popups allow-popups-to-escape-sandbox"
      title="Mail"
      onLoad={fit}
      className="block w-full border-0"
      style={{ height: height || 24, colorScheme: 'light' }}
    />
  )
}

