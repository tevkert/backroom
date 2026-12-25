import { Archive, Check, Copy, Download, Eye, Pencil, Percent, RefreshCw, Send, Star, Trash2, X } from 'lucide-react'
import type { ComponentType } from 'react'
import { resourceIcons } from './nav'

type Icon = ComponentType<{ className?: string }>

/** Icons an action may name (`ACTION_ICONS` on the server): the resource icons and a few for actions. */
export const actionIcons: Record<string, Icon> = {
  ...resourceIcons,
  archive: Archive, check: Check, copy: Copy, download: Download, eye: Eye, pencil: Pencil, percent: Percent,
  'refresh-cw': RefreshCw, send: Send, star: Star, trash: Trash2, x: X,
}

/** The icon an action names, if the panel draws it. */
export function actionIcon(name: string | null | undefined): Icon | undefined {
  return name ? actionIcons[name] : undefined
}
