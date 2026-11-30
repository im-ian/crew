// Reading and clearing the clipboard for a secret card's 클립보드에서 붙여넣기.
// The app reads through Tauri's clipboard plugin (no WebKit paste prompt);
// the phone's web page through the browser, which may ask or refuse. A
// refusal throws, and the card falls back to ⌘V.
import { isWeb } from "./web";

const CLEAR_KEY = "crew.secretPasteClear";

export async function readClipboard(): Promise<string> {
  if (!isWeb()) {
    const { readText } = await import("@tauri-apps/plugin-clipboard-manager");
    return await readText();
  }
  return await navigator.clipboard.readText();
}

/** Empty the clipboard, but only while it still holds what was read: something copied since stays. */
export async function clearClipboardIf(was: string): Promise<boolean> {
  try {
    if ((await readClipboard()) !== was) return false;
    if (!isWeb()) {
      const { clear } = await import("@tauri-apps/plugin-clipboard-manager");
      await clear();
    } else {
      await navigator.clipboard.writeText("");
    }
    return true;
  } catch {
    return false;
  }
}

/** Settings › 시크릿 › ⋯: empty the clipboard after a paste fills a card. Off unless turned on. */
export function loadPasteClear(): boolean {
  try {
    return localStorage.getItem(CLEAR_KEY) === "1";
  } catch {
    return false;
  }
}

export function savePasteClear(on: boolean): void {
  try {
    if (on) localStorage.setItem(CLEAR_KEY, "1");
    else localStorage.removeItem(CLEAR_KEY);
  } catch {
    // Private mode or no storage: the switch only lasts this session.
  }
}
