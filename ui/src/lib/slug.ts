/**
 * The slug a `slug_from` field gets when it's left empty: a port of laravel-rust's (unchanged from 0.1.5 to 0.3.0)
 * `Str::slug`, for the form's placeholder (the server stays authoritative).
 *
 * `@` becomes `-at-`, the text is lowercased, letters and numbers (`\p{Alphabetic}` or `\p{N}`,
 * which is Rust's `char::is_alphanumeric`) are kept, and whitespace, `-` and `_` separate words;
 * everything else is dropped.
 */
export function slug(text: string): string {
  const value = text.replace(/@/g, '-at-').toLowerCase()
  let out = ''
  let separates = false
  for (const char of value) {
    if (/[\p{Alphabetic}\p{N}]/u.test(char)) {
      if (separates && out) out += '-'
      out += char
      separates = false
    } else if (char === '-' || char === '_' || /\s/u.test(char)) {
      separates = true
    }
  }
  return out
}

/** Whether `source` is a portable pattern the server published (`x-admin.rules`), and the value matches. */
export function matchesPattern(source: string, value: string): boolean {
  try {
    return new RegExp(source, 'u').test(value)
  } catch {
    return true
  }
}
