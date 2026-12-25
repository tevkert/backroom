import { t } from '../i18n'

// What the browser itself finds wrong with a form's controls. The forms set `noValidate`: the
// browser would cancel the submit and point at one control, and at none when that control sits on
// another tab, which leaves a Save that does nothing. Its findings are read here instead, and shown
// where every other problem is.

type Control = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement

/** A control the browser finds invalid. */
export interface NativeProblem {
  /** The form field it belongs to; `null` for a control outside every field (an extension's own). */
  name: string | null
  /** The `data-path` steps from the field to the control. */
  path: string[]
  message: string
  /**
   * The form's value doesn't have what the person sees: a number that reads as nothing, or a control
   * that called its own text invalid. An amount that reads and is only out of range isn't one.
   */
  unread: boolean
  control: Control
}

/** A number input, else `null`. */
const numberInput = (control: Control) => (control.type === 'number' ? (control as HTMLInputElement) : null)

/** Whether `text` has a fraction that reading it as a number drops (`9007199254740991.5`). */
export const roundsAway = (text: string) => /^-?\d*\.\d*[1-9]\d*$/.test(text) && Number.isInteger(Number(text))

/**
 * Whether a whole-number input holds a fraction. The browser's own answer can't be used: with no
 * `min` it counts steps from the `value` attribute, which React moves to the typed text on blur, so
 * `1.5` would pass and a `2` typed over it wouldn't.
 */
function fraction(control: Control): boolean {
  const number = numberInput(control)
  return number?.step === '1' && number.value !== '' && (!Number.isInteger(Number(number.value)) || roundsAway(number.value))
}

/** Whether `control` breaks one of its own rules. A step is a picker's convenience, never a rule. */
function breaks(control: Control): boolean {
  const { badInput, customError, patternMismatch, rangeOverflow, rangeUnderflow, tooLong, tooShort, typeMismatch, valueMissing } = control.validity
  return badInput || customError || patternMismatch || rangeOverflow || rangeUnderflow || tooLong || tooShort || typeMismatch || valueMissing || fraction(control)
}

function messageOf(control: Control): string {
  const { validity } = control
  const number = numberInput(control)
  if (validity.customError) return control.validationMessage
  if (validity.valueMissing) return t('form.required')
  if (number && (validity.badInput || fraction(control))) return t(number.step === '1' ? 'form.whole_number' : 'form.enter_number')
  if (number && validity.rangeUnderflow) return t('form.at_least', { min: number.min })
  if (number && validity.rangeOverflow) return t('form.at_most', { max: number.max })
  if (validity.typeMismatch && control.type === 'url') return t('form.enter_url')
  return control.validationMessage || t('form.invalid_value')
}

/** The enabled controls of `form`, including those inside open extension shadow roots. */
function controlsOf(form: HTMLFormElement): Control[] {
  const out: Control[] = []
  const seen = new Set<Element>()
  const add = (element: Element) => {
    if (seen.has(element)) return
    seen.add(element)
    out.push(element as Control)
  }
  for (const element of form.elements) add(element)
  for (const host of form.querySelectorAll<HTMLElement>('[data-backroom-element]')) {
    if (!host.shadowRoot) continue
    for (const control of host.shadowRoot.querySelectorAll('input, textarea, select')) add(control)
  }
  return out
}

/** Walks from `control` up to `form`, crossing open shadow boundaries, to resolve its field and path. */
function locate(control: Control, form: HTMLFormElement): { name: string | null; path: string[] } {
  const path: string[] = []
  const ElementCtor = form.ownerDocument.defaultView?.HTMLElement ?? HTMLElement
  let at: HTMLElement | null = control
  while (at && at !== form) {
    if (at.dataset.field !== undefined) return { name: at.dataset.field, path }
    if (at.dataset.path !== undefined) path.unshift(at.dataset.path)
    if (at.parentElement) {
      at = at.parentElement
    } else {
      const root = at.getRootNode() as { host?: unknown } | null
      at = root && 'host' in root && root.host instanceof ElementCtor ? (root.host as HTMLElement) : null
    }
  }
  return { name: null, path }
}

/** The problems of `form`'s enabled controls, in document order. */
export function nativeProblems(form: HTMLFormElement | null): NativeProblem[] {
  if (!form) return []
  const out: NativeProblem[] = []
  for (const control of controlsOf(form)) {
    if (!control.willValidate || !breaks(control)) continue
    const { name, path } = locate(control, form)
    out.push({ name, path, message: messageOf(control), unread: control.validity.badInput || fraction(control) || (control.validity.customError && control.dataset.outOfRange === undefined), control })
  }
  return out
}
