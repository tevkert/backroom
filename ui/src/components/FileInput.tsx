import { FileText, Loader2 } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { uploadFile, withIdentity } from '../api/client'
import type { AdminHints, FileValue } from '../api/types'
import { startWrite, writeCurrent } from '../lib/data'
import { now, usePendingFlag } from '../lib/pending'
import { cn } from '../lib/utils'
import { Button } from './ui'
import { FileThumb, type FileSource, fileUrl, formatBytes } from './Value'
import { t } from '../i18n'

/** What was uploaded in this form: its receipt's name and size, and an image's local preview. */
interface Chosen {
  upload: string
  name: string
  size: number
  preview: string | null
}

/**
 * A file field's control: one row of a fixed height (64 px for an image, 40 px
 * otherwise) in every state, the error line included. The value is unchanged (`undefined`, showing
 * the stored file), `{ upload }` after an upload, or `null` after Remove. The browser's checks
 * (`accept`, `max_size`) are hints only: the server decides.
 */
export function FileInput({ name, hints, value, base, slug, source, disabled, nullable, onChange, onUploading }: {
  name: string
  hints: AdminHints
  value: unknown
  /** The stored read value the form started from. */
  base: unknown
  /** The resource whose `POST /uploads` takes the file. */
  slug?: string
  source?: FileSource
  disabled: boolean
  nullable: boolean
  onChange: (value: unknown) => void
  /** Told +1 when an upload starts and -1 when it ends: the form's submit waits for 0. */
  onUploading: (delta: number) => void
}) {
  const image = Boolean(hints.file?.image)
  const input = useRef<HTMLInputElement>(null)
  const [since, setSince] = useState<number | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [chosen, setChosen] = useState<Chosen | null>(null)
  const flag = usePendingFlag(since !== null, since ?? undefined)
  // A preview is revoked when it is replaced and on unmount.
  useEffect(() => () => {
    if (chosen?.preview) URL.revokeObjectURL(chosen.preview)
  }, [chosen])

  const pick = async (file: File) => {
    setError(null)
    if (hints.file && file.size > hints.file.max_size) return setError(t('form.file_too_large', { size: formatBytes(hints.file.max_size) }))
    if (!slug) return
    // The upload's own ticket: a reply from an older session or a newer upload is dropped.
    const ticket = startWrite(`upload:${slug}:${name}`)
    setSince(now())
    onUploading(1)
    try {
      const receipt = await uploadFile(slug, name, file)
      if (!writeCurrent(ticket, [])) return
      setChosen({ upload: receipt.upload, name: receipt.name ?? file.name, size: receipt.size ?? file.size, preview: image ? URL.createObjectURL(file) : null })
      onChange({ upload: receipt.upload })
    } catch (reason) {
      if (writeCurrent(ticket, [])) setError((reason as Error).message)
    } finally {
      setSince(null)
      onUploading(-1)
    }
  }

  const uploaded = typeof value === 'object' && value !== null && 'upload' in value && chosen?.upload === (value as { upload: unknown }).upload ? chosen : null
  // Reset puts the starting value back, so the form counts no change.
  const unchanged = value === undefined || value === base
  const stored = unchanged && typeof base === 'object' && base !== null ? (base as FileValue) : null
  // "Removed" only for a file this form is taking away; a record that never had one just has none.
  const shownName = uploaded?.name ?? stored?.name ?? (value === null && base !== null && base !== undefined ? t('form.no_file_removed') : typeof value === 'object' && value ? t('form.new_file') : t('form.no_file'))
  const size = uploaded?.size ?? stored?.size
  const src = uploaded?.preview ?? (stored && image ? withIdentity(stored.url) ?? (source ? fileUrl(source, name, stored.version) : null) : null)
  const accept = [...(hints.file?.accept ?? []), ...(hints.file?.extensions ?? []).map((extension) => `.${extension}`)].join(',')
  return (
    <div data-file-input role="group" aria-label={name} className={cn('flex items-center gap-3 overflow-hidden rounded-md border px-2', image ? 'h-16' : 'h-10')}>
      {image ? <FileThumb src={src} alt={shownName} size={48} /> : <FileText className="size-4 shrink-0 text-muted-foreground" />}
      <div className="min-w-0 flex-1 leading-tight">
        <div className={cn('truncate text-sm', !uploaded && !stored && 'text-muted-foreground')}>{shownName}</div>
        {(error || size !== undefined) && <div className={cn('truncate text-xs', error ? 'font-medium text-critical' : 'text-muted-foreground')}>{error ?? formatBytes(size)}</div>}
      </div>
      {flag === 'shown' && <Loader2 aria-label={t('form.uploading')} className="size-4 shrink-0 animate-spin text-muted-foreground" />}
      {!disabled && (
        <div className="flex shrink-0 gap-1">
          <input ref={input} type="file" hidden accept={accept || undefined} onChange={(event) => {
            const file = event.target.files?.[0]
            event.target.value = ''
            if (file) void pick(file)
          }} />
          <Button size="sm" variant="outline" disabled={since !== null} onClick={() => input.current?.click()}>{uploaded || stored ? t('form.replace_file') : t('form.upload_file')}</Button>
          {nullable && value !== null && (uploaded || stored) && <Button size="sm" variant="ghost" onClick={() => onChange(null)}>{t('form.remove_file')}</Button>}
          {!unchanged && <Button size="sm" variant="ghost" onClick={() => onChange(base)}>{t('form.reset_file')}</Button>}
        </div>
      )}
    </div>
  )
}
