export const THEMES = [
  { k: 'dark', label: 'Dark', bg: '#000000', fg: '#f2f2f2', line: '#222222' },
  { k: 'light', label: 'Light', bg: '#ffffff', fg: '#141414', line: '#d9d9d9' },
  { k: 'warm', label: 'Warm dark', bg: '#14110d', fg: '#f5ecdd', line: '#352d25' },
  { k: 'cool', label: 'Cool dark', bg: '#0a0e15', fg: '#e9eef7', line: '#253243' },
  { k: 'sepia', label: 'Sepia', bg: '#f4ecd8', fg: '#2a2114', line: '#d0c19f' },
  { k: 'contrast', label: 'High contrast', bg: '#000000', fg: '#ffffff', line: '#ffff00' },
] as const

export type ThemeKey = (typeof THEMES)[number]['k']

/** Apply a theme to every window. The choice is saved in the app settings; localStorage only avoids a flash at start. */
export function applyTheme(t: string | undefined | null) {
  const k = THEMES.some((x) => x.k === t) ? (t as string) : 'dark'
  if (k === 'dark') delete document.documentElement.dataset.theme
  else document.documentElement.dataset.theme = k
  try {
    localStorage.setItem('mc-theme', k)
  } catch {
    /* ignore */
  }
}

export function applyCachedTheme() {
  try {
    applyTheme(localStorage.getItem('mc-theme'))
  } catch {
    /* ignore */
  }
}
