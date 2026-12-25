// An action's file inputs. The form holds the chosen `File`s; `ActionModal` uploads them
// to `@<action>.<input>` just before the request that needs their tokens.
import { ApiError, bootstrap, uploadFile } from '../api/client'
import type { AdminHints, ApiErrorBody, InputFile, JsonSchema } from '../api/types'

/** The upload hints of an action's file input (on the property, or on `items` for a list), else null. */
export function uploadHints(schema: JsonSchema): AdminHints | null {
  const own = schema['x-admin']
  if (own?.kind === 'file' && own.target) return own
  const items = schema.items?.['x-admin']
  if (items?.kind === 'file' && items.target) return items
  return null
}

/** An action's declared upload inputs, each with whether it takes a list. */
export function uploadSlots(schema: JsonSchema | undefined): Map<string, boolean> {
  const slots = new Map<string, boolean>()
  for (const [name, property] of Object.entries(schema?.properties ?? {})) {
    if (uploadHints(property)) slots.set(name, property['x-admin']?.kind !== 'file')
  }
  return slots
}

/** Whether `value` is the form's value of a file input (a `File`, or a non-empty list of them). */
function chosen(value: unknown): value is File | File[] {
  return value instanceof File || (Array.isArray(value) && value.length > 0 && value.every((item) => item instanceof File))
}

/** Whether `input` holds chosen files. */
export function hasFiles(input: Record<string, unknown>): boolean {
  return Object.values(input).some(chosen)
}

/**
 * The dry run's identity of `input`: each `File` as its name, size and modification time, so the
 * "exact input" rule holds without uploading (a token isn't the input's identity).
 */
export function inputKey(input: Record<string, unknown>): string {
  return JSON.stringify(input, (_, value: unknown) => (value instanceof File ? { $file: [value.name, value.size, value.lastModified] } : value))
}

/** An upload failure as a `422` on the input it was chosen for, with the server's own status. */
function onInput(name: string, reason: unknown): ApiError {
  if (!(reason instanceof ApiError)) return new ApiError(0, { code: 'network', message: String(reason), fields: { [name]: [String(reason)] } })
  const message = reason.body.fields?.file?.join(' ') || reason.message
  const body: ApiErrorBody = { ...reason.sent, message, fields: { [name]: [message] } }
  delete body.field_keys
  delete body.paths
  return new ApiError(reason.status, body, reason.payload)
}

/**
 * `input` with each chosen `File` uploaded to `@<action>.<input>` of `slug` (a kernel action's own
 * leading `@` dropped, as the server names the target) and replaced by
 * `{ upload: token }` (a list in order). `tokens` caches each file's upload across submits: a dry
 * run doesn't consume one, a request that failed before using it leaves it valid, and a second
 * submit while the first still uploads waits for the same upload instead of starting another.
 */
export async function withTokens(slug: string, action: string, input: Record<string, unknown>, tokens: Map<File, Promise<string>>): Promise<Record<string, unknown>> {
  const out: Record<string, unknown> = {}
  for (const [name, value] of Object.entries(input)) {
    if (!chosen(value)) {
      out[name] = value
      continue
    }
    const one = async (file: File) => {
      let pending = tokens.get(file)
      if (!pending) {
        const started = uploadFile(slug, `@${action.replace(/^@/, '')}.${name}`, file).then((receipt) => receipt.upload)
        pending = started
        tokens.set(file, started)
        // A failed upload is forgotten, so the next submit tries again.
        started.catch(() => {
          if (tokens.get(file) === started) tokens.delete(file)
        })
      }
      try {
        return { upload: await pending }
      } catch (reason) {
        throw onInput(name, reason)
      }
    }
    if (Array.isArray(value)) {
      const list = []
      for (const file of value) list.push(await one(file))
      out[name] = list
    } else {
      out[name] = await one(value)
    }
  }
  return out
}

/** Whether a failed request's reply says an upload token is gone (`rule.upload_lost`). */
export function lostUpload(reason: ApiError): boolean {
  const keys = [...Object.values(reason.sent.field_keys ?? {}).flat(), ...(reason.sent.paths ?? [])]
  return reason.status === 422 && keys.some((entry) => entry?.key === 'rule.upload_lost')
}

/** Whether `value` is a stored file input as projected (`{ name, type, size }`, maybe `download_url`). */
export function isInputFile(value: unknown): value is InputFile {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return false
  const object = value as Record<string, unknown>
  const keys = Object.keys(object)
  return (
    typeof object.name === 'string' &&
    typeof object.type === 'string' &&
    typeof object.size === 'number' &&
    keys.every((key) => ['name', 'type', 'size', 'download_url'].includes(key)) &&
    (object.download_url === undefined || typeof object.download_url === 'string')
  )
}

/**
 * The stored files of input `key` when the action declares it as an upload slot (one file or a
 * list), else null: a free-form input that merely looks like a file is never drawn as one.
 */
export function slotFiles(slots: Map<string, boolean>, key: string, value: unknown): InputFile[] | null {
  const list = slots.get(key)
  if (list === undefined) return null
  if (!list) return isInputFile(value) ? [value] : null
  return Array.isArray(value) && value.length > 0 && value.every(isInputFile) ? value : null
}

/**
 * A stored input file's download link, only on a pending request and only to this approval's own
 * input route (`{apiBase}/approvals/{id}/inputs/{file}`); anything else (another origin, a
 * `javascript:` URL, another path) gets no link.
 */
export function inputDownload(approval: { id: string; status: string }, url: string | undefined): string | null {
  if (!url || approval.status !== 'pending') return null
  const prefix = `${bootstrap.apiBase}/approvals/${encodeURIComponent(approval.id)}/inputs/`
  return url.startsWith(prefix) && /^[A-Za-z0-9_-]+$/.test(url.slice(prefix.length)) ? url : null
}
