/**
 * `datetime-local` uses LOCAL time, so `new Date().toISOString().slice(0, 16)` is WRONG (UTC): as
 * `min` it can silently refuse valid times or allow past ones.
 * Shift by the zone offset first, then slice.
 */
export function toLocalDateTimeInput(value: Date = new Date()): string {
  const local = new Date(value.getTime() - value.getTimezoneOffset() * 60_000);
  return local.toISOString().slice(0, 16);
}
