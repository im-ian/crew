// @vitest-environment happy-dom
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { keyBytes, pushState, pushSupport, sendTestPush, setPushPreview, takeChatFromUrl } from "./webPush";

const env = (over: Partial<Parameters<typeof pushSupport>[0]> = {}) => ({
  isSecureContext: true,
  hasServiceWorker: true,
  hasPush: true,
  hasNotification: true,
  userAgent: "Mozilla/5.0 (Linux; Android 14) Chrome/130",
  standalone: false,
  maxTouchPoints: 5,
  ...over,
});

describe("pushSupport", () => {
  it("needs a secure page first", () => {
    expect(pushSupport(env({ isSecureContext: false }))).toBe("insecure");
  });

  it("works in an Android browser tab", () => {
    expect(pushSupport(env())).toBe("ok");
  });

  it("sends an iPhone tab to the home screen, and lets the home-screen app on", () => {
    const iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Safari/604.1";
    expect(pushSupport(env({ userAgent: iphone, hasPush: false }))).toBe("homeScreen");
    expect(pushSupport(env({ userAgent: iphone, standalone: true }))).toBe("ok");
    // An iPad says it is a Mac, but has a touch screen.
    const ipad = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605.1.15";
    expect(pushSupport(env({ userAgent: ipad, maxTouchPoints: 5 }))).toBe("homeScreen");
    expect(pushSupport(env({ userAgent: ipad, maxTouchPoints: 0 }))).toBe("ok");
  });

  it("says when the browser has no Push API", () => {
    expect(pushSupport(env({ hasPush: false }))).toBe("unsupported");
    expect(pushSupport(env({ hasServiceWorker: false }))).toBe("unsupported");
  });
});

describe("keyBytes", () => {
  it("decodes the Mac's base64url key", () => {
    const key = "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
    const bytes = keyBytes(key);
    expect(bytes.length).toBe(65);
    expect(bytes[0]).toBe(4);
  });
});

describe("the Mac's push calls", () => {
  const reply = { key: "k", subscribed: true, endpoint: "https://x", preview: false, enabled: true, notifications: true };

  it("post JSON to /api/push/<what> with the device cookie", async () => {
    const fetchFn = vi.fn(async () => new Response(JSON.stringify(reply), { status: 200 }));
    await expect(setPushPreview(false, fetchFn)).resolves.toEqual(reply);
    expect(fetchFn).toHaveBeenCalledWith("/api/push/preview", expect.objectContaining({
      method: "POST",
      credentials: "same-origin",
      body: JSON.stringify({ preview: false }),
    }));
    await pushState(fetchFn);
    expect(fetchFn).toHaveBeenLastCalledWith("/api/push/state", expect.anything());
  });

  it("carry the Mac's reason when it refuses", async () => {
    const fetchFn = vi.fn(async () => new Response("this device has not turned on web notifications", { status: 400 }));
    await expect(sendTestPush(fetchFn)).rejects.toThrow("this device has not turned on web notifications");
  });
});

describe("opening a chat from a notification", () => {
  it("reads ?chat= once and drops it from the address", () => {
    window.history.replaceState(null, "", "/?chat=bot-1&x=2");
    expect(takeChatFromUrl()).toBe("bot-1");
    expect(window.location.search).toBe("?x=2");
    expect(takeChatFromUrl()).toBeNull();
  });
});

/**
 * docs/mobile.md kept service workers out because a cached copy of the app
 * could outlive an update. This one only shows notifications: no fetch
 * handler, no cache, so every request still goes to the network.
 */
describe("push-sw.js", () => {
  // Tests run from crates/crew/ui.
  const src = readFileSync(join(process.cwd(), "public/push-sw.js"), "utf8");
  const code = src.replace(/\/\/.*$/gm, "");

  it("handles push and notification taps", () => {
    expect(code).toMatch(/addEventListener\(\s*"push"/);
    expect(code).toMatch(/addEventListener\(\s*"notificationclick"/);
  });

  it("never intercepts requests or keeps a cache", () => {
    expect(code).not.toMatch(/addEventListener\(\s*["']fetch["']/);
    expect(code).not.toMatch(/\bonfetch\b/);
    expect(code).not.toMatch(/\bcaches\b/);
    expect(code).not.toMatch(/\bCache(Storage)?\b/);
    expect(code).not.toMatch(/respondWith/);
  });
});
