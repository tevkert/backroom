import {
  Activity, Bell, BookOpen, Boxes, Clock, CreditCard, Database, ExternalLink, FileText, Folder, Globe, Image, KeyRound, LayoutDashboard,
  Link as LinkIcon, Mail, MessageSquare, Package, ScrollText, Settings, Shield, ShieldCheck, ShoppingCart, Tag, User, Users,
} from 'lucide-react'
import type { ComponentType } from 'react'
import type { Manifest, NavBadge, NavItem, ResourceSchema } from '../api/types'
import { appText, t } from '../i18n'
import { nounOf } from '../i18n/manifest'
import { readsAudit } from './audit'
import { compactCount, dashboardTitle, formatCount, hasTokensPage, homePath } from './utils'
import { spaPath } from '../api/paths'

type Icon = ComponentType<{ className?: string }>

/** Icons a resource or a nav link may name. */
export const resourceIcons: Record<string, Icon> = {
  activity: Activity, bell: Bell, 'book-open': BookOpen, boxes: Boxes, clock: Clock, 'credit-card': CreditCard, database: Database,
  'external-link': ExternalLink, 'file-text': FileText, folder: Folder, globe: Globe, image: Image, link: LinkIcon, mail: Mail,
  'message-square': MessageSquare, package: Package, settings: Settings, shield: Shield, 'shopping-cart': ShoppingCart, tag: Tag,
  user: User, users: Users,
}

/** A nav badge as drawn: its text, tone (none: warning) and accessible name. */
export interface EntryBadge {
  text: string
  tone?: string
  label?: string
}

/** One entry of the panel's navigation, the same for the sidebar and the top bar. */
export interface NavEntry {
  /** `nav:dashboard`, `nav:approvals`, `nav:resource:<slug>`, `nav:page:<id>`, `nav:link:<n>`, `nav:audit`, `nav:tokens`. */
  key: string
  label: string
  icon: Icon
  /** An in-app route (resources, pages, a nav link's `spa`). */
  to?: string
  /** A nav link that leaves the app: an anchor. */
  item?: NavItem
  /** What the URL is matched against when it isn't `to` (a resource's entry: its whole section). */
  match?: string
  /** The one entry that best matches the URL (`activeEntry`); never a link that leaves the app. */
  active: boolean
  badge?: EntryBadge
}

/** A section of entries; `key` is `nav:group:<group key>`. */
export interface NavGroup {
  key: string
  /** Translated, for display only. */
  title: string
  entries: NavEntry[]
}

export interface NavModel {
  head: NavEntry[]
  groups: NavGroup[]
  governance: NavGroup | null
}

export interface NavState {
  path: string
  /** The URL's query string (`?view=…`), which tells links to one path apart. */
  search?: string
  badges: Record<string, NavBadge>
  pageBadges: Record<string, NavBadge>
  waiting: number
  showApprovals: boolean
}

/** Whether `path` is `to` or below it (`/` only itself). */
export function isActive(path: string, to: string): boolean {
  return to === '/' ? path === '/' : path === to || path.startsWith(`${to}/`)
}

/**
 * How well an in-app link `to` matches the URL (`path` and `search`), or `null` when it doesn't.
 * Its path must be the URL's or above it, and every parameter in its query must be in the URL's
 * with the same values. A higher score is a closer match: more parameters, then a longer path, so
 * "Unpaid orders" (`/resources/orders?filter[status][eq]=pending`) wins over "Orders" on that list.
 */
export function linkMatch(path: string, search: string, to: string): number | null {
  const at = to.indexOf('?')
  const target = at < 0 ? to : to.slice(0, at)
  if (!isActive(path, target)) return null
  const wanted = new URLSearchParams(at < 0 ? '' : to.slice(at + 1))
  const current = new URLSearchParams(search)
  let parameters = 0
  for (const name of new Set(wanted.keys())) {
    const have = current.getAll(name)
    if (!wanted.getAll(name).every((value) => have.includes(value))) return null
    parameters++
  }
  return parameters * 10_000 + target.length
}

/** A nav badge's accessible name, such as "12 unpaid orders" (the label picked by the count). */
function resourceBadgeLabel(badge: NavBadge, resource: ResourceSchema): string {
  const noun = nounOf(resource, true)
  const total = formatCount(badge.count, badge.exact)
  return badge.label ? t('shell.badge_named', { total, count: badge.count, name: { app: badge.label, lower: true }, label: noun }) : t('shell.badge', { total, count: badge.count, label: noun })
}

/**
 * The panel's navigation for this viewer. Groups list their resources (`in_navigation`),
 * then nav links, then nav pages, the default group (`''`) where it first appears, and the
 * panel's `menu_order` groups first. Inside a group, entries sort by ascending `nav_order`
 * (absent: `0`); the sort is stable, so equal weights keep that order (resources in manifest order).
 */
export function navModel(manifest: Manifest, { path, search = '', badges, pageBadges, waiting, showApprovals }: NavState): NavModel {
  // Every entry starts inactive: once all are known, only the closest match is marked (`activeEntry`).
  const head: NavEntry[] = [{ key: 'nav:dashboard', label: dashboardTitle(manifest), icon: LayoutDashboard, to: '/', active: false }]
  if (showApprovals) {
    head.push({ key: 'nav:approvals', label: t('shell.approvals'), icon: ShieldCheck, to: '/approvals', active: false, ...(waiting ? { badge: { text: String(waiting) } } : {}) })
  }

  // Each entry with its weight inside its group.
  type Weighted = { order: number; entry: NavEntry }
  const named: [string, Weighted[], Weighted[], Weighted[]][] = []
  const section = (name: string | null | undefined) => {
    // `''` is the default section.
    const title = name ?? ''
    return named.find(([group]) => group === title) ?? named[named.push([title, [], [], []]) - 1]
  }
  for (const resource of manifest.resources) {
    if (resource.in_navigation === false) continue
    const badge = badges[resource.slug]
    section(resource.group)[1].push({ order: resource.nav_order ?? 0, entry: {
      key: `nav:resource:${resource.slug}`,
      label: appText(resource.plural_label),
      icon: (resource.icon && resourceIcons[resource.icon]) || Database,
      to: homePath(resource),
      // A resource's entry stands for all of its lists and records, whatever view its link opens.
      match: spaPath.list(resource.slug),
      active: false,
      ...(badge ? { badge: { text: String(compactCount(badge.count, badge.exact)), tone: badge.tone, label: resourceBadgeLabel(badge, resource) } } : {}),
    } })
  }
  for (const item of manifest.nav ?? []) {
    section(item.group)[2].push({ order: item.nav_order ?? 0, entry: {
      key: `nav:link:${item.key}`,
      label: appText(item.label),
      icon: (item.icon && resourceIcons[item.icon]) || LinkIcon,
      ...(item.spa ? { to: item.spa } : { item }),
      active: false,
    } })
  }
  for (const page of manifest.pages ?? []) {
    if (!page.nav) continue
    const to = `/pages/${encodeURIComponent(page.id)}`
    const badge = pageBadges[page.id]
    section(page.group)[3].push({ order: page.nav_order ?? 0, entry: {
      key: `nav:page:${page.id}`,
      label: appText(page.title),
      icon: (page.icon && resourceIcons[page.icon]) || LayoutDashboard,
      to,
      active: false,
      ...(badge
        ? { badge: { text: String(compactCount(badge.count, badge.exact)), tone: badge.tone, label: t('shell.badge', { total: formatCount(badge.count, badge.exact), count: badge.count, label: { app: badge.label ?? page.title } }) } }
        : {}),
    } })
  }
  const order = manifest.panel.menu_order ?? []
  if (order.length) {
    const rank = (group: string) => (order.includes(group) ? order.indexOf(group) : order.length)
    named.sort(([a], [b]) => rank(a) - rank(b))
  }
  // A group's key is the server's, from its raw name; the default group's is fixed.
  const keys = manifest.panel.group_keys
  const groups = named.map(([name, resources, links, pages]): NavGroup => ({
    key: name ? `nav:group:${keys[name]}` : 'nav:group:resources',
    title: name ? appText(name) : t('shell.resources'),
    // `Array.prototype.sort` is stable, and an `i32` difference never overflows a number.
    entries: [...resources, ...links, ...pages].sort((a, b) => a.order - b.order).map(({ entry }) => entry),
  }))

  const governance: NavEntry[] = []
  if (readsAudit(manifest.actor)) governance.push({ key: 'nav:audit', label: t('shell.audit_log'), icon: ScrollText, to: '/audit', active: false })
  if (hasTokensPage(manifest)) governance.push({ key: 'nav:tokens', label: t('shell.tokens'), icon: KeyRound, to: '/tokens', active: false })
  const model: NavModel = {
    head,
    groups,
    governance: governance.length ? { key: 'nav:group:governance', title: t('shell.governance'), entries: governance } : null,
  }
  const best = activeEntry([...head, ...groups.flatMap((group) => group.entries), ...governance], path, search)
  if (best) best.active = true
  return model
}

/**
 * The entry the URL is on: the closest `linkMatch` of the in-app entries (the first of equals),
 * so two links to one path never both light up, and a link whose query the URL lacks never does.
 */
function activeEntry(entries: NavEntry[], path: string, search: string): NavEntry | null {
  let best: NavEntry | null = null
  let bestScore = -1
  for (const entry of entries) {
    const to = entry.match ?? entry.to
    if (entry.item || to === undefined) continue
    const score = linkMatch(path, search, to)
    if (score !== null && score > bestScore) {
      best = entry
      bestScore = score
    }
  }
  return best
}
