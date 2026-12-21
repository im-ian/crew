import { invoke } from "./transport";
import { isWeb } from "./web";

declare const __CREW_PAGE_VERSION__: string;

/** The version compiled into this page. A cached phone screen keeps its own. */
export function pageVersion(): string {
  return typeof __CREW_PAGE_VERSION__ === "string" ? __CREW_PAGE_VERSION__ : "";
}

/**
 * What the phone's About row says. `current` is the Crew running on the Mac.
 * `stale` is the page this phone received, and only when that page is a
 * different version.
 */
export function versionLines(
  daemon: string | null,
  page: string,
): { current: string | null; stale: string | null } {
  const current = daemon?.trim() || null;
  if (!current) return { current: null, stale: null };
  const screen = page.trim();
  return { current, stale: screen !== "" && screen !== current ? screen : null };
}

/** The Crew running on the Mac. The desktop window reads its own build. */
export function readDaemonVersion(): Promise<string | null> {
  if (!isWeb()) return Promise.resolve(null);
  return invoke<string>("app_version")
    .then((v) => (typeof v === "string" && v.trim() ? v.trim() : null))
    .catch(() => null);
}
