import { useContext, useEffect, useRef, useState } from 'react'
import { ApiError, api, bootstrap, withIdentity } from '../api/client'
import { apiPath } from '../api/paths'
import type { ActionSchema, ImportReport, JsonSchema, ResourceSchema, RunView } from '../api/types'
import type { ImportMode, ImportSummary } from '../api/wire.generated'
import { ActionFiles } from '../components/ActionFiles'
import { newKey } from '../components/SecretReveal'
import { useConfirm, useToast } from '../components/feedback'
import { Button, Card, Dialog, ReadOnlySession, Select } from '../components/ui'
import { lostUpload, uploadHints, withTokens } from '../lib/actionFiles'
import { startWrite, writeLanded } from '../lib/data'
import { watchRun } from '../lib/runs'
import { formatDateTime, orList, roleLabel } from '../lib/utils'
import { navigate } from '../router'
import { serverText, t } from '../i18n'

const modeLabel = (mode: ImportMode) => t(`action.import_mode_${mode}`)

function usePresent() {
  const present = useRef(true)
  useEffect(() => {
    present.current = true
    return () => { present.current = false }
  }, [])
  return present
}

function openRun(id: string) {
  watchRun(id)
  navigate(`/runs/${encodeURIComponent(id)}`)
}

export function ImportSheet({ slug, action, onClose }: { slug: string; action: ActionSchema; onClose: () => void }) {
  const options = action.import_options!
  const properties = (action.input_schema as JsonSchema).properties
  const hints = uploadHints(properties?.file ?? {})
  const formats = (properties?.format?.enum ?? []).filter((item): item is string => item === 'csv' || item === 'jsonl')
  const [mode, setMode] = useState(options.modes[0])
  const [file, setFile] = useState<File>()
  const [format, setFormat] = useState('')
  const [delimiter, setDelimiter] = useState(',')
  const [columns, setColumns] = useState('')
  const [error, setError] = useState('')
  const errorRef = useRef<HTMLParagraphElement>(null)
  useEffect(() => {
    if (!error) return
    errorRef.current?.focus()
    errorRef.current?.scrollIntoView?.({ block: 'nearest' })
  }, [error])
  const [busy, setBusy] = useState(false)
  const pending = useRef(false)
  const tokens = useRef(new Map<File, Promise<string>>())
  const attempt = useRef<{ input: string; key: string } | null>(null)
  const present = usePresent()
  const readOnly = useContext(ReadOnlySession)
  const extension = file?.name.split('.').pop()?.toLowerCase()
  const selected = format || (formats.length === 1 ? formats[0] : extension)
  const valid = selected && formats.includes(selected)
  const template = withIdentity(bootstrap.apiBase + apiPath.collection(slug, 'import-template', `?mode=${mode}`))

  async function check() {
    if (!file || !mode || !valid || pending.current || readOnly) return
    let map: unknown
    if (columns.trim()) {
      try { map = JSON.parse(columns) } catch { map = null }
      if (!map || Array.isArray(map) || typeof map !== 'object' || Object.values(map).some((value) => typeof value !== 'string')) {
        setError(t('import.bad_columns'))
        return
      }
    }
    const ticket = startWrite(`action:${slug}:${action.name}`)
    const current = () => present.current && writeLanded(ticket, [])
    pending.current = true
    setBusy(true)
    setError('')
    try {
      const input = await withTokens(slug, action.name, {
        file, mode, format: selected, ...(selected === 'csv' ? { delimiter } : {}), ...(map ? { columns: map } : {}),
      }, tokens.current)
      if (!current()) return
      // An uncertain retry uses the same token and key. Changing the file or
      // any option starts a different request, even with the same filename.
      const key = JSON.stringify(input)
      if (attempt.current?.input !== key) attempt.current = { input: key, key: newKey() }
      const result = await api.post<{ run_id?: string }>(apiPath.action(slug, action.name), {
        target_ids: [], input, idempotency_key: attempt.current.key,
      })
      if (!current()) return
      if (!result.run_id) throw new Error(t('run.result_unavailable'))
      onClose()
      openRun(result.run_id)
    } catch (reason) {
      if (reason instanceof ApiError && lostUpload(reason)) tokens.current.clear()
      if (current()) setError((reason as Error).message)
    } finally {
      pending.current = false
      if (current()) setBusy(false)
    }
  }

  return (
    <Dialog open size="sheet" title={action.label} description={action.description} onClose={onClose}
      footer={<Button disabled={!file || !mode || !valid || busy || readOnly} onClick={check}>{t('import.check')}</Button>}>
      <fieldset disabled={busy || readOnly} className="space-y-5" data-import-sheet>
        <label className="block space-y-2">{t('action.import_mode')}
          <Select value={mode} onChange={(e) => setMode(e.target.value as ImportMode)}>
            {options.modes.map((value) => <option key={value} value={value}>{modeLabel(value)}</option>)}
          </Select>
        </label>
        {options.csv_template_modes.includes(mode) && !readOnly && (
          <a className="block font-medium text-brand hover:underline" href={template} download>{t('import.template')}</a>
        )}
        <div className="space-y-2">
          <p id="import-file">{t('action.import_file')}</p>
          {hints && <ActionFiles labelledBy="import-file" hints={hints} value={file} disabled={busy || readOnly} nullable={false}
            onChange={(chosen) => {
              setFile(chosen instanceof File ? chosen : undefined)
              setDelimiter(',')
              setError('')
              tokens.current.clear()
              attempt.current = null
            }} />}
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <label>{t('action.import_format')}
            <Select value={format} onChange={(e) => { setFormat(e.target.value); setDelimiter(',') }}>
              <option value="">{t('import.automatic')}</option>
              {formats.map((value) => <option key={value} value={value}>{value.toUpperCase()}</option>)}
            </Select>
          </label>
          {selected === 'csv' && <label>{t('action.import_delimiter')}
            <Select value={delimiter} onChange={(e) => setDelimiter(e.target.value)}>
              {[[',', 'comma'], [';', 'semicolon'], ['\t', 'tab']].map(([value, name]) =>
                <option key={name} value={value}>{t(`action.import_${name}`)}</option>)}
            </Select>
          </label>}
        </div>
        {file && !valid && <p role="status">{t('import.choose_format')}</p>}
        <details>
          <summary className="cursor-pointer font-medium">{t('import.advanced')}</summary>
          <label className="mt-3 block">{t('action.import_columns_help')}
            <textarea className="mt-2 block w-full rounded-md border p-2 font-mono" rows={4} placeholder="{}" value={columns} onChange={(e) => setColumns(e.target.value)} />
          </label>
        </details>
        {error && <p ref={errorRef} tabIndex={-1} role="alert" className="break-words text-critical outline-none">{error}</p>}
        {readOnly && <p role="status">{t('impersonation.ui.read_only_action')}</p>}
      </fieldset>
    </Dialog>
  )
}

function Counts({ entries }: { entries: [string, string | number][] }) {
  return <dl className="grid gap-3 sm:grid-cols-3">{entries.map(([key, value]) => (
    <div key={key} className="min-w-0"><dt className="text-muted-foreground">{t(key)}</dt>
      <dd className="break-words font-medium tabular-nums">{value}</dd></div>
  ))}</dl>
}

const show = (value: unknown) => value === undefined ? t('import.missing') : JSON.stringify(value)

function Report({ report }: { report: ImportReport }) {
  const mappings = report.mappings?.map(({ header, field, lookup }) => `${header} → ${field}${lookup ? '.' + lookup : ''}`)
  return (
    <Card data-import-review className="space-y-4 break-words p-5">
      <h2 className="font-medium">{report.file.name} · {report.format.toUpperCase()}</h2>
      <Counts entries={[
        ['approval.import_mode', modeLabel(report.mode)], ['approval.import_match', report.match_on ?? '—'], ['approval.import_rows', report.rows],
        ['import.create', report.would_create], ['import.update', report.would_update], ['import.unchanged', report.unchanged],
        ['approval.import_invalid', report.invalid], ['approval.import_would_write', report.would_write], ['approval.import_write_bound', report.write_bound],
      ]} />
      <div>
        <h3 className="font-medium">{t('action.import_columns')}</h3>
        <p>{(mappings ?? report.columns).join(', ')}</p>
        {report.mappings_truncated && <p>{t('import.more')}</p>}
        {report.writes && (['create', 'update'] as const).map((op) =>
          <p key={op}>{modeLabel(op)} · {report.writes?.[op].join(', ') || '—'}</p>)}
        {report.ignored_columns.map(({ column, reason }) => <p key={column}>{column} · {t(`import.${reason}`)}</p>)}
      </div>
      {report.sample_errors.map((error) => (
        <p key={error.row} className="border-l-2 pl-3">{t('import.row', { row: error.row, line: error.line })} · {error.field} · {serverText(error.message)}</p>
      ))}
      {report.sample_changes.map((row) => (
        <div key={row.row} className="border-l-2 pl-3">
          <p className="font-medium">{t('import.row', { row: row.row, line: row.line })} · {modeLabel(row.op)}</p>
          {row.changes.map((cell) => <p key={cell.field}>{cell.field} · <code>{show(cell.before)} → {show(cell.after)}</code></p>)}
          {row.changes_hidden > 0 && <p>{t('import.hidden', { count: row.changes_hidden })}</p>}
        </div>
      ))}
      {(report.samples_truncated || report.errors_truncated) && <p>{t('import.more')}</p>}
      <p className="text-muted-foreground">{t('import.validation')}</p>
      {report.approval.above != null && <p>{t('import.threshold', { count: report.approval.above })}</p>}
    </Card>
  )
}

function Commit({ run, report, again }: { run: RunView; report: ImportReport; again?: () => void }) {
  const toast = useToast()
  const confirm = useConfirm()
  const present = usePresent()
  const [busy, setBusy] = useState(false)
  const [blocked, setBlocked] = useState('')
  const readOnly = useContext(ReadOnlySession)
  const deadline = Date.parse(report.commit_by)
  const [expired, setExpired] = useState(!(deadline > Date.now()))
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>
    const update = () => {
      clearTimeout(timer)
      const left = deadline - Date.now()
      setExpired(!(left > 0))
      if (left > 0) timer = setTimeout(update, Math.min(left, 2_147_483_647))
    }
    update()
    document.addEventListener('visibilitychange', update)
    return () => { clearTimeout(timer); document.removeEventListener('visibilitychange', update) }
  }, [deadline])
  const reason = blocked || (readOnly ? t('import.refused') : !report.would_write ? t('import.empty') : expired ? t('import.expired') : '')
  async function commit() {
    if (busy || reason) return
    setBusy(true)
    let landed = () => true
    try {
      const { confirmed, reason } = await confirm({
        title: t('run.import_confirm', { count: report.would_write }),
        confirmLabel: t('run.import_commit'),
        reason: report.approval.required ? { label: t('approval.reason_label'), placeholder: t('approval.reason_placeholder'), maxLength: 2_000 } : undefined,
      })
      if (!confirmed || !present.current || !(deadline > Date.now())) return
      // Taken once it is sent: opening the question again never silences a commit on its way.
      const ticket = startWrite(`import:${run.id}`)
      landed = () => writeLanded(ticket, [])
      const receipt = await api.post<{ run_id?: string | null; approval_id?: string }>(apiPath.action(run.resource, '@import'), { input: { check: run.id }, ...(reason ? { reason } : {}) })
      if (!landed()) return
      // The review left the screen (another page, or the panel read it again under other rights): a
      // toast says that it was sent, so nobody commits it twice.
      if (!present.current) {
        const { run_id, approval_id } = receipt
        if (run_id) watchRun(run_id)
        toast({
          tone: 'positive',
          title: t('action.request_sent'),
          action: run_id
            ? { label: t('run.view_run'), onSelect: () => navigate(`/runs/${encodeURIComponent(run_id)}`) }
            : approval_id
              ? { label: t('approval.view_request'), onSelect: () => navigate(`/approvals/${encodeURIComponent(approval_id)}`) }
              : undefined,
        })
      } else if (receipt.run_id) openRun(receipt.run_id)
      else if (receipt.approval_id) navigate(`/approvals/${encodeURIComponent(receipt.approval_id)}`)
      else setBlocked(t('run.result_unavailable'))
    } catch (reason) {
      if (!landed()) return
      if (reason instanceof ApiError && [403, 404, 409, 422].includes(reason.status) && reason.body.key !== 'import.busy') setBlocked(reason.message)
      toast({ tone: 'critical', title: t('run.import_failed'), description: (reason as Error).message })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card data-import-commit className="flex items-center justify-between gap-4 p-5 max-sm:flex-col max-sm:items-stretch">
      <div role="status">
        <p className="font-medium">{reason || t('run.import_rows', { count: report.would_write })}</p>
        {!expired && <p>{t('import.deadline', { date: formatDateTime(report.commit_by) })}</p>}
        {report.approval.required && <p>{t('run.import_approval', { roles: orList(report.approval.roles.map(roleLabel)) })}</p>}
      </div>
      {reason ? again && <Button onClick={again}>{t('import.again')}</Button> : <Button disabled={busy} onClick={commit}>{t('run.import_commit')}</Button>}
    </Card>
  )
}

// Run data can also come from an older deployment. Validate the parts the
// review renders before offering a write based on them.
function usable(data: ImportReport) {
  const count = (n: unknown) => Number.isSafeInteger(n) && Number(n) >= 0
  const text = (value: unknown) => typeof value === 'string'
  const names = (values: unknown) => Array.isArray(values) && values.every(text)
  return text(data.file?.name) && ['csv', 'jsonl'].includes(data.format) && ['create', 'update', 'upsert'].includes(data.mode) &&
    (data.match_on == null || text(data.match_on)) && text(data.commit_by) && typeof data.approval?.required === 'boolean' &&
    names(data.approval.roles) && names(data.columns) && (!data.writes || (names(data.writes.create) && names(data.writes.update))) &&
    (!data.mappings || (Array.isArray(data.mappings) && data.mappings.every((m) => text(m?.header) && text(m.field) && (m.lookup == null || text(m.lookup))))) &&
    Array.isArray(data.ignored_columns) && data.ignored_columns.every((m) => text(m?.column) && text(m.reason)) &&
    Array.isArray(data.sample_errors) && data.sample_errors.every((e) => count(e?.row) && count(e.line) && text(e.message) && (e.field == null || text(e.field))) &&
    Array.isArray(data.sample_changes) && data.sample_changes.every((r) => count(r?.row) && count(r.line) && count(r.changes_hidden) &&
      Array.isArray(r.changes) && r.changes.every((c) => text(c?.field))) &&
    [data.rows, data.write_bound, data.would_write, data.would_create, data.would_update, data.unchanged, data.invalid].every(count) &&
    data.would_create + data.would_update === data.would_write && data.would_write <= data.write_bound && data.write_bound <= data.rows
}

export function ImportReview({ run, resource }: { run: RunView; resource?: ResourceSchema }) {
  const [open, setOpen] = useState(false)
  const readOnly = useContext(ReadOnlySession)
  const action = resource?.actions.find((a) => a.name === '@import_check' && a.import_options)
  const data = run.result_withheld ? null : (run.result as { data?: unknown } | null)?.data as ImportReport | ImportSummary | undefined
  const again = () => setOpen(true)
  const canCheck = action && !readOnly
  if (run.action === '@import' && data?.kind === 'import') return (
    <Card className="space-y-3 p-5"><Counts entries={[
      ['import.created', data.created], ['import.updated', data.updated], ['import.unchanged', data.unchanged],
      ['import.rejected', data.rejected], ['import.failed', data.failed], ['import.not_attempted', data.not_attempted],
    ]} />{data.stopped && <p role="status">{t('import.stopped', { reason: data.stopped })}</p>}
      {data.outcomes?.rejected?.map(({ id, reason, reason_code }) =>
        <p key={id}>#{id} · {reason ? serverText(reason) : reason_code}</p>)}
      {(data.outcomes?.truncated || data.errors_truncated) && <p>{t('import.more')}</p>}
    </Card>
  )
  const report = data?.kind === 'import_check' && run.action === '@import_check' && run.status === 'succeeded' &&
    usable(data) ? data : null
  return <>
    {report ? <><Report report={report} /><Commit run={run} report={report} again={canCheck ? again : undefined} /></> :
      canCheck && <Button onClick={again}>{t('import.again')}</Button>}
    {open && canCheck && <ImportSheet slug={run.resource} action={action} onClose={() => setOpen(false)} />}
  </>
}
