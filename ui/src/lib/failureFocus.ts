import { useEffect, useRef } from 'react'
import type { ApiError } from '../api/client'

/**
 * The ref of the alert that says why a write failed. Each failed attempt moves focus to it, and so
 * scrolls it into view: Save sits at the bottom of a form as long as the screen or longer, and the
 * alert at its top. A failure that names fields leaves focus to the form, which goes to the first.
 */
export function useFailureFocus(failure: ApiError | null | undefined) {
  const alert = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (failure && !Object.keys(failure.body.fields ?? {}).length) alert.current?.focus()
  }, [failure])
  return alert
}
