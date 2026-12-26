/** Whether two values of settings (JSON) are the same. */
export function isDeepStrictEqual(a, b) {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || !a || !b) return false;
  const names = Object.keys(a);
  return names.length === Object.keys(b).length && names.every((n) => n in b && isDeepStrictEqual(a[n], b[n]));
}
export const promisify = (f) => (...a) =>
  new Promise((resolve, reject) => f(...a, (err, value) => (err ? reject(err) : resolve(value))));
export const inspect = (value) => String(value);
export const { TextDecoder, TextEncoder } = globalThis;
export default { isDeepStrictEqual, promisify, inspect, TextDecoder, TextEncoder };
