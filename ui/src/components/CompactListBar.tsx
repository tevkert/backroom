import { t } from '../i18n'
import { Link } from '../router'
import { Input } from './ui'

/** The card's search applies on Enter. An IME's confirmation belongs to the composition. */
export function CompactListBar({ searchable, onSearch, href }: {
  searchable?: boolean
  onSearch: (q: string) => void
  href?: string
}) {
  return (
    <>
      {searchable && <Input
        type="search"
        className="w-40"
        aria-label={t('list.search')}
        placeholder={t('list.search')}
        onKeyDown={(event) => {
          if (event.key !== 'Enter' || event.nativeEvent.isComposing || event.keyCode === 229) return
          event.preventDefault()
          onSearch(event.currentTarget.value)
        }}
        onChange={(event) => { if (!event.currentTarget.value) onSearch('') }}
      />}
      {href && <Link to={href} className="text-sm text-brand hover:underline">{t('record.view_all')}</Link>}
    </>
  )
}
