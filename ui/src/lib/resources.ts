import { createContext, useContext } from 'react'
import type { ResourceSchema } from '../api/types'

/**
 * The manifest's resources, for widgets deep inside a form or a cell that open another
 * resource (the inline create dialog, the record peek). Empty outside the shell.
 */
export const FormDay = createContext<string | undefined>(undefined)
export const ResourcesContext = createContext<ResourceSchema[]>([])

export const useResources = () => useContext(ResourcesContext)

/** The resource `slug` names, when the manifest lists it. */
export const useResource = (slug: string | null | undefined) => {
  const resources = useResources()
  return slug ? resources.find((candidate) => candidate.slug === slug) : undefined
}
