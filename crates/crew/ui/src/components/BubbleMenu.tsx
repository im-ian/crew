import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Bookmark, BookmarkX, Copy, MessageSquareShare, Reply, ThumbsDown, ThumbsUp } from "../icons";
import { useT } from "../LocaleContext";
import { replyRow, type SwipeRow } from "../swipeReply";
import { ContextMenu, useMenuDismiss, type MenuEntry } from "./ContextMenu";

/** A balloon, or a message's cards. */
type Hit = SwipeRow | { card: HTMLElement };

/** What keeps the menu it has: a link, a picture, a file, a box to type in. */
const OWN_MENU =
  "a, button, img, video, audio, input, textarea, [contenteditable='true'], [data-file-label], .md-gallery, .choice-card";
/** The same inside a card. Its own buttons have no menu of their own, so the card's opens over them. */
const CARD_OWN_MENU = "a, img, video, audio, input, textarea, [contenteditable='true'], [data-file-label], .md-gallery";

/**
 * A right click on a balloon, or the menu key on one of its buttons: reply,
 * copy, bookmark, forward, and on a bot's finished reply its two thumbs. On a card, its
 * bookmark alone. Each row
 * presses the message's own button. A file's menu (FileMenu) stops the event before this.
 * With words selected the system's menu stays, and a finger's long press is
 * the system's text selection.
 */
export function BubbleMenu({ onOpen }: { onOpen?: () => void }) {
  const t = useT();
  const [menu, setMenu] = useState<{ x: number; y: number; hit: Hit } | null>(null);
  const opened = useRef(onOpen);
  opened.current = onOpen;

  useEffect(() => {
    // WebKit selects the word under a right click before the menu is asked
    // for, so what was selected is read as the button goes down.
    let press: { selected: boolean; touch: boolean } | null = null;
    const onDown = (e: PointerEvent) => {
      press = { selected: !!document.getSelection()?.toString(), touch: e.pointerType === "touch" };
    };
    const open = (hit: Hit, x: number, y: number) => {
      document.getSelection()?.removeAllRanges();
      opened.current?.();
      setMenu({ x, y, hit });
    };
    const corner = (hit: Hit) => ("card" in hit ? hit.card : hit.bubble).getBoundingClientRect();
    const cardAt = (el: Element | null | undefined): Hit | null => {
      const card = el?.closest<HTMLElement>(".card-row");
      return card?.querySelector(":scope > .msg-actions .bookmark-btn") ? { card } : null;
    };
    // The menu key and Shift+F10, on a balloon's focused button. Not every
    // system sends `contextmenu` for them, and preventing this stops it.
    const onKey = (e: KeyboardEvent) => {
      press = null;
      if (e.key !== "ContextMenu" && !(e.shiftKey && e.key === "F10")) return;
      const at = document.activeElement;
      const hit = cardAt(at?.matches("input, textarea") ? null : at) ?? (at?.closest(".msg-actions") ? replyRow(at) : null);
      if (!hit) return;
      e.preventDefault();
      const box = corner(hit);
      open(hit, box.left, box.top);
      // The keys opened it, so they are in it.
      requestAnimationFrame(() => document.querySelector<HTMLElement>(".bubble-menu .ctx button")?.focus());
    };
    const onMenu = (e: MouseEvent) => {
      const selected = press?.selected ?? !!document.getSelection()?.toString();
      const touch = press?.touch;
      press = null;
      const target = e.target instanceof Element ? e.target : null;
      const card = cardAt(target);
      const hit = card ?? replyRow(target);
      if (
        !target ||
        !hit ||
        (!("card" in hit) && !hit.bubble.contains(target)) ||
        selected ||
        touch ||
        target.closest(card ? CARD_OWN_MENU : OWN_MENU)
      ) {
        return setMenu(null);
      }
      e.preventDefault();
      // No pointer position: the balloon's corner.
      const pointed = e.clientX || e.clientY;
      const box = corner(hit);
      open(hit, pointed ? e.clientX : box.left, pointed ? e.clientY : box.top);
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
  if (menu && "card" in menu.hit) {
    const button = menu.hit.card.querySelector<HTMLElement>(":scope > .msg-actions .bookmark-btn");
    if (button) {
      const on = button.dataset.on === "true";
      items = [
        {
          type: "action",
          label: t(on ? "bookmark.remove" : "bookmark.add"),
          icon: on ? <BookmarkX size={14} /> : <Bookmark size={14} />,
          onClick: () => {
            setMenu(null);
            button.click();
          },
        },
      ];
    }
  } else if (menu && !("card" in menu.hit)) {
    const { row, reply } = menu.hit;
    const button = (which: string) => row.querySelector<HTMLElement>(`:scope > .msg-actions ${which}`);
    const copy = button(".copy-btn:not(.reply-btn):not(.bookmark-btn):not(.forward-btn)");
    const bookmark = button(".bookmark-btn");
    const action = (label: string, icon: React.ReactNode, on: HTMLElement, checked?: boolean): MenuEntry => ({
      type: "action",
      checked,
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
          on ? <BookmarkX size={14} /> : <Bookmark size={14} />,
          bookmark,
        ),
      );
    }
    const forward = button(".forward-btn");
    if (forward) {
      items.push({ type: "sep" });
      items.push(action(t("forward.action"), <MessageSquareShare size={14} />, forward));
    }
    // A reply's thumbs sit on its last balloon of words and on its pictures.
    // The row's own, else those of the words, else those of a picture.
    const message = row.closest("[data-msg-id]");
    const thumbs = [
      row,
      message?.querySelector(".bubble-row:not(.media-row) > .msg-actions .rate-btn")?.closest(".bubble-row"),
      message?.querySelector(".media-row > .msg-actions .rate-btn")?.closest(".bubble-row"),
    ]
      .map((at) => at?.querySelectorAll<HTMLElement>(":scope > .msg-actions .rate-btn"))
      .find((found) => found?.length === 2);
    if (thumbs) {
      items.push({ type: "sep" });
      thumbs.forEach((thumb, i) =>
        items.push(
          action(
            thumb.getAttribute("aria-label") ?? "",
            i ? <ThumbsDown size={14} /> : <ThumbsUp size={14} />,
            thumb,
            thumb.getAttribute("aria-pressed") === "true",
          ),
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
