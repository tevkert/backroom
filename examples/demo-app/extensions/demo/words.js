// The demo elements' words, in English and Russian, and their number format. Not an entry module.

/** A count, grouped (1 234). */
export const count = (value) => new Intl.NumberFormat(document.documentElement.lang || undefined).format(Number(value) || 0)

/** A date formatted in the page's language ("Dec 16, 2026" / "16 дек. 2026 г."). */
export function shortDate(value) {
  const iso = String(value ?? '').slice(0, 10)
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso)
  if (!match) return iso
  const when = new Date(Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3])))
  return new Intl.DateTimeFormat(document.documentElement.lang || undefined, { dateStyle: 'medium', timeZone: 'UTC' }).format(when)
}

/** The demo elements' words, in English and Russian. */
const WORDS = {
  en: {
    one_less: 'One less',
    one_more: 'One more',
    of_stock: '{count} of 500',
    choose_image: 'Choose an image',
    remove: 'Remove',
    uploading: 'Uploading {name}…',
    no_image: 'No image',
    drop_image: 'Drop an image here, or',
    write_one: 'Or write one',
    not_refreshed: 'Not refreshed: {message}',
    refreshing: 'Refreshing…',
    orders: '{count} orders',
    placed: 'Placed',
    paid: 'Paid',
    shipped: 'Shipped',
    refunded: 'Refunded',
    shipment_at: 'Shipment: {stage}',
    tracking: 'Tracking {number}',
    percent_off: '% off',
    percent_invalid: 'Enter a number with a dot, such as 12.5.',
    lane_draft: 'Draft',
    lane_in_review: 'In review',
    lane_published: 'Published',
    no_cards: 'None on this page',
    view_lane: 'View all',
    by: 'by {name}',
    live_since: 'live since {date}',
    supplier: 'Supplier',
    name: 'Name',
    website: 'Website',
    contact: 'Contact',
    country: 'Country',
    verified: 'Verified',
    contract: 'Contract',
    open_contract: 'Open the contract',
    download: 'Download',
    no_contract: 'No contract you can open',
    pending: '{count} waiting for a decision',
    country_hint: 'Two letters, such as NL.',
  },
  ru: {
    one_less: 'На одну меньше',
    one_more: 'На одну больше',
    of_stock: '{count} из 500',
    choose_image: 'Выбрать изображение',
    remove: 'Убрать',
    uploading: 'Загрузка {name}…',
    no_image: 'Нет изображения',
    drop_image: 'Перетащите изображение сюда или',
    write_one: 'Или напишите свою',
    not_refreshed: 'Не обновлено: {message}',
    refreshing: 'Обновление…',
    orders: 'Заказов: {count}',
    placed: 'Оформлен',
    paid: 'Оплачен',
    shipped: 'Отправлен',
    refunded: 'Возвращён',
    shipment_at: 'Доставка: {stage}',
    tracking: 'Трек-номер {number}',
    percent_off: 'Скидка, %',
    percent_invalid: 'Введите число с точкой, например 12.5.',
    lane_draft: 'Черновики',
    lane_in_review: 'На проверке',
    lane_published: 'Опубликованы',
    no_cards: 'Нет на этой странице',
    view_lane: 'Показать все',
    by: 'автор: {name}',
    live_since: 'опубликована {date}',
    supplier: 'Поставщик',
    name: 'Название',
    website: 'Сайт',
    contact: 'Контакт',
    country: 'Страна',
    verified: 'Проверен',
    contract: 'Договор',
    open_contract: 'Открыть договор',
    download: 'Скачать',
    no_contract: 'Нет договора, который вам можно открыть',
    pending: 'Ждут решения: {count}',
    country_hint: 'Две буквы, например NL.',
  },
}

/**
 * `key`'s words in `locale` (a display element's `context.locale`), else the page's language (its
 * `lang`), English otherwise, with `{name}`s filled in.
 */
export function say(key, values = {}, locale) {
  const lang = (locale || document.documentElement.lang || 'en').slice(0, 2)
  const text = (WORDS[lang] ?? WORDS.en)[key] ?? WORDS.en[key] ?? key
  return text.replace(/\{(\w+)\}/g, (_, name) => String(values[name] ?? ''))
}
