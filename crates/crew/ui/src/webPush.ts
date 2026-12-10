/**
 * This device's web notifications (docs/design/web-push.md): the push-only
 * service worker, the browser's subscription, and the Mac's record of it
 * (`/api/push/*`, which belongs to the paired device that calls it).
 */

export const PUSH_WORKER = "/push-sw.js";

/** Why this browser can or cannot take web notifications here. */
export type PushSupport =
  | "ok"
  /** Not a secure page: http on the Tailscale address. The https address works. */
  | "insecure"
  /** iPhone/iPad Safari in a tab: only a web app added to the home screen can. */
  | "homeScreen"
  /** This browser has no Push API. */
  | "unsupported";

type Env = {
  isSecureContext: boolean;
  hasServiceWorker: boolean;
  hasPush: boolean;
  hasNotification: boolean;
  userAgent: string;
  standalone: boolean;
  maxTouchPoints: number;
};

function currentEnv(): Env {
  const nav = typeof navigator === "undefined" ? undefined : navigator;
  const win = typeof window === "undefined" ? undefined : window;
  return {
    isSecureContext: !!win?.isSecureContext,
    hasServiceWorker: !!nav && "serviceWorker" in nav,
    hasPush: !!win && "PushManager" in win,
    hasNotification: !!win && "Notification" in win,
    userAgent: nav?.userAgent ?? "",
    standalone:
      !!win?.matchMedia?.("(display-mode: standalone)").matches ||
      (nav as Navigator & { standalone?: boolean } | undefined)?.standalone === true,
    maxTouchPoints: nav?.maxTouchPoints ?? 0,
  };
}

/** iPhone, iPad, or an iPad that says it is a Mac. */
function isIOS(env: Env): boolean {
  return /iPhone|iPad|iPod/.test(env.userAgent) || (/Macintosh/.test(env.userAgent) && env.maxTouchPoints > 1);
}

export function pushSupport(env: Env = currentEnv()): PushSupport {
  if (!env.isSecureContext) return "insecure";
  // iOS gives a Safari tab no Push API at all; a home-screen app has it.
  if (isIOS(env) && !env.standalone) return "homeScreen";
  if (!env.hasServiceWorker || !env.hasPush || !env.hasNotification) return "unsupported";
  return "ok";
}

/** What the Mac knows of this device's notifications. */
export type PushState = {
  /** The Mac's public VAPID key, for subscribing. */
  key: string | null;
  subscribed: boolean;
  endpoint: string | null;
  preview: boolean;
  /** Turned off from the Mac's list of devices. */
  enabled: boolean;
  /** The Mac's own notification switch. */
  notifications: boolean;
};

type Fetch = typeof fetch;

async function pushCall(what: string, body: unknown, fetchFn: Fetch): Promise<PushState> {
  const res = await fetchFn(`/api/push/${what}`, {
    method: "POST",
    credentials: "same-origin",
    headers: { "content-type": "application/json", "x-crew": "1" },
    body: JSON.stringify(body ?? {}),
  });
  const text = await res.text();
  if (!res.ok) throw new Error(text.trim() || `HTTP ${res.status}`);
  return JSON.parse(text) as PushState;
}

export function pushState(fetchFn: Fetch = fetch): Promise<PushState> {
  return pushCall("state", {}, fetchFn);
}

/** `applicationServerKey` from the base64url key the Mac gives. */
export function keyBytes(b64url: string): Uint8Array<ArrayBuffer> {
  const pad = "=".repeat((4 - (b64url.length % 4)) % 4);
  const raw = atob((b64url + pad).replace(/-/g, "+").replace(/_/g, "/"));
  const out = new Uint8Array(new ArrayBuffer(raw.length));
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

/**
 * Ask for permission (on the tap that called this), register the worker,
 * subscribe with the Mac's key, and tell the Mac.
 */
export async function enablePush(preview: boolean, fetchFn: Fetch = fetch): Promise<PushState> {
  const permission = await Notification.requestPermission();
  if (permission !== "granted") throw new Error("denied");
  const state = await pushState(fetchFn);
  if (!state.key) throw new Error("the Mac has no web push key");
  const reg = await navigator.serviceWorker.register(PUSH_WORKER, { scope: "/" });
  await navigator.serviceWorker.ready;
  const key = keyBytes(state.key);
  let sub = await reg.pushManager.getSubscription();
  // A subscription made with another key (the Mac's was made anew) is replaced.
  const sameKey =
    !!sub?.options.applicationServerKey &&
    new Uint8Array(sub.options.applicationServerKey).toString() === key.toString();
  if (sub && !sameKey) {
    await sub.unsubscribe();
    sub = null;
  }
  sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  return pushCall("subscribe", { subscription: sub.toJSON(), preview }, fetchFn);
}

/** Unsubscribe, forget it on the Mac, and drop the worker. */
export async function disablePush(fetchFn: Fetch = fetch): Promise<PushState> {
  const reg = await navigator.serviceWorker.getRegistration("/");
  const sub = await reg?.pushManager.getSubscription();
  await sub?.unsubscribe().catch(() => false);
  const state = await pushCall("unsubscribe", {}, fetchFn);
  await reg?.unregister().catch(() => false);
  return state;
}

export function setPushPreview(preview: boolean, fetchFn: Fetch = fetch): Promise<PushState> {
  return pushCall("preview", { preview }, fetchFn);
}

export function sendTestPush(fetchFn: Fetch = fetch): Promise<PushState> {
  return pushCall("test", {}, fetchFn);
}

/**
 * Opened from a notification: `/?chat=<bot>` names the chat. Read once and
 * dropped from the address, so a reload does not open it again.
 */
export function takeChatFromUrl(): string | null {
  if (typeof window === "undefined") return null;
  const url = new URL(window.location.href);
  const chat = url.searchParams.get("chat")?.trim() || null;
  if (chat) {
    url.searchParams.delete("chat");
    window.history.replaceState(null, "", url.pathname + url.search + url.hash);
  }
  return chat;
}

/** The worker asks an open app to show a chat: a notification was tapped. */
export function onOpenChat(open: (chat: string) => void): () => void {
  if (typeof navigator === "undefined" || !("serviceWorker" in navigator)) return () => {};
  const listen = (event: MessageEvent) => {
    const data = event.data as { type?: string; chat?: string } | null;
    if (data?.type === "crew-open-chat" && data.chat) open(data.chat);
  };
  navigator.serviceWorker.addEventListener("message", listen);
  return () => navigator.serviceWorker.removeEventListener("message", listen);
}
