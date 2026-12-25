import { Sparkles } from 'lucide-react'
import { type ComponentProps, useState } from 'react'
import { t } from '../i18n'
import { splitComponent } from '../lib/split'

type DrawerProps = ComponentProps<typeof import('./AssistantDrawer').AssistantDrawer>
/** The drawer's own part of the bundle: nothing of it loads before the first click. */
const Drawer = splitComponent<DrawerProps>(() => import('./AssistantDrawer').then((module) => module.AssistantDrawer), () => null).Component

/** The header's button to the panel's assistant, for someone who has one. */
export function Assistant(props: Pick<DrawerProps, 'limits' | 'place' | 'manifest'>) {
  // `null` until the first click; closed, the drawer stays, and an answer goes on in it.
  const [open, setOpen] = useState<boolean | null>(null)
  const [busy, setBusy] = useState(false)
  const name = props.limits.name ?? t('assistant.title')
  const label = busy ? t('assistant.working', { name }) : name
  return (
    <>
      <button type="button" data-assistant aria-label={label} title={label} aria-haspopup="dialog" onClick={() => setOpen(true)} className="relative rounded-md p-1.5 text-muted-foreground hover:bg-muted hover:text-foreground">
        <Sparkles className="size-4" />
        {busy && <span aria-hidden="true" data-busy className="absolute top-1 right-1 size-1.5 animate-pulse rounded-full bg-brand" />}
      </button>
      {open !== null && <Drawer {...props} open={open} onClose={() => setOpen(false)} onBusy={setBusy} />}
    </>
  )
}
