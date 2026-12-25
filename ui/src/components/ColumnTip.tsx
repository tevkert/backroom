import { Info } from 'lucide-react'
import { useId, useRef, useState } from 'react'
import type { ResourceField } from '../api/types'
import { t } from '../i18n'
import { cn } from '../lib/utils'
import { Popover } from './ui'

/** The author's explanation of a column (`.tooltip(..)`), if it has one. */
export function columnTip(field: ResourceField): string | undefined {
  return field['x-admin']?.hints?.tooltip || undefined
}

/**
 * A column's explanation, beside its header's label (never inside the sort button), or beside a
 * phone card's label for the column (`className` shows it there only). A `title` alone reaches
 * neither a keyboard nor a touch screen, so the text is a focusable button's description, read out
 * when it takes focus, and opens in a popover on a click, a tap, Enter or Space. Its clicks, the
 * popover's included, stay here: a card row that opens its record never sees them.
 */
export function ColumnTip({ label, text, className }: { label: string; text: string; className?: string }) {
  const [open, setOpen] = useState(false)
  const button = useRef<HTMLButtonElement>(null)
  const id = useId()
  return (
    <span className={cn('inline-flex align-middle', className)} onClick={(event) => event.stopPropagation()} onAuxClick={(event) => event.stopPropagation()}>
      <button
        ref={button}
        type="button"
        data-column-tip=""
        aria-label={t('list.column_about', { label })}
        aria-describedby={id}
        aria-expanded={open}
        title={text}
        className="inline-flex size-6 shrink-0 items-center justify-center rounded align-middle text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        onClick={() => setOpen((was) => !was)}
      >
        <Info className="size-3.5" aria-hidden="true" />
      </button>
      <span id={id} className="sr-only">{text}</span>
      {open && button.current && (
        <Popover anchor={button.current} label={t('list.column_about', { label })} onClose={() => setOpen(false)} className="w-64 p-3 font-normal text-foreground">
          <p className="whitespace-pre-line break-words">{text}</p>
        </Popover>
      )}
    </span>
  )
}
