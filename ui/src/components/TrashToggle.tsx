import { Tabs } from './ui'
import { t } from '../i18n'

/** "All | Deleted" for a soft-deleting resource whose trash the actor may see. */
export function TrashToggle({ deleted, onChange }: { deleted: boolean; onChange: (deleted: boolean) => void }) {
  return (
    <Tabs
      label={t('list.records')}
      value={deleted ? 'deleted' : 'all'}
      onChange={(next) => onChange(next === 'deleted')}
      options={[
        { value: 'all', label: t('list.all') },
        { value: 'deleted', label: t('list.deleted') },
      ]}
    />
  )
}
