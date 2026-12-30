import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Bookmark, BookmarkMinus, Copy, Reply } from "../icons";
import { useT } from "../LocaleContext";
import { replyRow, type SwipeRow } from "../swipeReply";
import { ContextMenu, useMenuDismiss, type MenuEntry } from "./ContextMenu";

/** What keeps the menu it has: a link, a picture, a file, a box to type in. */
const OWN_MENU =
  "a, button, img, video, audio, input, textarea, [contenteditable='true'], [data-file-label], .md-gallery, .choice-card";

/**
 * A right click on a balloon: reply, copy, bookmark. Each row presses the
 * balloon's own button. A file's menu (FileMenu) stops the event before this.
 * With words selected the system's menu stays, and a finger's long press is
 * the system's text selection.
 */
export function BubbleMenu({ onOpen }: { onOpen?: () => void }) {
  const t = useT();
  const [menu, setMenu] = useState<{ x: number; y: number; hit: SwipeRow } | null>(null);
  const opened = useRef(onOpen);
  opened.current = onOpen;

  useEffect(() => {
    // WebKit selects the word under a right click before the menu is asked
    // for, so what was selected is read as the button goes down.
    let press: { selected: boolean; touch: boolean } | null = null;
    const onDown = (e: PointerEvent) => {
      press = { selected: !!document.getSelection()?.toString(), touch: e.pointerType === "touch" };
    };
    const onKey = () => {
      press = null;
    };
    const onMenu = (e: MouseEvent) => {
      const selected = press?.selected ?? !!document.getSelection()?.toString();
      const touch = press?.touch;
      press = null;
      const target = e.target instanceof Element ? e.target : null;
      const hit = replyRow(target);
      if (!target || !hit || !hit.bubble.contains(target) || selected || touch || target.closest(OWN_MENU)) {
        return setMenu(null);
      }
      e.preventDefault();
      document.getSelection()?.removeAllRanges();
      opened.current?.();
      // The keyboard's menu key has no pointer: the balloon's corner.
      const box = hit.bubble.getBoundingClientRect();
      const pointed = e.clientX || e.clientY;
      setMenu({ x: pointed ? e.clientX : box.left, y: pointed ? e.clientY : box.top, hit });
    };
    document.addEventListener("pointerdown", onDown, true);
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("contextmenu", onMenu);
    return () => {
      document.removeEventListener("pointerdown", onDown, true);
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("contextmenu", onMenu);
    };
  }, []);

  useMenuDismiss(!!menu, ".bubble-menu", () => setMenu(null));

  let items: MenuEntry[] = [];
  if (menu) {
    const { row, reply } = menu.hit;
    const button = (which: string) => row.querySelector<HTMLElement>(`:scope > .msg-actions ${which}`);
    const copy = button(".copy-btn:not(.reply-btn):not(.bookmark-btn)");
    const bookmark = button(".bookmark-btn");
    const action = (label: string, icon: React.ReactNode, on: HTMLElement): MenuEntry => ({
      type: "action",
      label,
      icon,
      onClick: () => {
        setMenu(null);
        on.click();
      },
    });
    items = [action(t("thread.reply"), <Reply size={14} />, reply)];
    if (copy) items.push(action(t("common.copy"), <Copy size={14} />, copy));
    if (bookmark) {
      const on = bookmark.dataset.on === "true";
      items.push(
        action(
          t(on ? "bookmark.remove" : "bookmark.add"),
          on ? <BookmarkMinus size={14} /> : <Bookmark size={14} />,
          bookmark,
        ),
      );
    }
  }

  return createPortal(
    <div className="bubble-menu">
      <ContextMenu open={!!menu} x={menu?.x ?? 0} y={menu?.y ?? 0} items={items} />
    </div>,
    document.body,
  );
}
