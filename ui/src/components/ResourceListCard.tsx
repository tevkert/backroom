import { useState } from 'react'
import type { Manifest, ResourceListEntry } from '../api/types'
import { CompactList } from './RelatedTab'

function ResourceListCard({ manifest, list }: { manifest: Manifest; list: ResourceListEntry }) {
  const [page, onPage] = useState(1)
  return <CompactList manifest={manifest} card={list} page={page} onPage={onPage} />
}

/** Keep each card's controls local, even when two boards share the same list read. */
export function ResourceLists({ manifest, lists }: { manifest: Manifest; lists?: ResourceListEntry[] }) {
  return lists?.map((list) => (
    <div key={JSON.stringify([list.id, list.resource, list.query])} className="mt-4">
      <ResourceListCard manifest={manifest} list={list} />
    </div>
  ))
}
