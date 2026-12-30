// Layers Escape already closes. While one is open, macOS must not also
// leave fullscreen. A new sheet joins this list.
export const ESCAPE_LAYERS = [
  ".modal.open",
  ".overlay.open",
  ".img-preview",
  ".peek-room",
  ".bm-body",
  ".ctx.open",
  ".mention-menu",
  "[data-popover-open]",
  "html.rail-dragging",
  ".composer-box.has-reply",
  ".select-toolbar",
] as const;

/**
 * An Escape that belongs to the picture preview, which lies over every panel
 * and window: nothing behind it closes on the same press. `defaultPrevented`
 * covers the preview having taken it, and gone, before this listener ran.
 */
export function previewTakesEscape(
  e: { key: string; defaultPrevented: boolean },
  root: { querySelector(selector: string): unknown },
): boolean {
  return e.key === "Escape" && (e.defaultPrevented || root.querySelector(".img-preview") != null);
}

export function escapeLayerSelector(): string {
  return ESCAPE_LAYERS.join(", ");
}

export function escapeLayerOpen(root: { querySelector(selector: string): unknown }): boolean {
  return root.querySelector(escapeLayerSelector()) != null;
}
