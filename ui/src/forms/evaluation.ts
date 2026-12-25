import { useLayoutEffect, useRef, useState } from 'react'
import { exactJson, request } from '../api/client'
import { apiPath } from '../api/paths'
import type { EvaluationReply } from '../api/wire.generated'
import { currentGeneration } from '../lib/data'

type Snapshot = { signature: string; reply?: EvaluationReply; error?: string; cancelled?: boolean }

// One request per parsed trigger snapshot. Cleanup also fences a transport that
// already delivered a response when the abort reached it.
export function useEvaluation(slug: string | undefined, id: string | undefined, version: string | null | undefined, epoch: number, inputs: unknown[] | undefined, data: Record<string, unknown>, apply: (reply: EvaluationReply) => void) {
  const [snapshot, set] = useState<Snapshot>()
  const [retry, again] = useState(0)
  const generation = currentGeneration()
  const signature = inputs && exactJson([slug, id, version, epoch, generation, inputs, retry])
  const active = useRef<AbortController | null>(null)
  const cancel = () => {
    active.current?.abort()
    // A failed save or a closed preview can leave the same draft on screen.
    // Let the user resume a cancelled read without starting one under a preview.
    if (signature && snapshot?.signature !== signature) set({ signature, cancelled: true })
  }
  const latest = useRef(apply)
  latest.current = apply
  useLayoutEffect(() => {
    set(undefined)
    if (!slug || !signature) return
    const controller = new AbortController()
    active.current = controller
    const current = () => active.current === controller && !controller.signal.aborted && generation === currentGeneration()
    const timer = setTimeout(async () => {
      if (!current()) return
      const path = id === undefined ? apiPath.collection(slug, 'evaluate') : apiPath.record(slug, id, '/evaluate')
      try {
        const reply = await request<EvaluationReply>('POST', path, { data }, version ? { 'If-Match': '"' + version + '"' } : {}, controller.signal, { current })
        if (current()) {
          set({ signature, reply })
          latest.current(reply)
        }
      } catch (reason) {
        if (current()) set({ signature, error: (reason as Error).message })
      }
    }, 250)
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  }, [signature])
  return { ...(snapshot?.signature === signature ? snapshot : undefined), cancel, retry: () => again(n => n + 1) }
}
