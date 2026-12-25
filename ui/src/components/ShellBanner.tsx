import { X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { bootstrap, identityHeaders, panelId, sameTag } from '../api/client'
import type { Banner } from '../api/types'
import { t } from '../i18n'
import { renderMarkdown } from '../lib/markdown'
import { cn } from '../lib/utils'
import { toneClasses } from './ui'

/** Tab focus refetches the banner at most this often. */
const REFRESH_MS = 60_000
/** The dismissed ids kept per panel and identity. */
const KEEP = 20

const storageKey = () => `backroom:${panelId()}:banner:${bootstrap.identity ?? ''}`

function dismissedIds(): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(storageKey()) ?? '[]')
    return Array.isArray(stored) ? stored.filter((id): id is string => typeof id === 'string') : []
  } catch {
    return []
  }
}

function remember(id: string) {
  try {
    localStorage.setItem(storageKey(), JSON.stringify([...dismissedIds().filter((kept) => kept !== id), id].slice(-KEEP)))
  } catch {
    // Storage is a convenience: the banner still closes for this page.
  }
}

/**
 * The last reply, kept with its ETag for the page's lifetime: a remounted banner revalidates with
 * it, and a `304` reuses its body. (The page's identity never changes: a new one reloads the page.)
 */
let held: { etag: string | null; banner: Banner | null; at: number } | null = null
/**
 * The page arrives with its first banner, so the first frame shows it: one that arrived after the
 * page painted would push everything below it down. The first mount trusts it without a read.
 */
let fromPage = false

const TONES: readonly Banner['tone'][] = ['neutral', 'positive', 'info', 'warning', 'critical']

/** Seeds `held` from the page's bootstrap, once. */
function seedFromPage() {
  const first = bootstrap.banner
  if (held || !first || typeof first.body !== 'object' || first.body === null) return
  held = { etag: typeof first.etag === 'string' ? first.etag : null, banner: bannerOf((first.body as { banner?: unknown }).banner), at: Date.now() }
  fromPage = true
}

/** The reply's banner, checked field by field: anything malformed is dropped, never rendered. */
function bannerOf(value: unknown): Banner | null {
  if (typeof value !== 'object' || value === null) return null
  const raw = value as Record<string, unknown>
  if (typeof raw.id !== 'string' || typeof raw.message !== 'string') return null
  const link = raw.link as Record<string, unknown> | null | undefined
  return {
    id: raw.id,
    message: raw.message,
    tone: TONES.includes(raw.tone as Banner['tone']) ? (raw.tone as Banner['tone']) : 'neutral',
    link: typeof link === 'object' && link !== null && typeof link.label === 'string' && typeof link.href === 'string' ? { label: link.label, href: link.href } : null,
    dismissible: raw.dismissible === true,
  }
}

/**
 * The panel's banner, from `GET /banner` (never `/schema`): read on mount and when the
 * tab comes back after a minute, with its own ETag, in React state only, so a new banner never
 * bumps the cache's generation or touches a form. A dismissal is remembered per panel and identity.
 */
export function ShellBanner() {
  seedFromPage()
  const [banner, setBanner] = useState<Banner | null>(() => held?.banner ?? null)
  const [dismissed, setDismissed] = useState<string[]>(dismissedIds)
  useEffect(() => {
    let alive = true
    let controller: AbortController | null = null
    const load = async () => {
      const etag = held?.etag ?? null
      if (held) held.at = Date.now()
      else held = { etag: null, banner: null, at: Date.now() }
      controller?.abort()
      controller = new AbortController()
      try {
        const signal = controller.signal
        const read = (tag: string | null) =>
          fetch(`${bootstrap.apiBase}/banner`, {
            credentials: 'same-origin',
            headers: { Accept: 'application/json', ...identityHeaders(), ...(tag ? { 'If-None-Match': tag } : {}) },
            // Past the browser's HTTP cache: this component validates its banner itself.
            cache: 'no-store',
            signal,
          })
        let response = await read(etag)
        if (!alive) return
        if (response.status === 304) {
          // Only a 304 naming the held tag keeps the held banner (`sameTag`); any other is read once
          // more without a tag, and a 304 to that read clears the banner below.
          if (sameTag(response.headers.get('etag'), etag)) {
            setBanner(held?.banner ?? null)
            return
          }
          response = await read(null)
          if (!alive) return
        }
        if (!response.ok) {
          held = { etag: null, banner: null, at: Date.now() }
          setBanner(null)
          return
        }
        const body = await response.json()
        if (!alive) return
        const next = bannerOf(body?.banner)
        held = { etag: response.headers.get('etag'), banner: next, at: Date.now() }
        setBanner(next)
      } catch {
        // Offline or replaced: the banner shown stays.
      }
    }
    // The page's own banner is as fresh as the page: the next mount, or a focus a minute on, reads.
    if (fromPage) fromPage = false
    else void load()
    const onVisible = () => {
      if (document.visibilityState === 'visible' && Date.now() - (held?.at ?? 0) >= REFRESH_MS) void load()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      alive = false
      controller?.abort()
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [])
  if (!banner || (banner.dismissible && dismissed.includes(banner.id))) return null
  const external = banner.link !== null && /^https?:\/\//i.test(banner.link.href)
  return (
    <div role="status" data-banner={banner.id} className={cn('mb-4 flex items-start gap-3 rounded-lg px-3.5 py-2.5 text-sm ring-1 ring-inset', toneClasses[banner.tone] ?? toneClasses.neutral)}>
      <div data-markdown className="min-w-0 flex-1 space-y-1 text-foreground/90">{renderMarkdown(banner.message)}</div>
      {banner.link && (
        <a href={banner.link.href} className="shrink-0 font-medium underline underline-offset-2" {...(external ? { target: '_blank', rel: 'noopener noreferrer' } : {})}>
          {banner.link.label}
        </a>
      )}
      {banner.dismissible && (
        <button
          type="button"
          aria-label={t('shell.dismiss')}
          onClick={() => {
            remember(banner.id)
            setDismissed((now) => [...now.filter((id) => id !== banner.id), banner.id])
          }}
          className="-m-0.5 shrink-0 rounded-md p-0.5 opacity-70 hover:opacity-100"
        >
          <X className="size-4" />
        </button>
      )}
    </div>
  )
}
