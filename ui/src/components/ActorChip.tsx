import { Bot, Server } from 'lucide-react'
import type { ActorKind, ActorNames } from '../api/types'
import { cn, initials } from '../lib/utils'
import { Avatar } from './ui'
import { t } from '../i18n'

/** The small label beside a bot's name (once per row). */
export function BotLabel() {
  return <span className="shrink-0 rounded px-1 text-[10px] font-medium text-muted-foreground ring-1 ring-border">{t('shell.bot')}</span>
}

/** The kind a row records, as one of the three (anything unknown reads as a person). */
export function kindOf(kind: string | null | undefined): ActorKind {
  return kind === 'agent' || kind === 'service' ? kind : 'human'
}

/** `user:7 · human`, the hover text of an actor, with the kind in the active language. */
export const actorTitle = (id: string, kind: string | null | undefined): string => {
  const words = { human: () => t('actor.kind.human'), agent: () => t('actor.kind.agent'), service: () => t('actor.kind.service') }
  return t('actor.title', { id, kind: words[kindOf(kind)]() })
}

/** The display name of `id` as an actor of `kind`, or the id itself. */
export function nameOf(names: ActorNames | undefined, kind: string | null | undefined, id: string): string {
  return names?.[kindOf(kind)]?.[id] ?? id
}

/** Round initials for a person; a rounded square with a glyph for a bot. */
export function ActorAvatar({ id, name, kind, className }: { id: string; name: string; kind: ActorKind; className?: string }) {
  if (kind === 'human') return <span title={actorTitle(id, kind)} className="inline-flex shrink-0"><Avatar id={id} className={className} label={initials(name)} /></span>
  const Glyph = kind === 'agent' ? Bot : Server
  return (
    <span data-kind={kind} title={actorTitle(id, kind)} className={cn('inline-flex size-7 shrink-0 items-center justify-center rounded-md bg-muted text-muted-foreground ring-1 ring-border', className)}>
      <Glyph className="size-[60%]" />
    </span>
  )
}

/**
 * An actor as people read it: avatar, display name, and a small `bot` label for agents and
 * services. The full id and kind are on hover.
 */
export function ActorChip({ id, kind, names, className }: {
  id: string
  kind: string | null | undefined
  names?: ActorNames
  className?: string
}) {
  const actorKind = kindOf(kind)
  const name = nameOf(names, actorKind, id)
  return (
    <span className={cn('inline-flex min-w-0 items-center gap-1.5', className)} title={actorTitle(id, actorKind)}>
      <ActorAvatar id={id} name={name} kind={actorKind} className="size-5 text-[10px]" />
      <span className="truncate font-medium text-foreground">{name}</span>
      {actorKind !== 'human' && <BotLabel />}
    </span>
  )
}
