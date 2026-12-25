// A consumer that switches over the kit's closed unions with a `never` default: it compiles
// against this ABI's declarations and the previous ones alike, so no union widened.

/** @typedef {import('/vendor/backroom/kit/v1/kit.js').Seam} Seam */
/** @typedef {import('/vendor/backroom/kit/v1/kit.js').FieldContext} FieldContext */
/** @typedef {import('/vendor/backroom/kit/v1/kit.js').SeamProps} SeamProps */

/** @param {Seam} seam */
export function seamName(seam) {
  switch (seam) {
    case 'field':
      return 'Field'
    case 'widget':
      return 'Widget'
    case 'page':
      return 'Page'
    case 'shell':
      return 'Shell'
    default: {
      /** @type {never} */
      const rest = seam
      return rest
    }
  }
}

/** @param {FieldContext['mode']} mode */
export function modeName(mode) {
  switch (mode) {
    case 'create':
    case 'edit':
      return 'form'
    case 'detail':
      return 'value'
    case 'action':
      return 'input'
    default: {
      /** @type {never} */
      const rest = mode
      return rest
    }
  }
}

/** @type {{ [S in keyof SeamProps]: string }} */
export const titles = { field: 'Field', widget: 'Widget', page: 'Page', shell: 'Shell' }
