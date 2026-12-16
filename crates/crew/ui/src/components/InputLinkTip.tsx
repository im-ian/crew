import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { api } from "../api";
import { useT } from "../LocaleContext";
import { ExternalLink, Link, Pencil, Unlink } from "../icons";
import { safeHref } from "../inputLinks";

/** Long enough to cross from the link into its popover without it closing. */
const HIDE_MS = 200;
/** Space between the link and its popover. */
const GAP = 6;
/** Height the popover needs above a link, the address form being the taller. */
const ROOM = 170;
/** Space kept between the popover and the window's edge. */
const EDGE = 8;

type Target = { el: HTMLElement; rect: DOMRect };

/**
 * The popover of a link in a box people type in: its address, and opening it,
 * changing its address and taking the link off. It shows when the pointer rests
 * on the link or the link is tapped, and goes when the pointer leaves, the box
 * changes under it, or Escape. Returns the popover to draw beside the box.
 */
export function useInputLinkTip(box: RefObject<HTMLElement | null>): ReactNode {
  const t = useT();
  const [target, setTarget] = useState<Target | null>(null);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [bad, setBad] = useState(false);
  const hide = useRef<number | undefined>(undefined);
  const pop = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const pinned = useRef(false);
  // The popover's own width, measured once it is drawn, so it can be kept inside the window.
  const [width, setWidth] = useState(0);

  const linkAt = (node: EventTarget | null): HTMLElement | null =>
    node instanceof Element ? (node.closest("[data-link]") as HTMLElement | null) : null;

  const close = () => {
    window.clearTimeout(hide.current);
    pinned.current = false;
    setTarget(null);
    setEditing(false);
    setBad(false);
  };

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const show = (link: HTMLElement) => {
      window.clearTimeout(hide.current);
      setTarget((cur) => (cur?.el === link ? cur : { el: link, rect: link.getBoundingClientRect() }));
    };
    const later = () => {
      window.clearTimeout(hide.current);
      if (pinned.current) return;
      hide.current = window.setTimeout(close, HIDE_MS);
    };
    const over = (e: MouseEvent) => {
      const link = linkAt(e.target);
      if (link) show(link);
    };
    const out = (e: MouseEvent) => {
      if (linkAt(e.target) && !pop.current?.contains(e.relatedTarget as Node | null)) later();
    };
    const click = (e: MouseEvent) => {
      const link = linkAt(e.target);
      if (!link) return;
      show(link);
      pinned.current = true;
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    el.addEventListener("mouseover", over);
    el.addEventListener("mouseout", out);
    el.addEventListener("click", click);
    el.addEventListener("keydown", key);
    el.addEventListener("input", close);
    return () => {
      el.removeEventListener("mouseover", over);
      el.removeEventListener("mouseout", out);
      el.removeEventListener("click", click);
      el.removeEventListener("keydown", key);
      el.removeEventListener("input", close);
      window.clearTimeout(hide.current);
    };
  }, [box]);

  // A tap or click elsewhere, or the page moving under it, puts it away.
  useEffect(() => {
    if (!target) return;
    const away = (e: Event) => {
      if (pop.current?.contains(e.target as Node) || linkAt(e.target) === target.el) return;
      close();
    };
    const move = (e: Event) => {
      if (!pop.current?.contains(e.target as Node)) close();
    };
    document.addEventListener("pointerdown", away, true);
    window.addEventListener("scroll", move, true);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      window.removeEventListener("scroll", move, true);
      window.removeEventListener("resize", close);
    };
  }, [target]);

  useLayoutEffect(() => {
    const w = pop.current?.getBoundingClientRect().width ?? 0;
    if (w && w !== width) setWidth(w);
  });

  useEffect(() => {
    if (editing) field.current?.focus();
  }, [editing]);

  if (!target || !target.el.isConnected) return null;
  const link = target.el;
  const href = link.dataset.link ?? "";
  const changed = () => box.current?.dispatchEvent(new Event("input", { bubbles: true }));
  const backToBox = () => {
    const sel = link.ownerDocument.getSelection();
    box.current?.focus();
    if (sel && link.isConnected) {
      const r = link.ownerDocument.createRange();
      r.setStartAfter(link);
      r.collapse(true);
      sel.removeAllRanges();
      sel.addRange(r);
    }
  };
  const open = () => {
    void api.openUrl(href);
    close();
  };
  const startEdit = () => {
    setDraft(href);
    setBad(false);
    setEditing(true);
  };
  const apply = () => {
    const next = safeHref(draft);
    if (!next) {
      setBad(true);
      return;
    }
    link.dataset.link = next;
    close();
    changed();
    backToBox();
  };
  const remove = () => {
    const words = link.ownerDocument.createTextNode(link.textContent ?? "");
    link.replaceWith(words);
    close();
    box.current?.focus();
    const sel = words.ownerDocument.getSelection();
    if (sel) {
      const r = words.ownerDocument.createRange();
      r.setStart(words, words.length);
      r.collapse(true);
      sel.removeAllRanges();
      sel.addRange(r);
    }
    changed();
  };

  const rect = link.getBoundingClientRect();
  // Above the link by default, so it never covers the rest of the text or the
  // send button below it; under it only when there is no room above.
  const above = rect.top >= ROOM;
  const style = {
    left: Math.max(EDGE, Math.min(rect.left, window.innerWidth - width - EDGE)),
    ...(above ? { bottom: window.innerHeight - rect.top + GAP } : { top: rect.bottom + GAP }),
  };

  return createPortal(
    <div
      ref={pop}
      className={editing ? "input-link-pop is-editing" : "input-link-pop"}
      role="dialog"
      aria-label={t("inputLink.label")}
      style={style}
      onMouseEnter={() => window.clearTimeout(hide.current)}
      onMouseLeave={() => {
        if (!pinned.current) hide.current = window.setTimeout(close, HIDE_MS);
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          close();
          backToBox();
        }
      }}
    >
      {editing ? (
        <form
          className="input-link-edit"
          onSubmit={(e) => {
            // React lets a portal's events climb its parents; without this the
            // composer's own form would take 적용 for sending the message.
            e.preventDefault();
            e.stopPropagation();
            apply();
          }}
        >
          <label className="input-link-label" htmlFor="input-link-address">
            {t("inputLink.address")}
          </label>
          <input
            id="input-link-address"
            ref={field}
            className="input-link-field"
            type="url"
            inputMode="url"
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
            value={draft}
            aria-invalid={bad || undefined}
            onChange={(e) => {
              setDraft(e.target.value);
              setBad(false);
            }}
          />
          {bad ? (
            <p role="alert" className="input-link-bad">
              {t("inputLink.invalid")}
            </p>
          ) : null}
          <div className="input-link-actions">
            <button type="submit">{t("inputLink.apply")}</button>
            <button type="button" onClick={() => { close(); backToBox(); }}>
              {t("inputLink.cancel")}
            </button>
          </div>
        </form>
      ) : (
        <div className="input-link-row">
          <Link size={14} className="input-link-icon" />
          <p className="input-link-url" title={href}>
            {href}
          </p>
          <span className="input-link-sep" aria-hidden="true" />
          <div className="input-link-tools">
            <button type="button" onClick={open} aria-label={t("inputLink.open")} title={t("inputLink.open")}>
              <ExternalLink size={16} />
            </button>
            <button type="button" onClick={startEdit} aria-label={t("inputLink.edit")} title={t("inputLink.edit")}>
              <Pencil size={16} />
            </button>
            <button type="button" onClick={remove} aria-label={t("inputLink.remove")} title={t("inputLink.remove")}>
              <Unlink size={16} />
            </button>
          </div>
        </div>
      )}
    </div>,
    document.body,
  );
}
