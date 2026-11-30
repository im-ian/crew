// Reading the clipboard for a secret card's 클립보드에서 붙여넣기. Crew only
// reads it, never writes or clears it. The app reads through Tauri's
// clipboard plugin (no WebKit paste prompt); the phone's web page through the
// browser, which may ask or refuse. A refusal throws, and the card falls back
// to ⌘V.
import { isWeb } from "./web";

export async function readClipboard(): Promise<string> {
  if (!isWeb()) {
    const { readText } = await import("@tauri-apps/plugin-clipboard-manager");
    return await readText();
  }
  return await navigator.clipboard.readText();
}
