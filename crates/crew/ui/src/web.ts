/**
 * The same UI served over HTTP to a phone, not inside the Tauri window.
 * Every Tauri call the UI makes goes through `transport.ts`, which asks
 * `isWeb()` here. The server marks the page it serves with
 * `window.__CREW_WEB__ = true`; the desktop window never has it.
 */

declare global {
  interface Window {
    __CREW_WEB__?: boolean;
  }
}

export function isWeb(): boolean {
  return typeof window !== "undefined" && window.__CREW_WEB__ === true;
}

/** The laptop did not answer: asleep, off the tailnet, or Crew is closed. */
export const UNREACHABLE = "crew-web: the laptop did not answer";
/** This phone is not paired, or its pairing was removed on the laptop. */
export const UNPAIRED = "crew-web: this device is not paired";
/** The file is over what the laptop takes in one upload. */
export const TOO_LARGE = "crew-web: the file is too large";

/** What `/api/upload` takes in one file. */
export const UPLOAD_LIMIT = 100 * 1024 * 1024;

type Fetch = typeof fetch;

/** How long a call waits before the laptop counts as gone. */
const CALL_WAIT_MS = 60_000;
/** The ping decides the connection banner, so it gives up sooner. */
const PING_WAIT_MS = 10_000;

export type PairState = "unknown" | "paired" | "unpaired";

let pairState: PairState = "unknown";
const pairListeners = new Set<() => void>();

export function getPairState(): PairState {
  return pairState;
}

export function setPairState(next: PairState) {
  if (next === pairState) return;
  pairState = next;
  for (const fn of pairListeners) fn();
}

/**
 * Why the laptop last turned this device away, when it said: `expired` is a
 * device not used for 30 days, which connects again with a new code.
 */
export type UnpairedReason = "expired" | null;

let unpairedReason: UnpairedReason = null;

export function getUnpairedReason(): UnpairedReason {
  return unpairedReason;
}

/** A 401: unpaired, with the reason the laptop gave, if any. */
async function turnedAway(res: Response): Promise<void> {
  let reason: UnpairedReason = null;
  try {
    const body = (await res.clone().json()) as { reason?: unknown };
    if (body?.reason === "expired") reason = "expired";
  } catch {
    // No JSON: no reason given.
  }
  // An expired device's next call is only unknown: keep the first reason.
  if (reason || pairState !== "unpaired") unpairedReason = reason;
  setPairState("unpaired");
  // The reason can change while the state stays unpaired.
  for (const fn of pairListeners) fn();
}

export function subscribePair(fn: () => void): () => void {
  pairListeners.add(fn);
  return () => pairListeners.delete(fn);
}

/** `/api/file?path=…`, for what `convertFileSrc` gives the desktop window. */
export function webFileSrc(path: string): string {
  return `/api/file?path=${encodeURIComponent(path)}`;
}

/**
 * Commands that act on the Mac's window rather than on Crew: the phone has
 * no dock badge, no folder dialog, and opens a link itself.
 */
/**
 * Open an address in a new tab by clicking a real link. `window.open(url,
 * "_blank", "noopener")` returns null and opens a blank page in an iOS home
 * screen app; a clicked `<a target="_blank">` hands the address to the browser
 * and leaves Crew where it is. Only web, mail, and same-origin file paths go.
 */
export function openInTab(url: string, doc: Document = document): boolean {
  let ok = false;
  try {
    const u = new URL(url, doc.baseURI);
    ok = ["http:", "https:", "mailto:"].includes(u.protocol);
  } catch {
    ok = false;
  }
  if (!ok) return false;
  const a = doc.createElement("a");
  a.href = url;
  a.target = "_blank";
  a.rel = "noopener noreferrer";
  a.style.display = "none";
  doc.body.appendChild(a);
  a.click();
  a.remove();
  return true;
}

const LOCAL: Record<string, (args: Record<string, unknown>) => unknown> = {
  // The laptop's window mirrors these settings to the daemon from its own
  // storage. A phone starts with defaults of its own, and mirroring them
  // would overwrite the laptop's choice the moment the page opened. The alert
  // switches are not here: they live in the daemon, and the phone reads and
  // changes them there (`set_notifications`, `set_lead_only_notify`,
  // `set_push_skip_watching`).
  set_locale: () => undefined,
  set_user_name: () => undefined,
  set_display_prefs: () => undefined,
  set_dock_badge: () => undefined,
  set_escape_layer: () => undefined,
  list_nerd_fonts: () => [],
  pick_folder: () => null,
  peek_pending_focus: () => null,
  take_pending_focus: () => null,
  open_url: ({ url }) => {
    openInTab(String(url));
  },
  open_path: ({ path }) => {
    openInTab(webFileSrc(String(path)));
  },
};

async function send(
  url: string,
  init: RequestInit,
  waitMs: number,
  fetchFn: Fetch,
): Promise<Response> {
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), waitMs);
  try {
    // X-Crew marks the app's own requests; the server refuses a write without it.
    const headers = { ...(init.headers as Record<string, string> | undefined), "x-crew": "1" };
    return await fetchFn(url, { ...init, headers, credentials: "same-origin", signal: stop.signal });
  } catch {
    // A network error and a timeout read the same to the person holding
    // the phone: the laptop is not there.
    throw new Error(UNREACHABLE);
  } finally {
    clearTimeout(timer);
  }
}

/** The server's `{ "error": "..." }`, or the status when it sent none. */
async function failure(res: Response): Promise<string> {
  const body = await res.json().catch(() => null);
  if (body && typeof body === "object" && "error" in body) {
    return String((body as { error: unknown }).error);
  }
  return `HTTP ${res.status}`;
}

/**
 * Tauri's `invoke` over `POST /api/invoke/<cmd>`. A command error rejects
 * with the server's text, as Tauri rejects with the command's string, so
 * `errMsg` and every caller read it the same way.
 */
export async function webInvoke<T>(
  cmd: string,
  args: Record<string, unknown> = {},
  fetchFn: Fetch = fetch,
): Promise<T> {
  const local = LOCAL[cmd];
  if (local) return local(args) as T;
  const res = await send(
    `/api/invoke/${encodeURIComponent(cmd)}`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(args),
    },
    cmd === "daemon_ping" ? PING_WAIT_MS : CALL_WAIT_MS,
    fetchFn,
  );
  if (res.status === 401) {
    await turnedAway(res);
    throw new Error(UNPAIRED);
  }
  if (!res.ok) throw await failure(res);
  setPairState("paired");
  // A command with no return value answers `null`, or nothing at all.
  const text = await res.text();
  return (text ? JSON.parse(text) : null) as T;
}

/**
 * Save a file the phone picked under the laptop's uploads, as the bytes
 * themselves. Its path there, the same shape `save_upload` gives.
 */
export async function webUpload(file: Blob, name: string, fetchFn: Fetch = fetch): Promise<string> {
  if (file.size > UPLOAD_LIMIT) throw new Error(TOO_LARGE);
  const res = await send(
    `/api/upload?name=${encodeURIComponent(name)}`,
    { method: "POST", headers: { "content-type": "application/octet-stream" }, body: file },
    CALL_WAIT_MS * 5,
    fetchFn,
  );
  if (res.status === 401) {
    await turnedAway(res);
    throw new Error(UNPAIRED);
  }
  if (res.status === 413) throw new Error(TOO_LARGE);
  if (!res.ok) throw await failure(res);
  const body = (await res.json()) as { path?: unknown };
  if (typeof body?.path !== "string") throw new Error("upload answered without a path");
  return body.path;
}

export type UploadFailure = "tooLarge" | "unreachable" | "unpaired" | { error: string };

/** Why an upload failed, in the words the attach row shows. */
export function uploadFailure(err: unknown): UploadFailure {
  const text = err instanceof Error ? err.message : String(err);
  if (text === TOO_LARGE) return "tooLarge";
  if (text === UNREACHABLE) return "unreachable";
  if (text === UNPAIRED) return "unpaired";
  return { error: text };
}

/**
 * Whether this device is paired, from `GET /api/session`. A laptop that does
 * not answer leaves it as it was: the app shows the connection banner.
 */
export async function checkSession(fetchFn: Fetch = fetch): Promise<PairState | "unreachable"> {
  let res: Response;
  try {
    res = await send("/api/session", { method: "GET" }, PING_WAIT_MS, fetchFn);
  } catch {
    return "unreachable";
  }
  if (res.status === 401) await turnedAway(res);
  else if (res.ok) setPairState("paired");
  return getPairState();
}

/** How the laptop's list of paired devices names this one. */
export function deviceName(userAgent: string): string {
  if (/iPhone/.test(userAgent)) return "iPhone";
  if (/iPad/.test(userAgent)) return "iPad";
  if (/Android/.test(userAgent)) return "Android";
  return "Browser";
}

export type PairResult =
  | "paired"
  | "wrong"
  | "tooMany"
  | "unreachable"
  /** The code is right and the laptop asks for its password too. */
  | "needPassword"
  /** The password is wrong; `wait` seconds before the next try (0: now). */
  | { wrongPassword: true; wait: number }
  /** Too many wrong passwords: try again in `wait` seconds. */
  | { passwordWait: number }
  | { error: string };

/**
 * Trade the code the laptop shows (and its password, when it asks for one)
 * for this device's cookie.
 */
export async function pairDevice(code: string, password?: string, fetchFn: Fetch = fetch): Promise<PairResult> {
  let res: Response;
  try {
    res = await send(
      "/api/pair",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          code: code.trim(),
          name: deviceName(typeof navigator === "undefined" ? "" : navigator.userAgent),
          ...(password ? { password } : null),
        }),
      },
      CALL_WAIT_MS,
      fetchFn,
    );
  } catch {
    return "unreachable";
  }
  if (res.ok) {
    unpairedReason = null;
    setPairState("paired");
    return "paired";
  }
  if (res.status === 401 || res.status === 429) {
    const body = (await res.clone().json().catch(() => null)) as
      | { password?: string; retryAfter?: number }
      | null;
    const wait = Math.max(0, Number(body?.retryAfter) || 0);
    if (body?.password === "needed") return "needPassword";
    if (body?.password === "wrong") return { wrongPassword: true, wait };
    if (body?.password === "wait") return { passwordWait: Math.max(1, wait) };
  }
  if (res.status === 400 || res.status === 401 || res.status === 403) return "wrong";
  if (res.status === 429) return "tooMany";
  return { error: await failure(res) };
}

/** The QR opens `…/?pair=<code>`. */
export const PAIR_PARAM = "pair";

export function pairCodeFromUrl(href: string): string | null {
  try {
    const code = new URL(href).searchParams.get(PAIR_PARAM)?.trim();
    return code || null;
  } catch {
    return null;
  }
}

/** The address without the code, so it is not kept in history or a bookmark. */
export function withoutPairCode(href: string): string {
  const url = new URL(href);
  url.searchParams.delete(PAIR_PARAM);
  return url.pathname + url.search + url.hash;
}
