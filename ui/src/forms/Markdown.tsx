import { useContext, useState } from 'react'
import { KeepReadable, readableProps, tabArrowKeys, useFieldState } from '../components/ui'
import { renderMarkdown } from '../lib/markdown'
import { cn } from '../lib/utils'
import { t } from '../i18n'

/**
 * Write / Preview in one box of fixed height (`h-48`, resizable vertically). Preview
 * renders into the same box, which scrolls, so switching never changes its height.
 */
export function MarkdownEditor({ value, disabled, placeholder, labelledBy, onChange }: { value: string; disabled: boolean; placeholder?: string; labelledBy?: string; onChange: (text: string) => void }) {
  const [preview, setPreview] = useState(false)
  const field = useFieldState({})
  const keepReadable = useContext(KeepReadable)
  const invalid = Boolean(field['aria-invalid'])
  const readable: { disabled?: boolean; readOnly?: boolean; 'aria-readonly'?: boolean } = readableProps(keepReadable, { disabled })
  return (
    <div className={cn('overflow-hidden rounded-md border border-input focus-within:border-ring focus-within:ring-3 focus-within:ring-ring/20', invalid && 'border-critical')}>
      <div role="tablist" aria-label={t('form.markdown')} onKeyDown={tabArrowKeys} className="flex gap-1 border-b bg-muted/40 px-1.5 py-1">
        {[t('form.markdown_write'), t('form.markdown_preview')].map((label, index) => (
          <button key={label} type="button" role="tab" aria-selected={preview === Boolean(index)} tabIndex={preview === Boolean(index) ? 0 : -1} onClick={() => setPreview(Boolean(index))} className={cn('rounded px-2 py-0.5 text-xs font-medium text-muted-foreground', preview === Boolean(index) && 'bg-surface text-foreground shadow-xs')}>
            {label}
          </button>
        ))}
      </div>
      <div className="h-48 resize-y overflow-auto">
        {preview ? (
          <div className="p-3 text-sm">{renderMarkdown(value)}</div>
        ) : (
          <textarea aria-labelledby={labelledBy} {...field} className={cn('block size-full resize-none bg-transparent p-3 text-sm outline-none', readable['aria-readonly'] === true && 'bg-muted')} {...readable} placeholder={placeholder} value={value} onChange={(event) => onChange(event.target.value)} />
        )}
      </div>
    </div>
  )
}
