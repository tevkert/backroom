import type { Bootstrap } from '../api/types'
import { setChartSlots } from '../components/charts/palette'

/** `#rgb` / `#rrggbb` → OKLCH `[lightness 0–1, chroma, hue°]`, or `null` for anything else. */
export function hexToOklch(hex: string): [number, number, number] | null {
  const match = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(hex.trim())
  if (!match) return null
  const digits = match[1].length === 3 ? [...match[1]].map((digit) => digit + digit).join('') : match[1]
  const [r, g, b] = [0, 2, 4].map((at) => {
    const channel = parseInt(digits.slice(at, at + 2), 16) / 255
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4
  })
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
  const lightness = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s
  const a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s
  const bb = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
  const chroma = Math.sqrt(a * a + bb * bb)
  const hue = ((Math.atan2(bb, a) * 180) / Math.PI + 360) % 360
  return [lightness, chroma, hue]
}

const oklch = (l: number, c: number, h: number) => `oklch(${l.toFixed(3)} ${c.toFixed(3)} ${h.toFixed(1)})`

/** The lightest brand a light theme keeps (3:1 for links and rings on white) and the darkest a dark one does. */
export const LIGHT_MAX = 0.55
export const DARK_MIN = 0.72

/**
 * CSS for an accent colour in both themes: `--brand`, `--brand-foreground`, `--brand-soft`, and
 * `--ring`, with the brand's lightness clamped per theme so links and focus rings stay visible.
 */
export function accentCss(hex: string): string | null {
  const parsed = hexToOklch(hex)
  if (!parsed) return null
  const [lightness, chroma, hue] = parsed
  const theme = (selector: string, l: number, softL: number) => {
    const foreground = l > 0.65 ? 'oklch(0.15 0 0)' : 'oklch(0.99 0 0)'
    const chartSlot = chroma >= 0.05 ? ';--chart-1:var(--brand)' : ''
    return `${selector}{--brand:${oklch(l, chroma, hue)};--ring:${oklch(l, chroma, hue)};--brand-foreground:${foreground};--brand-soft:${oklch(softL, Math.min(chroma, 0.06) / 2, hue)}${chartSlot}}`
  }
  return theme(':root', Math.min(lightness, LIGHT_MAX), 0.96) + theme('.dark', Math.max(lightness, DARK_MIN), 0.28)
}

/** Chart slots 2–6 (light palette), whose hues a custom accent may collide with (slot 1 is the brand). */
export const CHART_SLOT_COLORS: Record<number, string> = { 2: '#f47230', 3: '#00b894', 4: '#f2a600', 5: '#ee7fac', 6: '#008a17' }

/**
 * The chart slots that survive an accent: slot *n* is dropped only when the accent has
 * chroma ≥ 0.05 and its hue is within 30° of slot *n*'s. A grey accent drops nothing.
 */
export function chartSlotsFor(accent: string | null | undefined): number[] {
  const parsed = accent ? hexToOklch(accent) : null
  const slots = [1]
  for (const [slot, color] of Object.entries(CHART_SLOT_COLORS)) {
    const own = hexToOklch(color)
    const near = parsed && own && parsed[1] >= 0.05 && Math.min(Math.abs(parsed[2] - own[2]), 360 - Math.abs(parsed[2] - own[2])) <= 30
    if (!near) slots.push(Number(slot))
  }
  return slots
}

/** Tells the charts which slots the accent leaves them. */
export function applyChartSlots(settings: Bootstrap) {
  setChartSlots(chartSlotsFor(settings.accent))
}

/**
 * The page's CSP nonce, from the shell's scripts and links (`null` without one); also
 * `host.nonce`, for an element's own `<link>` and `<style>`.
 */
export function pageNonce(doc: Document = document): string | null {
  const nonced = doc.querySelector<HTMLElement>('script[nonce], link[nonce]')
  return nonced?.nonce || nonced?.getAttribute('nonce') || null
}

/** Applies the bootstrap's brand: the accent style (before the app's stylesheets) and, for an SVG or PNG logo, the favicon. */
export function applyBranding(settings: Bootstrap, doc: Document = document) {
  const css = settings.accent ? accentCss(settings.accent) : null
  if (css) {
    const style = doc.createElement('style')
    style.id = 'backroom-accent'
    // Under a strict CSP an inline style needs the page's nonce: the shell's scripts carry it.
    const nonce = pageNonce(doc)
    if (nonce) style.setAttribute('nonce', nonce)
    style.textContent = css
    // Before the app's own stylesheets, so they win over the accent.
    doc.head.insertBefore(style, doc.head.querySelector('link[data-backroom-stylesheet]'))
  }
  if (settings.logo && /\.(svg|png)(\?|#|$)/i.test(settings.logo)) {
    const icon = doc.createElement('link')
    icon.rel = 'icon'
    icon.href = settings.logo
    doc.head.appendChild(icon)
  }
}
