import type { FileState } from "./api";
import type { MenuEntry, MenuIcon } from "./components/ContextMenu";
import type { FileTarget } from "./fileRef";
import type { TFn } from "./i18n";
import { Copy, ExternalLink, Eye, Folder, Lock, LockOpen, Paperclip, Trash2 } from "./icons";

/** Told when a file went to the Trash, with its path, so a list can strike it. */
export const FILE_TRASHED = "crew-file-trashed";

/** What the daemon answers to the Trash of a locked file (`LOCKED` in `files.rs`). */
export const LOCKED_FILE = "this file is locked";

/**
 * Marks an element as a file: a right click or a held finger on it opens the
 * file menu (`FileMenu`). `base` and `rel` are how a bot wrote a relative path.
 */
export function fileAttrs(target: FileTarget | null | undefined) {
  if (!target?.path) return {};
  return {
    "data-file": target.path,
    "data-file-base": target.base,
    "data-file-rel": target.rel,
    "data-file-line": target.line,
  };
}

/** The file a press landed on, null when on none. */
export function fileAt(el: EventTarget | null): FileTarget | null {
  const at = el instanceof Element ? el.closest("[data-file]") : null;
  const path = at?.getAttribute("data-file");
  if (!at || !path) return null;
  const line = Number(at.getAttribute("data-file-line"));
  return {
    path,
    ...(line ? { line } : null),
    ...(at.getAttribute("data-file-base") ? { base: at.getAttribute("data-file-base")! } : null),
    ...(at.getAttribute("data-file-rel") ? { rel: at.getAttribute("data-file-rel")! } : null),
  };
}

/** The folder of `path`, "/" for one at the root. */
export function folderOf(path: string): string {
  const at = path.lastIndexOf("/");
  return at > 0 ? path.slice(0, at) : at === 0 ? "/" : "";
}

export type FileMenuActions = {
  open: () => void;
  /** Only for a picture, where this screen can put one on the clipboard. */
  copyImage?: () => void;
  openWith: () => void;
  reveal: () => void;
  copyPath: () => void;
  copyName: () => void;
  copyFolder: () => void;
  attach: () => void;
  trash: () => void;
};

/**
 * The menu of one file. One that is gone, or somewhere Crew shows no files
 * from, keeps only its copies usable. A phone has no Finder and opens nothing
 * on the Mac.
 */
export function fileMenuItems(o: {
  state: FileState;
  web: boolean;
  /** Crew can show it itself, beside the chat. */
  shows: boolean;
  /** There is a chat box to attach it to. */
  canAttach: boolean;
  /** A file Crew keeps: lock it against Storage and the Trash, or undo that. */
  lock?: { locked: boolean; toggle: () => void };
  /** The link's full name, shown above a phone's long-press menu. */
  name?: string;
  t: TFn;
  on: FileMenuActions;
}): MenuEntry[] {
  const { t, on, web } = o;
  const disabled = o.state !== "exists";
  const action = (icon: MenuIcon, label: string, onClick: () => void, more?: { disabled?: boolean; danger?: boolean; title?: string }): MenuEntry => ({
    type: "action",
    icon,
    label,
    onClick,
    ...more,
  });
  const items: MenuEntry[] = [];
  if (o.name) items.push({ type: "label", label: o.name }, { type: "sep" });
  // A phone opens what Crew cannot show in the browser itself.
  if (o.shows || web) items.push(action(Eye, t("fileMenu.open"), on.open, { disabled }));
  if (!web) {
    items.push(action(ExternalLink, t("fileMenu.openWith"), on.openWith, { disabled }));
    items.push({ type: "sep" }, action(Folder, t("fileMenu.reveal"), on.reveal, { disabled }));
  }
  items.push(
    { type: "sep" },
    ...(on.copyImage ? [action(Copy, t("image.copy"), on.copyImage, { disabled })] : []),
    action(Copy, t("fileMenu.copyPath"), on.copyPath),
    action(Copy, t("fileMenu.copyName"), on.copyName),
    action(Copy, t("fileMenu.copyFolder"), on.copyFolder),
  );
  if (o.canAttach) items.push({ type: "sep" }, action(Paperclip, t("fileMenu.attach"), on.attach, { disabled }));
  if (o.lock) {
    const { locked, toggle } = o.lock;
    // What the press does, as every row's icon. The preview's button shows the lock as it is now.
    const icon = locked ? LockOpen : Lock;
    items.push({ type: "sep" }, action(icon, t(locked ? "fileMenu.unlock" : "fileMenu.lock"), toggle, { disabled }));
  }
  const kept = !!o.lock?.locked;
  items.push(
    { type: "sep" },
    action(Trash2, t("fileMenu.trash"), on.trash, {
      disabled: disabled || kept,
      danger: true,
      ...(kept ? { title: t("fileMenu.trashLocked") } : null),
    }),
  );
  return items;
}
