import { useEffect, useLayoutEffect, useSyncExternalStore } from 'react'
import type { Manifest, WriteReply } from '../api/types'
import { ActionModal } from '../components/ActionModal'
import { toastOutside } from '../components/feedback'
import { CreateRecordDialog } from '../forms/SchemaForm'
import { t } from '../i18n'
import { display } from '../lib/utils'
import { creatable, findAction, setModalManifest, snapshot, subscribe } from './modals'

/**
 * The dialog an extension opened (`host.runAction`, `host.openRecordModal` create),
 * mounted once beside `PeekHost`. Its state is `modals.ts`'s store, so where it sits among its
 * siblings doesn't matter; its dialogs portal to `<body>`. A manifest reload that drops the action
 * (or the right to create) closes it, resolving `null`.
 */
export function ExtensionModals({ manifest }: { manifest: Manifest }) {
  // The manifest a host call resolves against, cleared on unmount (a sign-out keeps none).
  // `main.tsx` mounts this before the shell, so it is set before any element's
  // `connectedCallback` can call.
  useLayoutEffect(() => {
    setModalManifest(manifest)
    return () => setModalManifest(null)
  }, [manifest])
  const entry = useSyncExternalStore(subscribe, snapshot)
  const action = entry?.kind === 'action' ? findAction(manifest, entry.resource, entry.action) : null
  const target = entry?.kind === 'create' ? creatable(manifest, entry.resource) : null
  const gone = (entry?.kind === 'action' && !action) || (entry?.kind === 'create' && !target)
  useEffect(() => {
    if (gone) entry?.end('gone')
  }, [gone, entry])
  if (!entry || gone) return null
  if (entry.kind === 'action' && action) {
    return (
      <ActionModal
        key={entry.key}
        slug={action.owner.slug}
        action={action.schema}
        targetIds={entry.ids}
        noun={action.owner}
        preset={entry.defaults}
        page={entry.page ?? undefined}
        autoRun={false}
        titles={entry.titles}
        expectedVersions={entry.versions}
        onOutcome={entry.run ? undefined : entry.settle}
        onFailure={entry.run ? (error, phase) => phase === 'review' && entry.fail?.(error, phase) : entry.fail}
        onRun={entry.run}
        tells={Boolean(entry.run)}
        quiet={entry.retired}
        onClose={() => entry.end()}
      />
    )
  }
  if (entry.kind === 'create' && target) {
    const created = (reply: WriteReply) => {
      if (reply.data === null) {
        // Created, but the viewer can't read it.
        toastOutside({ tone: 'info', title: t('form.inline_created_hidden') })
        entry.end()
        return
      }
      const id = display(reply.data[target.id_field])
      const title = target.title_field ? display(reply.data[target.title_field]) : ''
      entry.settle({ id, label: title || id })
      entry.end()
    }
    return <CreateRecordDialog key={entry.key} target={target} defaults={entry.defaults} scope={`host:create:${target.slug}`} onCreated={created} onClose={entry.end} />
  }
  return null
}
