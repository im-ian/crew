/** The desktop window on Windows. A phone is not this: it has its own sentences. */
export function isWindows(ua?: string): boolean {
  const agent = ua ?? (typeof navigator === "undefined" ? "" : navigator.userAgent);
  return /Windows/i.test(agent);
}
