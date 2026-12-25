import { ArrowUp, Check, ChevronDown, CircleHelp, Eye, Hourglass, Loader2, RotateCcw, ShieldCheck, Square, X, Zap } from 'lucide-react'
import { type FormEvent, type KeyboardEvent, memo, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { AssistantManifest, Manifest } from '../api/types'
import { t } from '../i18n'
import { ask, type AssistantMode, current, type Entry, forget, modesOf, type Place, readMode, stop, subscribe, writeMode } from '../lib/assistant'
import { onGeneration } from '../lib/data'
import { renderMarkdown } from '../lib/markdown'
import { AssistantRequest } from './AssistantRequest'
import { Alert, Dialog, DropdownMenu } from './ui'

const STATES = {
  running: { Icon: Loader2, look: 'animate-spin text-muted-foreground', label: () => t('assistant.call_running') },
  done: { Icon: Check, look: 'text-positive', label: () => t('assistant.call_done') },
  waiting: { Icon: Hourglass, look: 'text-warning', label: () => t('assistant.call_waiting') },
  refused: { Icon: X, look: 'text-critical', label: () => t('assistant.call_refused') },
  lost: { Icon: CircleHelp, look: 'text-warning', label: () => t('assistant.call_lost') },
}

/** What a mode is called, what it means, and its icon inside the composer toolbar. */
const MODES: Record<AssistantMode, () => [label: string, hint: string]> = {
  read_only: () => [t('assistant.mode.read_only'), t('assistant.mode_help.read_only')],
  standard: () => [t('assistant.mode.standard'), t('assistant.mode_help.standard')],
  full: () => [t('assistant.mode.full'), t('assistant.mode_help.full')],
}

const MODE_ICONS = {
  read_only: { Icon: Eye, look: 'text-muted-foreground' },
  standard: { Icon: ShieldCheck, look: 'text-brand' },
  full: { Icon: Zap, look: 'text-warning' },
}

const Line = memo(function Line({ entry, manifest, onClose }: { entry: Entry; manifest: Manifest; onClose: () => void }) {
  switch (entry.kind) {
    case 'prompt':
      return <p data-prompt className="ml-10 self-end rounded-2xl rounded-br-sm border border-brand/20 bg-brand-soft px-3.5 py-2 text-sm text-foreground break-words whitespace-pre-wrap">{entry.text}</p>
    case 'answer':
      // The model may have read a page someone else wrote: its links are only text.
      return <div data-answer className="text-sm break-words">{renderMarkdown(entry.text, true)}</div>
    case 'call': {
      const { Icon, look, label } = STATES[entry.state]
      return (
        <div data-call={entry.state} className="flex items-start gap-2 text-xs text-muted-foreground">
          <Icon role="img" aria-label={entry.ended ?? label()} className={`mt-px size-3.5 shrink-0 ${entry.ended ? 'text-muted-foreground' : look}`} />
          <span className="min-w-0"><code className="font-mono break-all">{entry.name}</code>{entry.message && <span className="block">{entry.message}</span>}</span>
        </div>
      )
    }
    case 'request':
      return <AssistantRequest entry={entry} manifest={manifest} onClose={onClose} />
    case 'notice':
      return <Alert tone={entry.tone}>{entry.text}</Alert>
  }
})

/** A chat with the panel's assistant, in a sheet over the page. */
export function AssistantDrawer({ open, onClose, onBusy, limits, place, manifest }: { open: boolean; onClose: () => void; onBusy: (busy: boolean) => void; limits: AssistantManifest; place: Place; manifest: Manifest }) {
  const actorId = manifest.actor.id
  const { entries, running } = useSyncExternalStore(subscribe, current)
  const [draft, setDraft] = useState('')
  const [refusal, setRefusal] = useState<string | null>(null)
  const modes = modesOf(limits)
  const [chosen, setChosen] = useState(() => readMode(actorId, limits))
  // The panel may have narrowed what is on offer since.
  const mode = modes.includes(chosen) ? chosen : readMode(actorId, limits)
  const log = useRef<HTMLDivElement>(null)
  const message = useRef<HTMLTextAreaElement>(null)
  /** Whether the end of the conversation is in view: new lines then keep it there. */
  const atEnd = useRef(true)
  const close = useRef(onClose)
  close.current = onClose
  const [dismiss] = useState(() => () => close.current())

  useEffect(() => onBusy(running), [running, onBusy])
  // Without its drawer (a sign-out, an assistant taken away) nobody reads the answer.
  useEffect(() => forget, [])
  // Nor is what one person typed left for the next.
  useEffect(() => onGeneration(() => { setDraft(''); setRefusal(null) }), [])
  useEffect(() => {
    const box = log.current?.parentElement
    if (!open || !box) return
    const onScroll = () => { atEnd.current = box.scrollHeight - box.scrollTop - box.clientHeight < 48 }
    box.addEventListener('scroll', onScroll, { passive: true })
    return () => box.removeEventListener('scroll', onScroll)
  }, [open])
  useLayoutEffect(() => {
    const box = log.current?.parentElement
    // A welcome is read from its start, a conversation at its end.
    if (open && box && atEnd.current) box.scrollTop = entries.length ? box.scrollHeight : 0
  }, [open, entries])
  useLayoutEffect(() => {
    const input = message.current
    if (!input) return
    input.style.height = 'auto'
    if (input.scrollHeight > 0) input.style.height = `${Math.min(input.scrollHeight, 192)}px`
  }, [draft, open])

  // Send and Stop take turns, and the one that had the focus is gone.
  useEffect(() => {
    if (message.current && document.activeElement === document.body) message.current.focus()
  }, [running])

  const prompt = draft.trim()
  const tooLong = [...prompt].length > limits.max_prompt_chars
  /** Asks `text`; answers whether it was taken, and shows why it wasn't. */
  const submit = async (text: string): Promise<boolean> => {
    setRefusal(null)
    atEnd.current = true
    const refused = await ask(text, place, limits, mode)
    if (refused !== null) setRefusal(refused)
    return refused === null
  }
  const send = (event?: FormEvent) => {
    event?.preventDefault()
    if (running || !prompt || tooLong) return
    setDraft('')
    // A refused message returns to its box, unless the person typed another meanwhile. (A refused
    // suggestion is offered again as it was.)
    void submit(prompt).then((taken) => taken || setDraft((typed) => typed || prompt))
  }
  const onKey = (event: KeyboardEvent) => {
    // An Enter that ends a composition (Japanese, Chinese) belongs to the input method.
    if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing) return
    event.preventDefault()
    send()
  }
  const ModeIcon = MODE_ICONS[mode].Icon

  return (
    <Dialog
      open={open}
      onClose={onClose}
      size="sheet"
      full
      plainFooter
      scrollFocusable
      title={limits.name ?? t('assistant.title')}
      footer={
        <form onSubmit={send} className="w-full space-y-2">
          {refusal && <Alert tone="critical">{refusal}</Alert>}
          {tooLong && <Alert tone="warning">{t('assistant.too_long', { max: limits.max_prompt_chars })}</Alert>}
          <div
            onClick={(event) => { if (event.target === event.currentTarget) message.current?.focus() }}
            className="rounded-xl border border-input bg-surface shadow-xs transition-[border-color,box-shadow] has-[textarea:focus]:border-ring has-[textarea:focus]:ring-3 has-[textarea:focus]:ring-ring/15"
          >
            <textarea
              ref={message}
              rows={2}
              aria-label={t('assistant.message')}
              placeholder={t('assistant.placeholder')}
              value={draft}
              onChange={(event) => setDraft(event.target.value)}
              onKeyDown={onKey}
              className="block max-h-48 min-h-14 w-full resize-none bg-transparent px-3.5 pt-3 pb-1.5 text-sm leading-relaxed text-foreground outline-none placeholder:text-muted-foreground"
            />
            <div className="flex flex-wrap items-center justify-between gap-2 px-2.5 pt-1 pb-2.5">
              {entries.length > 0 && !running && (
                <button
                  type="button"
                  onClick={() => { setRefusal(null); forget(); message.current?.focus() }}
                  className="inline-flex h-8 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  <RotateCcw aria-hidden="true" className="size-3.5" />
                  {t('assistant.new')}
                </button>
              )}
              <div className="ml-auto flex items-center gap-1.5">
                {/* An answer that is coming keeps the mode it began with. */}
                {modes.length > 1 && (
                  <DropdownMenu
                    up
                    align="end"
                    label={t('assistant.mode', { mode: MODES[mode]()[0] })}
                    trigger={
                      <button
                        type="button"
                        data-mode={mode}
                        disabled={running}
                        aria-label={t('assistant.mode', { mode: MODES[mode]()[0] })}
                        className="inline-flex h-8 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
                      >
                        <ModeIcon aria-hidden="true" className={`size-3.5 shrink-0 ${MODE_ICONS[mode].look}`} />
                        {MODES[mode]()[0]}
                        <ChevronDown aria-hidden="true" className="size-3.5 opacity-70" />
                      </button>
                    }
                    items={modes.map((option) => {
                      const [label, hint] = MODES[option]()
                      return { label, hint, checked: option === mode, onSelect: () => { setChosen(option); writeMode(actorId, option) } }
                    })}
                  />
                )}
                {running ? (
                  <button
                    key="stop"
                    type="button"
                    aria-label={t('assistant.stop')}
                    title={t('assistant.stop')}
                    onClick={stop}
                    className="inline-flex size-8 shrink-0 items-center justify-center rounded-md bg-foreground text-background shadow-xs transition-colors hover:bg-foreground/90 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-1 focus-visible:ring-offset-surface"
                  >
                    <Square aria-hidden="true" className="size-3 fill-current" />
                  </button>
                ) : (
                  <button
                    key="send"
                    type="submit"
                    disabled={!prompt || tooLong}
                    aria-label={t('assistant.send')}
                    title={t('assistant.send')}
                    className="inline-flex size-8 shrink-0 items-center justify-center rounded-md bg-brand text-brand-foreground shadow-xs transition-[background-color,opacity] hover:bg-brand-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-1 focus-visible:ring-offset-surface disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    <ArrowUp aria-hidden="true" className="size-4" />
                  </button>
                )}
              </div>
            </div>
          </div>
        </form>
      }
    >
      {entries.length === 0 && (
        <div data-welcome className="space-y-2.5">
          {limits.welcome && <p className="text-sm break-words whitespace-pre-line text-muted-foreground">{limits.welcome}</p>}
          {limits.suggestions?.map((text) => (
            <button key={text} type="button" onClick={() => void submit(text)} className="block w-full rounded-xl border border-border bg-surface px-3.5 py-2.5 text-left text-sm break-words transition-colors hover:border-brand/35 hover:bg-brand-soft/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">{text}</button>
          ))}
        </div>
      )}
      <div ref={log} role="log" aria-live="off" aria-busy={running} aria-label={t('assistant.conversation')} className="flex flex-col gap-3">
        {entries.map((entry, index) => <Line key={index} entry={entry} manifest={manifest} onClose={dismiss} />)}
        {running && entries.at(-1)?.kind === 'prompt' && <p data-thinking className="flex items-center gap-2 text-sm text-muted-foreground"><Loader2 aria-hidden="true" className="size-4 animate-spin" />{t('assistant.thinking')}</p>}
      </div>
    </Dialog>
  )
}
