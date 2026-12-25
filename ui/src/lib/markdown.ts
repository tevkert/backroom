import { createElement, type ReactNode } from 'react'

/**
 * A CommonMark subset, with GitHub's pipe tables, rendered as React elements, never an HTML string. Links get an
 * `href` only for `http:`, `https:` and `mailto:`; an image is a link labelled with its alt text,
 * so the browser never loads one; raw HTML is text. The work is bounded (S10): past 100,000
 * characters, a 10,000-character line, quotes or inline elements (code spans and image links
 * included) nested deeper than 4, or 5,000 elements, the whole source shows as plain text. Each
 * text run's delimiters are found in one forward pass per kind (backtick runs indexed once by width),
 * so a run of n characters costs O(n) per nesting level, at most 5n. With `inert`, a link is its
 * label and its address as text, for words nobody in the panel wrote.
 */
const OVER = Symbol()
const LIST = /^ {0,3}([-*+]|(\d{1,9})[.)])(?:[ \t]+(.*))?$/
const FENCE = /^ {0,3}(`{3,}|~{3,})/
const HEADING = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$/
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/
const QUOTE = /^ {0,3}>/
const WORD = /[\p{L}\p{N}]/u
/** The cells of a table's row. `\\|` is a pipe inside one, in code too. */
const cells = (line: string) => line.trim().replace(/\\\|/g, '\0').replace(/^\||\|$/g, '').split('|').map((cell) => cell.replaceAll('\0', '|').trim())
/** The marks under the header (`---`, `:-:`) of a table that starts at `at`, one per column, or `null`. */
const tableAt = (source: string[], at: number) => {
  const under = source[at + 1]
  if (!source[at].includes('|') || !under?.includes('|') || /[^-:|\s]/.test(under)) return null
  const marks = cells(under)
  return marks.every((mark) => /^:?-+:?$/.test(mark)) && marks.length === cells(source[at]).length ? marks : null
}
const opens = (source: string[], at: number) => [FENCE, HEADING, RULE, QUOTE, LIST].some((pattern) => pattern.test(source[at])) || tableAt(source, at) !== null
/** Characters the delimiter scans examined in the last render (the work bound; test builds read it). */
let scanned = 0
if (__BACKROOM_TEST__ && typeof window !== 'undefined') (window as unknown as { __backroomMarkdown?: object }).__backroomMarkdown = { scanned: () => scanned }

export function renderMarkdown(text: string, inert = false): ReactNode {
  scanned = 0
  let made = 0
  const el = (type: string, props: object | null, ...children: ReactNode[]) => {
    if (++made > 5000) throw OVER
    return createElement(type, { key: made, ...props }, ...children)
  }
  const deeper = (depth: number) => {
    if (depth > 4) throw OVER
    return depth + 1
  }

  /** One text run, scanned forward once. Each delimiter's next closer is remembered, so a run is linear. */
  const inline = (run: string, depth: number): ReactNode[] => {
    const next = deeper(depth)
    const out: ReactNode[] = []
    const found: Record<string, number> = {}
    // Backtick runs by width, in order, found in one pass; each width's cursor only moves forward.
    const ticks = new Map<number, number[]>()
    const cursors = new Map<number, number>()
    for (let index = 0; index < run.length; ) {
      scanned++
      if (run[index] !== '`') {
        index++
        continue
      }
      let width = 1
      while (run[index + width] === '`') width++
      scanned += width - 1
      const starts = ticks.get(width)
      if (starts) starts.push(index)
      else ticks.set(width, [index])
      index += width
    }
    /** The next backtick run of exactly `width` from `from`, or -1. */
    const tickCloser = (width: number, from: number) => {
      const starts = ticks.get(width) ?? []
      let cursor = cursors.get(width) ?? 0
      while (cursor < starts.length && starts[cursor] < from) {
        scanned++
        cursor++
      }
      cursors.set(width, cursor)
      return cursor < starts.length ? starts[cursor] : -1
    }
    let plain = ''
    let at = 0
    // Every inline element here sits at nesting level `next`: code spans and image links too.
    const emit = (node: ReactNode, to: number) => {
      if (next > 4) throw OVER
      out.push(plain, node)
      plain = ''
      at = to
    }
    /** The first index from `from` where `mark` closes (`fits`), or -1. */
    const closer = (mark: string, from: number, fits: (index: number) => boolean) => {
      let index = found[mark]
      if (index === undefined || (index >= 0 && index < from)) {
        const start = from
        for (index = run.indexOf(mark, from); index >= 0 && !fits(index); ) index = run.indexOf(mark, index + 1)
        scanned += (index < 0 ? run.length : index) - start
        found[mark] = index
      }
      return index
    }
    while (at < run.length) {
      const char = run[at]
      const after = run[at + 1] ?? ''
      if (char === '\\' && /[!-/:-@[-`{-~]/.test(after)) {
        plain += after
        at += 2
        continue
      }
      if (char === '`' || char === '*' || char === '_') {
        let width = 1
        while (char === '`' && run[at + width] === '`') width++
        if (char !== '`' && after === char) width = 2
        const mark = char.repeat(width)
        const inner = at + width
        const end = char === '`'
          ? tickCloser(width, inner)
          : (char === '_' && WORD.test(run[at - 1] ?? '')) || /\s/.test(run[inner] ?? ' ')
            ? -1
            : closer(mark, inner + 1, (index) => !/\s/.test(run[index - 1]) && run[index - 1] !== char && run[index + width] !== char && !(char === '_' && WORD.test(run[index + width] ?? '')))
        if (end < 0) {
          plain += mark
          at = inner
        } else {
          const body = run.slice(inner, end)
          emit(char === '`' ? el('code', null, body.replace(/^ (.*) $/, '$1')) : el(width > 1 ? 'strong' : 'em', null, ...inline(body, next)), end + width)
        }
        continue
      }
      const image = char === '!' && after === '['
      if (char === '[' || image) {
        const start = at + (image ? 2 : 1)
        const close = closer(']', start, () => true)
        const end = close >= 0 && run[close + 1] === '(' ? closer(')', close + 2, () => true) : -1
        if (end >= 0) {
          const label = run.slice(start, close)
          const url = run.slice(close + 2, end).trim().split(/\s/)[0].replace(/^<(.*)>$/, '$1').replace(/\\([!-/:-@[-`{-~])/g, '$1')
          const shown = image ? [label] : inline(label, next)
          if (inert) {
            emit(el('span', null, ...shown, !url || url === label ? '' : ` (${url})`), end + 1)
            continue
          }
          emit(/^(https?|mailto):/i.test(url) ? el('a', { href: url, target: '_blank', rel: 'noopener noreferrer nofollow' }, ...shown) : el('span', null, ...shown), end + 1)
          continue
        }
      }
      plain += char
      at++
    }
    out.push(plain)
    return out.filter((node) => node !== '')
  }

  const blocks = (source: string[], depth: number): ReactNode[] => {
    const next = deeper(depth)
    const out: ReactNode[] = []
    for (let at = 0; at < source.length; ) {
      const line = source[at]
      let match: RegExpExecArray | null
      let marks: string[] | null
      const body: string[] = []
      if (!line.trim()) at++
      else if ((match = FENCE.exec(line))) {
        while (++at < source.length && !source[at].trimStart().startsWith(match[1])) body.push(source[at])
        at++
        out.push(el('pre', null, el('code', null, body.join('\n'))))
      } else if ((match = HEADING.exec(line))) {
        out.push(el(`h${match[1].length}`, null, ...inline(match[2] ?? '', 0)))
        at++
      } else if (RULE.test(line)) {
        out.push(el('hr', null))
        at++
      } else if (QUOTE.test(line)) {
        while (at < source.length && QUOTE.test(source[at])) body.push(source[at++].replace(/^ {0,3}> ?/, ''))
        out.push(el('blockquote', null, ...blocks(body, next)))
      } else if ((match = LIST.exec(line))) {
        const ordered = match[2] !== undefined
        for (let item; at < source.length && source[at].trim(); at++) {
          if ((item = LIST.exec(source[at])) && (item[2] !== undefined) === ordered) body.push(item[3] ?? '')
          else if (opens(source, at)) break
          else body[body.length - 1] += ` ${source[at].trim()}`
        }
        const start = Number(match[2])
        out.push(el(ordered ? 'ol' : 'ul', ordered && start !== 1 ? { start } : null, ...body.map((item) => el('li', null, ...inline(item.trim(), 0)))))
      } else if ((marks = tableAt(source, at))) {
        const row = (type: string, line: string) => {
          const found = cells(line)
          // A row has as many cells as the header, whatever was written.
          return el('tr', null, ...marks!.map((mark, index) => el(type, { className: `border px-2 py-1 ${!mark.endsWith(':') ? 'text-left' : mark[0] === ':' ? 'text-center' : 'text-right'}` }, ...inline(found[index] ?? '', 0))))
        }
        const head = row('th', line)
        const rows: ReactNode[] = []
        for (at += 2; at < source.length && source[at].includes('|') && !opens(source, at); at++) rows.push(row('td', source[at]))
        // Words stay whole and a wide table scrolls: `.md` breaks them anywhere, down to a letter a line.
        out.push(el('div', { className: 'my-2 overflow-x-auto' }, el('table', { className: 'w-full border-collapse text-xs wrap-normal tabular-nums' }, el('thead', { className: 'bg-table-head text-muted-foreground' }, head), el('tbody', null, ...rows))))
      } else {
        while (at < source.length && source[at].trim() && (!body.length || !opens(source, at))) body.push(source[at++].trim())
        out.push(el('p', null, ...inline(body.join(' '), 0)))
      }
    }
    return out
  }

  try {
    if (text.length > 100_000) throw OVER
    const lines = text.split(/\r?\n/)
    if (lines.some((line) => line.length > 10_000)) throw OVER
    return createElement('div', { className: 'md' }, ...blocks(lines, 0))
  } catch (error) {
    if (error !== OVER) throw error
    return createElement('div', { className: 'whitespace-pre-wrap break-words' }, text)
  }
}
