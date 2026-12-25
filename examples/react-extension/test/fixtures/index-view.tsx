// An index screen through the glue: one list item per row of the page.
import { reactScreen } from '../../src/react-element.js'

reactScreen<{ title: string }, 'publish'>('recipe-board', 'index', ({ page }) => (
  <ul>
    {page.rows.map((row) => (
      <li key={row.id} data-id={row.id}>
        {row.values.title}
      </li>
    ))}
  </ul>
))
