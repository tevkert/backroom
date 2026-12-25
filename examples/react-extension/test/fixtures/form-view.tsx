// A form element through the glue: a control named `quantity`, one whose `data-field` is `1st` and
// one whose `name` holds a quote, so the default focus has to compare names, not build selectors;
// a disabled control and a span that can't take focus, so it has to say when focus didn't land.
import { reactFormElement } from '../../src/react-element.js'

type Fields = { quantity: number; '1st': string; 'say "hi"': string }

reactFormElement<Fields>('recipe-form', ({ form }) => (
  <div>
    <input data-field="quantity" defaultValue={String(form.fields.quantity?.value ?? '')} />
    <input data-field="1st" />
    <input name={'say "hi"'} />
    <input data-field="locked" disabled />
    <span data-field="label-only">not a control</span>
  </div>
))

// Throws on its first render when the form holds `boom`, and on a later one when it holds `later`.
reactFormElement<{ boom: string; later: string }>('recipe-form-throws', ({ form }) => {
  if (form.fields.boom) throw new Error('the view broke')
  if (form.fields.later) throw new Error('the view broke later')
  return <p>fine</p>
})
