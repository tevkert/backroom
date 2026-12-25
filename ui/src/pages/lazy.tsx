import type { Manifest } from '../api/types'
import type { ComponentProps } from 'react'
import { Skeleton } from '../components/ui'
import { splitComponent } from '../lib/split'

/**
 * The screens loaded on demand: each is its own part of the bundle, fetched when a navigation to
 * it starts (its route preload waits for it beside its data) or when it first renders. Their route
 * preloads and URL helpers live in the entry (`routes.ts`, `exploreQuery.ts`), so importing those
 * never pulls a screen back in.
 */

/** A screen's placeholder while its code loads: a plain card-sized block. */
const screenPlaceholder = () => <Skeleton className="h-72 rounded-lg" />

export const approvals = splitComponent<{ manifest: Manifest }>(() => import('./Approvals').then((module) => module.Approvals), screenPlaceholder)
export const audit = splitComponent<{ manifest: Manifest }>(() => import('./Audit').then((module) => module.Audit), screenPlaceholder)

type ExploreProps = ComponentProps<typeof import('./Explore').Explore>
export const explore = splitComponent<ExploreProps>(() => import('./Explore').then((module) => module.Explore), screenPlaceholder)

export const ImportSheet = splitComponent<ComponentProps<typeof import('./Import').ImportSheet>>(() => import('./Import').then((module) => module.ImportSheet), screenPlaceholder).Component
export const ImportReview = splitComponent<ComponentProps<typeof import('./Import').ImportReview>>(() => import('./Import').then((module) => module.ImportReview), screenPlaceholder).Component
