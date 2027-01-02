import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api, errMsg, type FileState } from "../api";
import { loadLocks, setFileLock, useFileLocks } from "../fileLocks";
import { FILE_TRASHED, LOCKED_FILE, fileAt, fileMenuItems, folderOf } from "../fileMenu";
import { opensInPanel, type FileTarget } from "../fileRef";
import { canWriteClipboardImage } from "../clipboard";
import { mediaAnswer, needsCopy } from "../hiddenMedia";
import { copyPicture } from "../pictureCopy";
import { expandHome } from "../homeDir";
import { Bookmark, BookmarkX, Copy, MessageSquareShare, Reply, ThumbsDown, ThumbsUp } from "../icons";
import { useT } from "../LocaleContext";
import { fileSrc } from "../transport";
import { isCrewUpload } from "../uploadGone";
import { isLongPress } from "../mobile";
import { isWeb, openInTab } from "../web";
import { ContextMenu, useMenuDismiss, type MenuEntry } from "./ContextMenu";
import { pictureRows } from "../pictureRows";
import { copyText } from "./CopyButton";
import { fileMedia, splitFilePath } from "./FileView";
import { Modal } from "./Modal";

type Menu = {
  x: number;
  y: number;
  target: FileTarget;
  state: FileState;
  inComposer: boolean;
  name: string | null;
  /** The picture the press was on, as it is on screen; null when on none. */
  shown: { src: string; quarters: number } | null;
  /** The chat's picture group the press was in, and the picture as the chat names it. */
  picture: { row: Element; path: string | null } | null;
};

/** Where to read a picture that is not on screen; under a hidden folder, Crew's copy of it. */
async function fileUrl(path: string): Promise<string> {
  if (!needsCopy(path)) return fileSrc(path);
  const answer = mediaAnswer((await api.mediaPaths([path]))[0]);
  if (!("path" in answer)) throw new Error(answer.reason);
  return fileSrc(answer.path);
}

/** The written name, only for a phone's long press of a chat file chip. */
function pressedName(e: MouseEvent): string | null {
  if (!(e.target instanceof Element)) return null;
  const name = e.target.closest("[data-file-label]")?.getAttribute("data-file-label");
  if (!name) return null;
  const coarse = typeof window.matchMedia === "function" && window.matchMedia("(pointer: coarse)").matches;
  return isLongPress(e) || coarse ? name : null;
}

/**
 * The menu every file in the app opens: a right click, or a held finger on a
 * phone, on an element marked with `fileAttrs`. Moving to the Trash asks first.
 */
export function FileMenu({
  openFile,
  attach,
  notify,
  onOpen,
}: {
  /** Shows a file beside the chat. */
  openFile: (target: FileTarget) => void;
  /** Attaches a path to the open chat's box; null when there is no box. */
  attach: () => ((path: string) => void) | null;
  notify: (text: string, tone: "ok" | "error") => void;
  /** Another menu that is up gives way. */
  onOpen?: () => void;
}) {
  const t = useT();
  const locks = useFileLocks();
  const [menu, setMenu] = useState<Menu | null>(null);
  const [trashing, setTrashing] = useState<string | null>(null);
  const asked = useRef(0);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const opened = useRef(onOpen);
  opened.current = onOpen;

  useEffect(() => {
    function onMenu(e: MouseEvent) {
      const target = fileAt(e.target);
      const seq = ++asked.current;
      if (!target) return setMenu(null);
      e.preventDefault();
      // Not the menu of the row around it too.
      e.stopPropagation();
      opened.current?.();
      const { clientX: x, clientY: y } = e;
      // A file already waiting in the chat box is not attached again.
      const inComposer = e.target instanceof Element && !!e.target.closest(".composer, .choice-card");
      const name = pressedName(e);
      const row = e.target instanceof Element ? e.target.closest(".media-row") : null;
      const img = e.target instanceof Element ? e.target.closest("img") : null;
      const shown = img ? { src: img.currentSrc || img.src, quarters: Number(img.dataset.quarters) || 0 } : null;
      const picture = row ? { row, path: img ? target.path : null } : null;
      const written = expandHome(target.path);
      void api
        .resolveFile(written, target)
        .catch(() => ({ path: written, state: "missing" as const }))
        .then((found) => {
          // A later press asked for another menu.
          if (seq !== asked.current) return;
          // Another device may have locked it since.
          if (isCrewUpload(found.path)) void loadLocks();
          setMenu({ x, y, inComposer, name, shown, picture, target: { ...target, path: found.path }, state: found.state });
        });
    }
    document.addEventListener("contextmenu", onMenu, true);
    return () => document.removeEventListener("contextmenu", onMenu, true);
  }, []);

  // What Escape takes down. It listens from the start of the app, so a layer
  // opened later (the picture preview, a sheet) does not take the key first.
  const up = useRef<(() => void) | null>(null);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || !up.current) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      up.current();
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, []);
  up.current = trashing
    ? () => setTrashing(null)
    : menu
      ? () => {
          asked.current += 1;
          setMenu(null);
        }
      : null;

  // Escape is taken above, from the start of the app.
  useMenuDismiss(
    !!menu,
    ".file-menu",
    () => {
      asked.current += 1;
      setMenu(null);
    },
    false,
  );

  useEffect(() => {
    if (trashing) cancelRef.current?.focus();
  }, [trashing]);

  const failed = (err: unknown) => notify(t("fileMenu.failed", { error: err instanceof Error ? err.message : String(err) }), "error");
  const copy = (text: string) => void copyText(text).then((ok) => ok && notify(t("common.copied"), "ok"));

  let items: ReturnType<typeof fileMenuItems> = [];
  if (menu) {
    const { path } = menu.target;
    const shows = opensInPanel(path) || !!fileMedia(path);
    const to = menu.inComposer ? null : attach();
    // Every row closes the menu first.
    const run = (act: () => void) => () => {
      setMenu(null);
      act();
    };
    const copyImage =
      fileMedia(path) === "image" && canWriteClipboardImage()
        ? run(() => {
            // Called in the press: the phone's browser drops it after a wait.
            void copyPicture(menu.shown?.src ?? fileUrl(path), menu.shown?.quarters).then(
              (done) => done && notify(t("common.copied"), "ok"),
              failed,
            );
          })
        : undefined;
    // In the chat it sits under the picture's reply, as a balloon's copy does.
    const underReply = !!menu.picture?.path;
    items = fileMenuItems({
      state: menu.state,
      web: isWeb(),
      shows,
      canAttach: !!to,
      lock: isCrewUpload(path)
        ? {
            locked: locks.has(path),
            toggle: run(() => {
              const on = !locks.has(path);
              void setFileLock(path, on).then(
                () => notify(t(on ? "fileMenu.locked" : "fileMenu.unlocked"), "ok"),
                failed,
              );
            }),
          }
        : undefined,
      ...(menu.name ? { name: menu.name } : {}),
      t,
      on: {
        open: run(() => (shows ? openFile(menu.target) : void openInTab(fileSrc(path)))),
        ...(!underReply && copyImage ? { copyImage } : null),
        openWith: run(() => void api.openPath(path).catch(failed)),
        reveal: run(() => void api.revealPath(path).catch(failed)),
        copyPath: run(() => copy(path)),
        copyName: run(() => copy(splitFilePath(path).name)),
        copyFolder: run(() => copy(folderOf(path))),
        attach: run(() => {
          to?.(path);
          notify(t("fileMenu.attached"), "ok");
        }),
        trash: run(() => setTrashing(path)),
      },
    });
    if (menu.picture) {
      const copy: MenuEntry | null =
        underReply && copyImage
          ? { type: "action", icon: Copy, label: t("image.copy"), onClick: copyImage, disabled: menu.state !== "exists" }
          : null;
      items = [...pictureItems(menu.picture, run, copy), ...items];
    }
  }

  /** What a picture in the chat offers above its file's rows: a reply and its copy, its message's forward and thumbs. */
  function pictureItems(
    { row, path }: NonNullable<Menu["picture"]>,
    run: (act: () => void) => () => void,
    copy: MenuEntry | null,
  ): MenuEntry[] {
    const top: MenuEntry[] = [];
    const own = path ? pictureRows.get(row) : undefined;
    if (own) {
      top.push({ type: "action", icon: Reply, label: t("thread.reply"), onClick: run(() => own.reply(path!)) });
      if (copy) top.push(copy);
      const mark = own.bookmark(path!);
      if (mark) {
        const label = t(mark.on ? "bookmark.remove" : "bookmark.add");
        top.push({ type: "action", icon: mark.on ? BookmarkX : Bookmark, label, onClick: run(mark.toggle) });
      }
      top.push({ type: "sep" });
    } else if (copy) {
      top.push(copy, { type: "sep" });
    }
    const forward = row.querySelector<HTMLElement>(":scope > .msg-actions .forward-btn");
    if (forward) {
      const label = forward.getAttribute("aria-label") ?? "";
      top.push({ type: "action", icon: MessageSquareShare, label, onClick: run(() => forward.click()) }, { type: "sep" });
    }
    const thumbs = row.querySelectorAll<HTMLElement>(":scope > .msg-actions .rate-btn");
    thumbs.forEach((thumb, i) =>
      top.push({
        type: "action",
        icon: i ? ThumbsDown : ThumbsUp,
        label: thumb.getAttribute("aria-label") ?? "",
        checked: thumb.getAttribute("aria-pressed") === "true",
        onClick: run(() => thumb.click()),
      }),
    );
    if (thumbs.length) top.push({ type: "sep" });
    return top;
  }

  function trash() {
    const path = trashing;
    if (!path) return;
    setTrashing(null);
    void api.trashFile(path).then(() => {
      window.dispatchEvent(new CustomEvent(FILE_TRASHED, { detail: path }));
      notify(t("fileMenu.trashed"), "ok");
    }, (err) => {
      if (errMsg(err) !== LOCKED_FILE) return failed(err);
      // Locked on another device since the menu opened: show its mark too.
      void loadLocks();
      notify(t("fileMenu.trashRefused"), "error");
    });
  }

  return createPortal(
    <>
      <div className="file-menu">
        <ContextMenu open={!!menu} x={menu?.x ?? 0} y={menu?.y ?? 0} items={items} />
      </div>
      {trashing ? (
        <div className="file-trash">
          <Modal open title={t("fileMenu.trashTitle")} onClose={() => setTrashing(null)} closeButton={false}>
            <p>{t("fileMenu.trashBody", { name: splitFilePath(trashing).name })}</p>
            <p className="confirm-note file-trash-path">{trashing}</p>
            <div className="actions spread">
              <button ref={cancelRef} type="button" className="ghost" onClick={() => setTrashing(null)}>
                {t("common.cancel")}
              </button>
              <button type="button" className="danger" onClick={trash}>
                {t("fileMenu.trash")}
              </button>
            </div>
          </Modal>
        </div>
      ) : null}
    </>,
    document.body,
  );
}
