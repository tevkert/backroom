import { FileText, X } from 'lucide-react'
import { useRef, useState } from 'react'
import type { AdminHints } from '../api/types'
import { Button } from './ui'
import { formatBytes } from './Value'
import { t } from '../i18n'

/**
 * An action's file input. It holds the chosen `File`s (one, or a list from
 * `x-admin.file.multiple`) in the form; the modal uploads them when it sends the request. The
 * browser's checks (`accept`, `max_size`, `max_files`) are hints only: the server decides.
 */
export function ActionFiles({ labelledBy, hints, value, disabled, nullable, onChange }: {
  /** The id of the field's label, which names the control. */
  labelledBy?: string
  hints: AdminHints
  value: unknown
  disabled: boolean
  nullable: boolean
  onChange: (value: unknown) => void
}) {
  const input = useRef<HTMLInputElement>(null)
  const [error, setError] = useState<string | null>(null)
  const multiple = Boolean(hints.file?.multiple)
  const max = hints.file?.max_files
  const files: File[] = Array.isArray(value) ? value.filter((item): item is File => item instanceof File) : value instanceof File ? [value] : []
  const accept = [...(hints.file?.accept ?? []), ...(hints.file?.extensions ?? []).map((extension) => `.${extension}`)].join(',')
  const full = multiple ? max !== undefined && files.length >= max : files.length > 0

  const pick = (picked: File[]) => {
    setError(null)
    const limit = hints.file?.max_size
    const large = limit !== undefined ? picked.find((file) => file.size > limit) : undefined
    if (large && limit !== undefined) return setError(t('form.file_too_large', { size: formatBytes(limit) }))
    if (!multiple) return onChange(picked[0])
    const next = [...files, ...picked]
    onChange(max !== undefined ? next.slice(0, max) : next)
  }
  const remove = (index: number) => {
    setError(null)
    if (!multiple) return onChange(nullable ? null : undefined)
    const next = files.filter((_, at) => at !== index)
    onChange(next.length ? next : nullable ? null : [])
  }

  return (
    <div data-action-files role="group" aria-labelledby={labelledBy} className="space-y-1.5">
      {files.length > 0 && (
        <ul className="space-y-1">
          {files.map((file, index) => (
            <li key={`${file.name}:${file.size}:${file.lastModified}:${index}`} data-file-chip className="flex h-9 items-center gap-2 rounded-md border px-2 text-sm">
              <FileText className="size-4 shrink-0 text-muted-foreground" />
              <span className="min-w-0 flex-1 truncate">{file.name}</span>
              <span className="shrink-0 text-xs text-muted-foreground">{formatBytes(file.size)}</span>
              {!disabled && (
                <Button size="sm" variant="ghost" aria-label={t('form.files_remove', { name: file.name })} onClick={() => remove(index)}>
                  <X className="size-4" />
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      <div className="flex items-center gap-2">
        {!disabled && (
          <>
            <input ref={input} type="file" hidden multiple={multiple} accept={accept || undefined} onChange={(event) => {
              const picked = Array.from(event.target.files ?? [])
              event.target.value = ''
              if (picked.length) pick(picked)
            }} />
            <Button size="sm" variant="outline" disabled={full} data-autofocus={full ? undefined : ''} onClick={() => input.current?.click()}>{t(multiple ? 'form.files_choose' : 'form.file_choose')}</Button>
          </>
        )}
        {multiple && <span className="text-xs text-muted-foreground">{t('form.files_count', { count: files.length, max: max ?? files.length })}</span>}
      </div>
      {error && <p className="text-xs font-medium text-critical">{error}</p>}
    </div>
  )
}
