import { useEffect, useState } from 'react'

export type Theme = 'light' | 'dark' | 'system'

const KEY = 'backroom:theme'

function stored(): Theme {
  try {
    const value = localStorage.getItem(KEY)
    return value === 'light' || value === 'dark' ? value : 'system'
  } catch {
    return 'system'
  }
}

function apply(theme: Theme) {
  const dark = theme === 'dark' || (theme === 'system' && window.matchMedia?.('(prefers-color-scheme: dark)').matches)
  document.documentElement.classList.toggle('dark', Boolean(dark))
}

/** Applies the saved theme before the first render, so the page doesn't flash. */
export function initTheme() {
  apply(stored())
}

export function useTheme(): [Theme, (theme: Theme) => void] {
  const [theme, setTheme] = useState<Theme>(stored)
  useEffect(() => {
    apply(theme)
    try {
      if (theme === 'system') localStorage.removeItem(KEY)
      else localStorage.setItem(KEY, theme)
    } catch {
      // The choice still applies for this visit.
    }
    if (theme !== 'system') return
    const query = window.matchMedia?.('(prefers-color-scheme: dark)')
    const follow = () => apply('system')
    query?.addEventListener('change', follow)
    return () => query?.removeEventListener('change', follow)
  }, [theme])
  return [theme, setTheme]
}
