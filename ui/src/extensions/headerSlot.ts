// `host.headerSlot()`: a place in the shell's header, beside its own controls, where a shell element
// puts a small control of its own (a tour or help launcher) instead of floating it over the page.
import { extendHost } from './host'

/** The attribute on the header's slot element. */
export const HEADER_SLOT = 'data-backroom-header-slot'

const headerSlot = (): Element | null => document.querySelector(`[${HEADER_SLOT}]`)

extendHost('headerSlot', () => headerSlot)
