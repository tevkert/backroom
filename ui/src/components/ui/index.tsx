import { cva, type VariantProps } from 'class-variance-authority'
import { AlertTriangle, Check, CheckCircle2, ChevronDown, ExternalLink, Info, Loader2, X, XCircle } from 'lucide-react'
import { cloneElement, type ComponentProps, createContext, useContext, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type ReactElement, type ReactNode, type RefObject, useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { cn, initials, type Tone } from '../../lib/utils'
import { Link } from '../../router'
import { t } from '../../i18n'
import { composedContains, deepActiveElement, ELEMENT_MARK, focusInto, tabStops, trapTarget } from '../../extensions/focus'
import { contains, type Landmark, scope, target } from '../../lib/landmarks'

export const buttonVariants = cva(
  'inline-flex shrink-0 items-center justify-center gap-1.5 whitespace-nowrap rounded-md text-sm font-medium transition-[color,background-color,border-color,box-shadow] outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:cursor-not-allowed disabled:opacity-50 [&_svg]:size-4 [&_svg]:shrink-0',
  {
    variants: {
      variant: {
        default: 'bg-brand text-brand-foreground shadow-xs hover:bg-brand/90',
        outline: 'border border-input bg-surface shadow-xs hover:bg-muted',
        ghost: 'text-muted-foreground hover:bg-muted hover:text-foreground',
        destructive: 'bg-critical text-white shadow-xs hover:bg-critical/90 dark:text-background',
        positive: 'bg-positive text-white shadow-xs hover:bg-positive/90 dark:text-background',
      },
      size: { default: 'h-8 px-3', sm: 'h-7 px-2.5 text-[13px]', icon: 'size-8' },
    },
    defaultVariants: { variant: 'default', size: 'default' },
  },
)

export function Button({ className, variant, size, ...props }: ComponentProps<'button'> & VariantProps<typeof buttonVariants>) {
  return <button type="button" className={cn(buttonVariants({ variant, size }), className)} {...props} />
}

export const fieldClass = 'w-full rounded-md border border-input bg-surface text-sm shadow-xs outline-none transition-[border-color,box-shadow] placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/20 disabled:cursor-not-allowed disabled:bg-muted disabled:opacity-70 aria-invalid:border-critical aria-invalid:ring-critical/20'

/**
 * Set around a form that can't be saved in this session (viewing as someone, read-only): its
 * disabled text fields show as read-only instead, so their values can still be focused, selected
 * and read out. A control that has no read-only state (a select, a checkbox, a picker) stays
 * disabled.
 */
export const KeepReadable = createContext(false)

/**
 * Whether this session may not write (viewing as someone, read-only). Dialogs read it: a create
 * dialog's form shows read-only, and a writing action's dialog says why it can't run.
 */
export const ReadOnlySession = createContext(false)

/** The input types a browser honours `readonly` on. */
const READABLE_TYPES = new Set([undefined, 'text', 'search', 'url', 'tel', 'email', 'password', 'number', 'date', 'month', 'week', 'time', 'datetime-local'])

/**
 * A field's main text control's props under [`KeepReadable`]: `disabled` becomes `readOnly` (and
 * `aria-readonly`). A control with its own `aria-label` (a search box inside a field) is left as is.
 */
export function readableProps<P extends { disabled?: boolean; readOnly?: boolean; type?: string; 'aria-label'?: string }>(keep: boolean, props: P): P {
  if (!keep || !props.disabled || props['aria-label'] !== undefined || !READABLE_TYPES.has(props.type)) return props
  return { ...props, disabled: false, readOnly: true, 'aria-readonly': true }
}

/**
 * A form field's state for its main control: whether it is invalid, the ids of its help and error
 * text, and whether it is required. A control with its own `aria-label` (a search box or a key
 * inside the field) is not the field's main control and ignores it.
 */
export interface FieldStateValue {
  /** The id of the field's heading, which names the control without its help or error text. */
  labelledBy?: string
  invalid?: boolean
  describedBy?: string
  required?: boolean
}
export const FieldState = createContext<FieldStateValue>({})

/** The ARIA attributes a field's main control takes from `FieldState`. */
export function useFieldState(props: { 'aria-label'?: string; 'aria-labelledby'?: string }) {
  const state = useContext(FieldState)
  if (props['aria-label'] !== undefined) return {}
  return {
    'aria-labelledby': state.labelledBy || undefined,
    'aria-invalid': state.invalid || undefined,
    'aria-describedby': state.describedBy || undefined,
    'aria-required': state.required || undefined,
  }
}

/**
 * A text input, with an icon at its start when given. With `onClear` it is a search box: a small ×
 * at its end, shown while it holds text, clears it and puts focus back in it.
 */
export function Input({ className, icon, onClear, ref, ...given }: ComponentProps<'input'> & { icon?: ReactNode; onClear?: () => void }) {
  const props = readableProps(useContext(KeepReadable), given)
  // A read-only field wears a disabled one's background, so it doesn't look editable.
  const muted = props['aria-readonly'] === true && 'bg-muted'
  const field = useFieldState(props)
  const own = useRef<HTMLInputElement | null>(null)
  const setRef = useCallback((node: HTMLInputElement | null) => {
    own.current = node
    if (typeof ref === 'function') ref(node)
    else if (ref) ref.current = node
  }, [ref])
  const clear = onClear && props.value !== undefined && props.value !== '' && <ClearButton input={own} onClear={onClear} />
  if (!icon && !onClear) return <input ref={ref} className={cn(fieldClass, 'h-8 px-3', className, muted)} {...field} {...props} />
  if (!icon) {
    return (
      <div className="relative">
        <input ref={setRef} className={cn(fieldClass, 'h-8 px-3', className, 'pr-8', muted)} {...field} {...props} />
        {clear}
      </div>
    )
  }
  return (
    <div className={cn('relative', className)}>
      <span className="pointer-events-none absolute inset-y-0 left-2.5 flex items-center text-muted-foreground [&_svg]:size-4">{icon}</span>
      <input ref={setRef} className={cn(fieldClass, 'h-8 pl-8.5', onClear ? 'pr-8' : 'pr-3', muted)} {...field} {...props} />
      {clear}
    </div>
  )
}

/**
 * The × at a search box's end: clears it and puts focus back in it. It is not a Tab stop (the box
 * is one; selecting its text and deleting does the same), and a press never takes focus from the box.
 */
export function ClearButton({ input, onClear, className }: { input: RefObject<HTMLInputElement | null>; onClear: () => void; className?: string }) {
  return (
    <button
      type="button"
      tabIndex={-1}
      aria-label={t('form.clear_search')}
      data-clear-search
      onMouseDown={(event) => event.preventDefault()}
      onClick={() => {
        onClear()
        input.current?.focus()
      }}
      className={cn('absolute top-1/2 right-1 inline-flex size-6 -translate-y-1/2 items-center justify-center rounded text-muted-foreground outline-none hover:bg-muted hover:text-foreground', className)}
    >
      <X aria-hidden className="size-3.5" />
    </button>
  )
}

export function Textarea({ className, ...given }: ComponentProps<'textarea'>) {
  const props = readableProps(useContext(KeepReadable), given)
  const field = useFieldState(props)
  return <textarea className={cn(fieldClass, 'min-h-24 px-3 py-2 leading-relaxed', className, props['aria-readonly'] === true && 'bg-muted')} {...field} {...props} />
}

export function Select({ className, ...props }: ComponentProps<'select'>) {
  const field = useFieldState(props)
  return (
    <div className={cn('relative', className)}>
      <select className={cn(fieldClass, 'h-8 appearance-none pr-8 pl-3')} {...field} {...props} />
      <ChevronDown className="pointer-events-none absolute top-1/2 right-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
    </div>
  )
}

export function Checkbox({ className, ...props }: Omit<ComponentProps<'input'>, 'type'>) {
  return <input type="checkbox" className={cn('size-4 rounded border-input accent-brand', className)} {...props} />
}

export const toneClasses: Record<Tone, string> = {
  neutral: 'bg-muted text-muted-foreground ring-border',
  positive: 'bg-positive-soft text-positive ring-positive/20',
  warning: 'bg-warning-soft text-warning ring-warning/25',
  critical: 'bg-critical-soft text-critical ring-critical/20',
  info: 'bg-info-soft text-info ring-info/20',
}

const dotClasses: Record<Tone, string> = {
  neutral: 'bg-muted-foreground/60',
  positive: 'bg-positive',
  warning: 'bg-warning',
  critical: 'bg-critical',
  info: 'bg-info',
}

export function Badge({ className, tone = 'neutral', dot, children, ...props }: ComponentProps<'span'> & { tone?: Tone; dot?: boolean }) {
  return (
    <span className={cn('inline-flex items-center gap-1.5 rounded-md px-1.5 py-0.5 text-xs font-medium whitespace-nowrap ring-1 ring-inset', toneClasses[tone], className)} {...props}>
      {dot && <span className={cn('size-1.5 rounded-full', dotClasses[tone])} />}
      {children}
    </span>
  )
}

/** A tone's dot; with `label`, it names its tone (as text for assistive technology and a tooltip). */
export function Dot({ tone = 'neutral', className, label }: { tone?: Tone; className?: string; label?: boolean }) {
  const name = label ? t(`tone.${tone}`) : undefined
  return <span role={name ? 'img' : undefined} aria-label={name} title={name} className={cn('inline-block size-2 rounded-full', dotClasses[tone], className)} />
}

export function Card({ className, ...props }: ComponentProps<'div'>) {
  return <div className={cn('rounded-lg border bg-surface', className)} {...props} />
}

/** A card's title row; its title is a level-2 heading (under the page's `h1`) unless `level` says otherwise. */
export function CardHeader({ title, description, actions, className, level = 2 }: { title: ReactNode; description?: ReactNode; actions?: ReactNode; className?: string; level?: 2 | 3 }) {
  const Heading = level === 3 ? 'h3' : 'h2'
  return (
    <div className={cn('flex items-start justify-between gap-3 border-b px-5 py-3.5', className)}>
      <div className="min-w-0">
        <Heading className="text-sm font-semibold">{title}</Heading>
        {description && <p className="mt-0.5 text-xs text-muted-foreground">{description}</p>}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
    </div>
  )
}

export const alertIcons = { neutral: Info, info: Info, positive: CheckCircle2, warning: AlertTriangle, critical: XCircle }

export function Alert({ tone = 'neutral', title, children, className, ...props }: Pick<ComponentProps<'div'>, 'ref' | 'tabIndex'> & { tone?: Tone; title?: ReactNode; children?: ReactNode; className?: string }) {
  const Icon = alertIcons[tone]
  return (
    <div role="alert" {...props} className={cn('flex gap-2.5 rounded-lg px-3.5 py-3 text-sm ring-1 ring-inset', toneClasses[tone], className)}>
      <Icon className="mt-0.5 size-4 shrink-0" />
      <div className="min-w-0 space-y-1">
        {title && <p className="font-medium">{title}</p>}
        {children && <div className={cn(title && 'text-foreground/80')}>{children}</div>}
      </div>
    </div>
  )
}

/**
 * A modal surface's focus and keys while `open`: focus moves into `panel` (its first field, else its
 * first stop), Tab wraps inside it, Escape calls `onClose`, the app behind it is inert, and focus
 * returns where it was on close. The topmost open one handles the keys.
 */
export function useModal(panel: RefObject<HTMLElement | null>, open: boolean, onClose: () => void) {
  const close = useRef(onClose)
  close.current = onClose
  useEffect(() => {
    const current = panel.current
    if (!open || !current) return
    // Through shadow roots, so focus returns to an element's own control.
    const previous = deepActiveElement() as HTMLElement | null
    // If that control is gone when the dialog closes (an element re-rendered its
    // shadow root), focus goes to the document's active element then, its shadow host.
    const outer = document.activeElement as HTMLElement | null
    // An extension element counts as a control; focus goes into it, through its shadow root.
    // Whether focus landed (a control can refuse it, as an element's closed root can).
    const into = (control: HTMLElement) => (control.hasAttribute(ELEMENT_MARK) ? focusInto(control) : (control.focus(), deepActiveElement() === control))
    // From the stop at (or first inside) `from`, in the direction `step`: the first stop that takes
    // focus; past the last, the panel.
    const move = (from: Element | null, step: number) => {
      const stops = tabStops(current)
      for (let at = from ? stops.findIndex((stop) => composedContains(from, stop)) : -1; ; at += step) {
        if (!stops[at]) return current.focus()
        if (into(stops[at])) return
      }
    }
    move(current.querySelector(`input:not([type=hidden]):not([hidden]), textarea, select, button[data-autofocus], [${ELEMENT_MARK}]`), 1)
    openDialogs.push(current)
    setBackgroundInert(true)
    const onKey = (event: KeyboardEvent) => {
      if (openDialogs.at(-1) !== current) return
      if (event.key === 'Escape') {
        event.preventDefault()
        close.current()
      } else if (event.key === 'Tab') {
        // The tab order through open shadow roots; wrap only from the real first or last stop.
        const target = trapTarget(current, deepActiveElement(), event.shiftKey)
        if (target) {
          event.preventDefault()
          // A stop that takes no focus passes the Tab on, in its direction.
          move(target, event.shiftKey ? -1 : 1)
        }
      }
    }
    document.addEventListener('keydown', onKey)
    const overflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    return () => {
      document.removeEventListener('keydown', onKey)
      document.body.style.overflow = overflow
      openDialogs.splice(openDialogs.indexOf(current), 1)
      setBackgroundInert(openDialogs.length > 0)
      const back = previous?.isConnected ? previous : outer
      // A control disabled meanwhile takes no focus: what it sits in does, not the top of the page.
      ;((back as HTMLButtonElement | null)?.disabled ? back!.closest<HTMLElement>('[tabindex="-1"]') : back)?.focus?.()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open])
  return close
}

/** Whether a modal surface (a dialog, a sheet, the mobile menu) is open. */
export function modalOpen(): boolean {
  return openDialogs.length > 0
}

/** A modal dialog: Escape and the backdrop close it; focus moves into it and returns on close. */
export function Dialog({ open, onClose, title, description, children, footer, plainFooter = false, toolbar, size = 'md', placement = 'center', full = false, scrollFocusable = false }: {
  open: boolean
  onClose: () => void
  title: ReactNode
  description?: ReactNode
  children?: ReactNode
  footer?: ReactNode
  /** Keep the footer on the dialog's own surface without a tinted strip (e.g. a floating composer). */
  plainFooter?: boolean
  /** A row under the title that stays put while the body scrolls (a search box, a back button). */
  toolbar?: ReactNode
  /** `sheet` slides in from the right at full height. */
  size?: 'sm' | 'md' | 'lg' | 'sheet'
  /**
   * `top` pins the dialog's top edge a fixed way down the screen, for one whose height follows what
   * is typed (the search palette): centred, its input would move with every keystroke. `bottom` is
   * a phone's sheet: full width along the bottom edge at every size, so a thumb reaches its rows.
   */
  placement?: 'center' | 'top' | 'bottom'
  /**
   * A `bottom` sheet as tall as the screen allows, for content that grows as it is searched; a
   * `sheet` whose footer stays at its bottom edge.
   */
  full?: boolean
  /** Make the scroll body keyboard-focusable when content may overflow without focusable controls inside. */
  scrollFocusable?: boolean
}) {
  const panel = useRef<HTMLDivElement>(null)
  const titleId = useId()
  const close = useModal(panel, open, onClose)
  if (!open) return null
  const widths = { sm: 'max-w-md', md: 'max-w-lg', lg: 'max-w-2xl', sheet: 'max-w-xl' }
  const sheet = size === 'sheet'
  const bottom = !sheet && placement === 'bottom'
  return createPortal(
    <div
      data-placement={sheet ? undefined : placement}
      className={cn(
        'fixed inset-0 z-50 flex',
        sheet ? 'items-stretch justify-end' : placement === 'top' ? 'items-start justify-center px-3 pt-[10vh] sm:px-6 sm:pt-[14vh]' : bottom ? 'items-end justify-center' : 'items-end justify-center p-0 sm:items-center sm:p-6',
      )}
    >
      <div className="absolute inset-0 bg-black/50 backdrop-blur-[2px] animate-[fade-in_120ms_ease-out]" onClick={() => close.current()} />
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        {...scope('dialog')}
        aria-labelledby={titleId}
        aria-describedby={description ? `${titleId}-description` : undefined}
        tabIndex={-1}
        className={cn(
          'relative flex w-full flex-col border bg-surface shadow-2xl outline-none',
          sheet
            ? 'h-full rounded-none sm:rounded-l-xl animate-[sheet-in_200ms_ease-out]'
            : placement === 'top'
              ? 'max-h-[80vh] rounded-xl animate-[toast-in_140ms_ease-out]'
              : bottom
                ? cn('rounded-t-xl border-b-0 animate-[sheet-up_180ms_ease-out]', full ? 'h-[calc(100dvh-1.5rem)]' : 'max-h-[85dvh]')
                : 'max-h-[90vh] rounded-t-xl sm:rounded-xl animate-[toast-in_140ms_ease-out]',
          bottom ? undefined : widths[size],
        )}
      >
        <div className={cn('flex items-start justify-between gap-4 px-5 pt-5 pb-3', sheet && 'border-b')}>
          <div className="min-w-0">
            <h2 id={titleId} className="text-base font-semibold">{title}</h2>
            {description && <p id={`${titleId}-description`} className="mt-1 text-sm text-muted-foreground">{description}</p>}
          </div>
          <Button variant="ghost" size="icon" onClick={() => close.current()} aria-label={t('shell.close')} className="-mt-1 -mr-2"><X /></Button>
        </div>
        {toolbar && <div className="shrink-0 px-5 pb-3">{toolbar}</div>}
        <div tabIndex={scrollFocusable ? 0 : undefined} className={cn('overflow-y-auto px-5 pb-5', sheet && 'pt-4', scrollFocusable && 'outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset', (bottom || full) && 'min-h-0 flex-1')}>{children}</div>
        {footer && (
          <div
            className={cn(
              plainFooter
                ? 'flex flex-wrap justify-end gap-2 bg-surface px-5 pt-2 pb-4'
                : 'flex flex-wrap justify-end gap-2 border-t bg-muted/40 px-5 py-3',
              sheet ? 'sm:rounded-bl-xl' : !bottom && 'sm:rounded-b-xl',
              (sheet || bottom) && (plainFooter ? 'pb-[max(1rem,env(safe-area-inset-bottom))]' : 'pb-[max(0.75rem,env(safe-area-inset-bottom))]'),
            )}
          >
            {footer}
          </div>
        )}
      </div>
    </div>,
    document.body,
  )
}

const openDialogs: HTMLElement[] = []

/** While a dialog is open, the app behind it can't be focused or clicked. */
function setBackgroundInert(inert: boolean) {
  const root = document.getElementById('root')
  if (root) root.inert = inert
}

/** A menu item's badge, drawn like a nav badge (no tone: warning). */
export interface MenuBadge {
  text: string
  tone?: string
  /** Its `aria-label`, such as "12 unpaid orders". */
  label?: string
}

export interface MenuItem {
  label: string
  icon?: ReactNode
  /** Called on choosing an item without a link. */
  onSelect?: () => void
  destructive?: boolean
  /**
   * Shown but not chosen: it stays in the arrow keys' order (`aria-disabled`), so a screen reader
   * reaches it and its `hint`, and choosing it does nothing.
   */
  disabled?: boolean
  /** A muted second line under the label, also the item's `aria-description` (why it's disabled). */
  hint?: string
  /** A choice of one among the menu's values: `menuitemradio`, `aria-checked` on the current one. */
  checked?: boolean
  /** A link item is a real anchor (middle-click and "open in new tab" work). */
  href?: string
  /** Opens in a new tab, `rel="noopener noreferrer"`. */
  external?: boolean
  /** A panel route, rendered as the router's `Link`. */
  spa?: string | null
  /** Shown at the end of the row. */
  badge?: MenuBadge
  /** The current page (`aria-current="page"`). */
  active?: boolean
  /** Opens in a new tab, with the "Opens in a new tab" hint. */
  newTab?: boolean
  /** The item's landmark; the trigger lists it in its contains attribute. */
  target?: Landmark
}

/** A nav or menu badge's classes by tone; no tone is warning. */
export function badgeToneClass(tone: string | undefined): string {
  return !tone || tone === 'warning' ? 'bg-warning-soft text-warning'
    : tone === 'critical' ? 'bg-critical-soft text-critical'
      : tone === 'info' ? 'bg-info-soft text-info'
        : tone === 'positive' ? 'bg-positive-soft text-positive'
          : 'bg-muted text-muted-foreground'
}

type Trigger = ReactElement<ComponentProps<'button'>>

const LANDMARKS = 'header, nav, main, aside, footer, [role=banner], [role=navigation], [role=main], [role=complementary], [role=contentinfo], [role=dialog], [role=alertdialog]'

/** Whether a fixed box inside `element` is placed against the viewport (no ancestor makes its own containing block). */
function fixedAgainstViewport(element: Element): boolean {
  for (let node: Element | null = element; node && node !== document.documentElement; node = node.parentElement) {
    const style = getComputedStyle(node)
    const set = (value: string | undefined) => Boolean(value) && value !== 'none' && value !== 'normal' && value !== 'auto'
    if (set(style.transform) || set(style.filter) || set(style.backdropFilter) || set(style.perspective) || set(style.containerType)) return false
    if (/paint|layout|strict|content/.test(style.contain ?? '') || /transform|filter|perspective/.test(style.willChange ?? '')) return false
  }
  return true
}

/**
 * Where a menu opened from `trigger` renders: inside the trigger's landmark (the header, the main
 * region, a dialog), so its content is in a landmark too, unless something there would move a fixed
 * box; else at the end of <body>.
 */
function menuHost(trigger: Element | null): Element {
  const landmark = trigger?.closest(LANDMARKS)
  return landmark && fixedAgainstViewport(landmark) ? landmark : document.body
}

const MENU_BOX = 'z-[55] min-w-44 overflow-y-auto overscroll-contain rounded-lg border bg-surface p-1 shadow-lg animate-[fade-in_100ms_ease-out]'

/** How far a popover keeps from the window's edges. */
const EDGE = 8

/**
 * Where a popover opened from a trigger at `rect` fits: below unless `up`, or unless less than
 * `wanted` px are left below and more above; `room` is the height it may take there (its max-height,
 * so a long menu scrolls inside the window instead of running past its bottom).
 */
export function popoverRoom(rect: { top: number; bottom: number }, { up = false, wanted = 240, gap = 4 } = {}): { above: boolean; room: number } {
  const below = window.innerHeight - rect.bottom - gap - EDGE
  const overhead = rect.top - gap - EDGE
  const above = up || (below < wanted && overhead > below)
  return { above, room: Math.max(96, Math.floor(above ? overhead : below)) }
}

/** Why a popover closed: Escape keeps what was typed but not yet applied; every other way applies it. */
export type PopoverClose = 'escape' | 'outside' | 'tab' | 'scroll' | 'resize'

/**
 * A non-modal popover portalled to the body under `anchor`. It opens at the anchor's start edge,
 * kept inside the window, and follows that edge while it is open: a trigger that widens as a value
 * is picked never moves it sideways, while an anchor pushed along by a new chip takes it along.
 * Escape, a click outside, Tab past either end, scrolling the page or resizing the window close it;
 * Escape and Tab give focus back to the anchor (its first button when the anchor is a group). Focus
 * moves in on open: `[data-autofocus]`, else the first field, else the first control.
 */
export function Popover({ anchor, label, onClose, children, className, focusBack }: {
  anchor: HTMLElement
  label: string
  onClose: (reason: PopoverClose) => void
  children: ReactNode
  /** The box's width and padding (`w-72 p-3` unless given). */
  className?: string
  /** Where focus returns on Escape or Tab (the anchor itself unless given). */
  focusBack?: () => HTMLElement | null | undefined
}) {
  const box = useRef<HTMLDivElement>(null)
  const latest = useRef({ onClose, focusBack })
  latest.current = { onClose, focusBack }
  // Above or below is chosen once, on open; the box then follows its anchor's place.
  const [above] = useState(() => popoverRoom(anchor.getBoundingClientRect(), { wanted: 280 }).above)
  const [position, setPosition] = useState<CSSProperties>(() => {
    const rect = anchor.getBoundingClientRect()
    const { room } = popoverRoom(rect, { wanted: 280 })
    return { position: 'fixed', left: Math.max(EDGE, rect.left), maxHeight: room, ...(above ? { bottom: window.innerHeight - rect.top + 4 } : { top: rect.bottom + 4 }), visibility: 'hidden' }
  })
  useLayoutEffect(() => {
    // The start edge, clamped so the whole box stays inside the window. Measured on open, and again
    // after any render that moved the anchor (a chip added before "+ Filter" pushes it along).
    const node = box.current
    if (!node || !anchor.isConnected) return
    const rect = anchor.getBoundingClientRect()
    const left = Math.max(EDGE, Math.min(rect.left, window.innerWidth - node.offsetWidth - EDGE))
    const vertical = above ? { bottom: window.innerHeight - rect.top + 4 } : { top: rect.bottom + 4 }
    const moved = position.left !== left || (above ? position.bottom !== vertical.bottom : position.top !== vertical.top)
    if (position.visibility !== 'hidden' && !moved) return
    // Shown right here, before the effects below run: a browser won't focus inside a hidden box.
    node.style.visibility = ''
    node.style.left = `${left}px`
    setPosition((current) => ({ ...current, left, ...vertical, visibility: undefined }))
  })
  useEffect(() => {
    const giveBack = () => {
      const target = latest.current.focusBack?.() ?? (anchor.matches('button, a, input, [tabindex]') ? anchor : anchor.querySelector<HTMLElement>('button, [tabindex]'))
      target?.focus()
    }
    const close = (reason: PopoverClose) => latest.current.onClose(reason)
    const inside = (target: EventTarget | null) => anchor.contains(target as Node) || box.current?.contains(target as Node)
    const click = (event: MouseEvent) => !inside(event.target) && close('outside')
    const key = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        // A dialog opened over the page handles its own Escape.
        if (openDialogs.length) return
        event.preventDefault()
        close('escape')
        giveBack()
        return
      }
      if (event.key !== 'Tab' || !box.current?.contains(document.activeElement)) return
      const stops = tabStops(box.current)
      const leaving = event.shiftKey ? document.activeElement === stops[0] : document.activeElement === stops.at(-1)
      if (!leaving) return
      event.preventDefault()
      close('tab')
      giveBack()
    }
    const moved = (event: Event) => !box.current?.contains(event.target as Node) && close('scroll')
    const resized = () => close('resize')
    document.addEventListener('mousedown', click)
    document.addEventListener('keydown', key)
    window.addEventListener('scroll', moved, true)
    window.addEventListener('resize', resized)
    const first = box.current?.querySelector<HTMLElement>('[data-autofocus]') ?? box.current?.querySelector<HTMLElement>('input:not([type=hidden]):not([type=checkbox]):not([type=radio]), textarea, select') ?? (box.current ? tabStops(box.current)[0] : undefined)
    first?.focus()
    return () => {
      document.removeEventListener('mousedown', click)
      document.removeEventListener('keydown', key)
      window.removeEventListener('scroll', moved, true)
      window.removeEventListener('resize', resized)
    }
  }, [anchor])
  return createPortal(
    <div ref={box} role="dialog" aria-label={label} style={position} className={cn('z-[55] overflow-y-auto overscroll-contain rounded-lg border bg-surface text-sm shadow-lg animate-[fade-in_100ms_ease-out]', className ?? 'w-72 p-3')}>
      {children}
    </div>,
    document.body,
  )
}

/**
 * A menu's positioned box. With a header, the box holds the header and then the menu, so the menu
 * holds only items (`aria-required-children`) and names the header as its description; without
 * one, the menu is the box.
 */
function MenuBox({ header, headerId, boxRef, style, children }: { header?: ReactNode; headerId: string; boxRef: RefObject<HTMLDivElement | null>; style: CSSProperties; children: ReactNode }) {
  if (!header) return children
  return (
    <div ref={boxRef} style={style} className={MENU_BOX}>
      <div id={headerId} data-menu-header className="mb-1 border-b px-2 pt-1 pb-2 text-sm">{header}</div>
      {children}
    </div>
  )
}

/**
 * A small popover menu (the menu-button pattern). The trigger is one element that carries
 * `aria-haspopup`, `aria-expanded` and, while open, `aria-controls`. Enter and Space open it through
 * the trigger's own click, ↓ and ↑ on the trigger open it at the first or last item. Inside, the
 * arrows wrap, Home and End jump, Escape closes, Tab leaves from the trigger, and choosing an item
 * focuses the trigger before the item runs.
 */
export function DropdownMenu({ trigger, items, align = 'end', label, className, up, header }: {
  trigger: Trigger
  items: (MenuItem | 'separator')[]
  align?: 'start' | 'end'
  label: string
  className?: string
  /** Open above the trigger (for menus at the bottom of the screen). */
  up?: boolean
  /** A row at the top that isn't an item (not focusable, skipped by the arrows). */
  header?: ReactNode
}) {
  const [open, setOpen] = useState(false)
  const [position, setPosition] = useState<CSSProperties>({})
  const [host, setHost] = useState<Element | null>(null)
  const root = useRef<HTMLDivElement>(null)
  const holder = useRef<HTMLSpanElement>(null)
  const menu = useRef<HTMLDivElement>(null)
  // The positioned box around a menu with a header (the header sits beside the menu, not in it).
  const box = useRef<HTMLDivElement>(null)
  // Which item takes focus when the menu opens: the first, or the last (↑ on the trigger).
  const initial = useRef<'first' | 'last'>('first')
  // The link item a Space keydown landed on, followed on its keyup.
  const spaceOn = useRef<HTMLElement | null>(null)
  // Whether the open menu sits above its trigger: kept while it follows a scrolling trigger.
  const above = useRef(false)
  const menuId = useId()
  // Focus never scrolls: a scroll would move the trigger out from under the menu.
  const focusTrigger = () => (holder.current?.firstElementChild as HTMLElement | null)?.focus({ preventScroll: true })
  const entries = () => [...(menu.current?.querySelectorAll<HTMLElement>('[role=menuitem], [role=menuitemradio]') ?? [])]

  // The fixed box beside the trigger at `rect`.
  const place = (rect: DOMRect) => {
    const { room } = popoverRoom(rect, { up: above.current })
    setPosition({
      position: 'fixed',
      maxHeight: room,
      ...(align === 'end' ? { right: Math.max(EDGE, window.innerWidth - rect.right) } : { left: Math.max(EDGE, rect.left) }),
      ...(above.current ? { bottom: window.innerHeight - rect.top + 4 } : { top: rect.bottom + 4 }),
      ...(align === 'start' && className?.includes('w-full') ? { width: rect.width } : {}),
    })
  }
  const show = (from: 'first' | 'last') => {
    initial.current = from
    const rect = root.current?.getBoundingClientRect()
    if (rect) {
      above.current = popoverRoom(rect, { up }).above
      place(rect)
    }
    setHost(menuHost(root.current))
    setOpen(true)
  }
  const toggle = () => (open ? setOpen(false) : show('first'))
  // Focus goes back to the trigger first, so a dialog the item opens restores focus there.
  const choose = () => {
    focusTrigger()
    setOpen(false)
  }

  useEffect(() => {
    if (!open) return
    const inside = (target: EventTarget | null) => root.current?.contains(target as Node) || box.current?.contains(target as Node) || menu.current?.contains(target as Node)
    const onClick = (event: MouseEvent) => !inside(event.target) && setOpen(false)
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      // Only the menu closes, not the dialog it was opened in. A dialog opened over it closes too.
      if (inside(document.activeElement)) event.stopPropagation()
      if (menu.current?.contains(document.activeElement)) focusTrigger()
      setOpen(false)
    }
    const onResize = () => setOpen(false)
    // A scroll that moves the trigger (the page's, or a box around the trigger) carries the menu
    // along while the trigger is on screen, and closes it once the trigger has scrolled away. A
    // scroll inside the menu or in an unrelated box leaves it be.
    const onScroll = (event: Event) => {
      const target = event.target
      const moved = target === document || target === window || (target instanceof Node && target.contains(root.current))
      if (!moved || inside(target)) return
      const rect = root.current?.getBoundingClientRect()
      if (!rect) return
      const visible = rect.bottom > 0 && rect.top < window.innerHeight && rect.right > 0 && rect.left < window.innerWidth
      if (visible) place(rect)
      else setOpen(false)
    }
    document.addEventListener('mousedown', onClick)
    document.addEventListener('keydown', onKey, true)
    window.addEventListener('resize', onResize)
    window.addEventListener('scroll', onScroll, true)
    const all = entries()
    ;(initial.current === 'last' ? all.at(-1) : all[0])?.focus({ preventScroll: true })
    return () => {
      document.removeEventListener('mousedown', onClick)
      document.removeEventListener('keydown', onKey, true)
      window.removeEventListener('resize', onResize)
      window.removeEventListener('scroll', onScroll, true)
    }
  }, [open])

  // ↓ and ↑ open from the trigger; Enter and Space are its native click.
  const onTriggerKey = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    trigger.props.onKeyDown?.(event)
    if (event.defaultPrevented || (event.key !== 'ArrowDown' && event.key !== 'ArrowUp')) return
    event.preventDefault()
    const from = event.key === 'ArrowDown' ? 'first' : 'last'
    if (!open) return show(from)
    const all = entries()
    ;(from === 'last' ? all.at(-1) : all[0])?.focus({ preventScroll: true })
  }
  const onMenuKey = (event: ReactKeyboardEvent) => {
    // Space on a link item follows it, as Enter does, instead of scrolling the page. It follows on keyup,
    // while focus is still on the link: following moves focus to the trigger, and a keyup landing on the
    // trigger would click it (Firefox) and open the menu again.
    const focused = document.activeElement as HTMLElement | null
    if (event.key === ' ' && focused?.tagName === 'A' && menu.current?.contains(focused)) {
      event.preventDefault()
      spaceOn.current = focused
      return
    }
    if (event.key === 'Tab') {
      // The menu lives at the end of <body>: from the trigger, the browser moves on to what follows it.
      choose()
      return
    }
    const all = entries()
    const index = all.indexOf(document.activeElement as HTMLElement)
    const next = event.key === 'ArrowDown' ? all[(index + 1) % all.length]
      : event.key === 'ArrowUp' ? all[(index - 1 + all.length) % all.length]
        : event.key === 'Home' ? all[0]
          : event.key === 'End' ? all.at(-1)
            : undefined
    if (!next) return
    event.preventDefault()
    next.focus()
  }
  const onMenuKeyUp = (event: ReactKeyboardEvent) => {
    if (event.key !== ' ') return
    const link = spaceOn.current
    spaceOn.current = null
    if (!link || link !== document.activeElement) return
    event.preventDefault()
    link.click()
  }
  return (
    <div ref={root} className={cn('relative inline-block', className)}>
      <span ref={holder} className="contents" onClick={toggle}>
        {cloneElement(trigger, {
          'aria-haspopup': 'menu',
          'aria-expanded': open,
          'aria-controls': open ? menuId : undefined,
          ...contains(items.map((item) => (item as MenuItem).target)),
          onKeyDown: onTriggerKey,
        })}
      </span>
      {open && createPortal(
        <MenuBox header={header} headerId={`${menuId}-header`} boxRef={box} style={position}>
          <div
            ref={menu}
            id={menuId}
            role="menu"
            aria-label={label}
            aria-describedby={header ? `${menuId}-header` : undefined}
            onKeyDown={onMenuKey}
            onKeyUp={onMenuKeyUp}
            {...(header ? {} : { style: position, className: MENU_BOX })}
          >
            {items.map((item, index) => {
              if (item === 'separator') return <div key={`separator-${index}`} role="separator" className="my-1 h-px bg-border" />
              const style = cn(
                // Focus is a ring, hover a fill and the current page bold text: each reads on its own.
                'flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset aria-disabled:cursor-default aria-disabled:opacity-60 aria-disabled:hover:bg-transparent [&_svg]:size-4 [&_svg]:text-muted-foreground',
                item.destructive && 'text-critical [&_svg]:text-critical',
                item.active && 'font-semibold text-foreground [&_svg]:text-brand',
              )
              const key = `${index}-${item.label}`
              const radio = item.checked !== undefined
              const common = {
                role: radio ? 'menuitemradio' : 'menuitem',
                tabIndex: -1,
                className: style,
                'aria-current': item.active ? ('page' as const) : undefined,
                'aria-checked': radio ? item.checked : undefined,
                'aria-disabled': item.disabled || undefined,
                'aria-description': item.hint,
                ...target(item.target),
              }
              const body = (
                <>
                  {radio && <Check aria-hidden className={cn('shrink-0', !item.checked && 'invisible')} />}
                  {item.icon}
                  {item.hint ? (
                    <span className="flex min-w-0 flex-col">
                      <span className="truncate">{item.label}</span>
                      <span className="text-xs text-muted-foreground">{item.hint}</span>
                    </span>
                  ) : (
                    <span className="min-w-0 truncate">{item.label}</span>
                  )}
                  {item.newTab && <ExternalLink aria-label={t('shell.opens_in_new_tab')} className="shrink-0 opacity-60" />}
                  {item.badge && (
                    <span
                      aria-label={item.badge.label}
                      data-tone={item.badge.tone}
                      className={cn('ml-auto inline-block min-w-[3ch] rounded-full px-1.5 text-center text-[11px] font-semibold tabular-nums', badgeToneClass(item.badge.tone))}
                    >
                      {item.badge.text}
                    </span>
                  )}
                </>
              )
              // A link is an anchor; an SPA route goes through the router.
              if (item.spa) return <Link key={key} {...common} to={item.spa} onClick={choose}>{body}</Link>
              if (item.href) {
                return (
                  <a key={key} {...common} href={item.href} onClick={choose} {...(item.external || item.newTab ? { target: '_blank', rel: 'noopener noreferrer' } : {})}>
                    {body}
                  </a>
                )
              }
              return (
                <button
                  key={key}
                  {...common}
                  type="button"
                  onClick={() => {
                    if (item.disabled) return
                    choose()
                    item.onSelect?.()
                  }}
                >
                  {body}
                </button>
              )
            })}
          </div>
        </MenuBox>,
        host ?? document.body,
      )}
    </div>
  )
}

/**
 * A placeholder box: its geometry is final from the first frame, and its paint follows the nearest
 * `[data-pending]` region: invisible while `waiting`, fading in once `shown`.
 */
export function Skeleton({ className }: { className?: string }) {
  return <div aria-hidden className={cn('skeleton', className)} />
}

/**
 * A list's error, inside its card: over the stale rows as an overlay row when there are
 * rows, else in their place. Never an `Alert` above the list, which would push painted rows down.
 */
export function ListError({ message, overlay = false }: { message: string; overlay?: boolean }) {
  return (
    <div role="alert" className={cn('z-10 flex h-10 items-center gap-2 border-b bg-critical-soft px-4 text-sm text-critical', overlay && 'absolute inset-x-0 top-0')}>
      <span className="truncate">{message}</span>
    </div>
  )
}

/**
 * The visually hidden live region a stale list announces through. It is always mounted (a live
 * region must exist before its text changes to be announced); `aria-live` without `role=status`
 * keeps it apart from the toasts' status role.
 */
export function StaleStatus({ stale }: { stale: boolean }) {
  return <span aria-live="polite" aria-atomic="true" data-stale-status className="sr-only">{stale ? t('list.updating_results') : ''}</span>
}

/** A region whose placeholders paint only once its request has taken `PLACEHOLDER_MS`. */
export function Pending({ state, className, children, ...props }: ComponentProps<'div'> & { state: 'idle' | 'waiting' | 'shown' }) {
  return <div data-pending={state} aria-busy={state !== 'idle' || undefined} className={className} {...props}>{children}</div>
}

export function Spinner({ className }: { className?: string }) {
  return <Loader2 className={cn('size-4 animate-spin text-muted-foreground', className)} />
}

/**
 * An empty result's message. `compact` is the tab and card size: a record's tab is most often
 * empty or short, so its empty state is about as tall as the three placeholder rows it replaces.
 */
export function EmptyState({ icon, title, description, action, compact = false }: { icon: ReactNode; title: string; description?: string; action?: ReactNode; compact?: boolean }) {
  return (
    <div data-empty-state className={cn('flex flex-col items-center justify-center gap-2 px-6 text-center', compact ? 'py-8' : 'py-14')}>
      <div className="mb-1 flex size-11 items-center justify-center rounded-xl bg-muted text-muted-foreground [&_svg]:size-5">{icon}</div>
      <p className="text-sm font-medium">{title}</p>
      {description && <p className="max-w-sm text-sm text-muted-foreground">{description}</p>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  )
}

/**
 * The placeholder for a result known to be empty: the same box as the `EmptyState` it stands for
 * (its icon square, one line of text, and the action's button when it has one), so the reply swaps
 * the text in without moving anything.
 */
export function EmptyPlaceholder({ compact = false, description = false, action = false }: { compact?: boolean; description?: boolean; action?: boolean }) {
  return (
    <div aria-hidden data-empty-placeholder className={cn('flex flex-col items-center justify-center gap-2 px-6', compact ? 'py-8' : 'py-14')}>
      <Skeleton className="mb-1 size-11 rounded-xl" />
      <div className="flex h-5 items-center"><Skeleton className="h-3.5 w-40" /></div>
      {description && <div className="flex h-5 items-center"><Skeleton className="h-3.5 w-64 max-w-full" /></div>}
      {action && <Skeleton className="mt-2 h-8 w-28" />}
    </div>
  )
}

/** A tablist's keys: ← and → move to the previous or next tab (wrapping), Home and End to the ends. */
export function tabArrowKeys(event: ReactKeyboardEvent<HTMLElement>) {
  const tabs = [...event.currentTarget.querySelectorAll<HTMLElement>('[role=tab]:not([disabled])')]
  const index = tabs.indexOf(document.activeElement as HTMLElement)
  if (index < 0) return
  const next = event.key === 'ArrowRight' ? tabs[(index + 1) % tabs.length]
    : event.key === 'ArrowLeft' ? tabs[(index - 1 + tabs.length) % tabs.length]
      : event.key === 'Home' ? tabs[0]
        : event.key === 'End' ? tabs.at(-1)
          : undefined
  if (!next) return
  event.preventDefault()
  next.focus()
}

/** Segmented tabs: one tab stop (the selected tab); the arrows move between them. */
export function Tabs<T extends string>({ value, onChange, options, label }: { value: T; onChange: (value: T) => void; options: { value: T; label: ReactNode; disabled?: boolean }[]; label: string }) {
  const selected = options.some((option) => option.value === value) ? value : options[0]?.value
  return (
    <div role="tablist" aria-label={label} onKeyDown={tabArrowKeys} className="inline-flex max-w-full overflow-x-auto rounded-lg bg-muted p-0.5">
      {options.map((option) => (
        <button
          key={option.value}
          role="tab"
          type="button"
          aria-selected={value === option.value}
          tabIndex={option.value === selected ? 0 : -1}
          disabled={option.disabled}
          onClick={() => onChange(option.value)}
          className={cn(
            'rounded-md px-3 py-1 text-[13px] font-medium whitespace-nowrap text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
            value === option.value && 'bg-surface text-foreground shadow-xs',
            option.disabled && 'cursor-not-allowed opacity-50 hover:text-muted-foreground',
          )}
        >
          {option.label}
        </button>
      ))}
    </div>
  )
}

const avatarTones = ['bg-brand-soft text-brand', 'bg-info-soft text-info', 'bg-positive-soft text-positive', 'bg-warning-soft text-warning']

export function Avatar({ id, className, label }: { id: string; className?: string; label?: string }) {
  const hash = [...id].reduce((sum, char) => sum + char.charCodeAt(0), 0)
  return (
    <span data-kind="human" className={cn('inline-flex size-7 shrink-0 items-center justify-center rounded-full text-[11px] font-semibold', avatarTones[hash % avatarTones.length], className)}>
      {label ?? initials(id)}
    </span>
  )
}
