import { useEffect, useState, type MouseEvent, type KeyboardEvent } from "react";
import { api } from "../api";
import { fileExt } from "../answerFiles";
import { byteSize, hasCopy, isTall, isWide, missingNote } from "../askImages";
import { useT } from "../LocaleContext";
import { fileAttrs } from "../fileMenu";
import { fileSrc } from "../transport";
import type { ChoiceImage, ChoiceQuestion } from "../types";
import { ChevronLeft, ChevronRight, ExternalLink, ImageOff, Maximize2, X } from "../icons";
import { MediaPreview, type Shot } from "./MediaPreview";

/**
 * The pictures of one question as the big view steps through them: the
 * question's own first, then each option's. `ids` says which option a
 * picture belongs to (null for the question's), so the view can pick it.
 */
export function questionShots(
  q: ChoiceQuestion,
  label: (optionIndex: number) => { title: string; sub: string },
): { shots: Shot[]; ids: (string | null)[] } {
  const shots: Shot[] = [];
  const ids: (string | null)[] = [];
  for (const img of q.images || []) {
    if (!hasCopy(img)) continue;
    shots.push({ src: fileSrc(img.path), alt: (q.header || q.question || "").trim(), kind: "image", path: img.path });
    ids.push(null);
  }
  (q.options || []).forEach((o, i) => {
    if (!hasCopy(o.image)) return;
    const view = label(i);
    shots.push({
      src: fileSrc(o.image.path),
      alt: view.title,
      caption: view.sub || undefined,
      kind: "image",
      path: o.image.path,
    });
    ids.push(o.id);
  });
  return { shots, ids };
}

function stop(e: MouseEvent | KeyboardEvent) {
  e.stopPropagation();
  e.preventDefault();
}

/**
 * An option's picture, in the row's leading slot with its letter on the
 * corner. A tap on it opens the big view; the rest of the row picks. With no
 * picture, the slot holds the letter, so the labels of a mixed list line up.
 */
export function ChoiceThumb({
  img,
  badge,
  pending,
  onOpen,
}: {
  img: ChoiceImage | null | undefined;
  badge: string;
  pending: boolean;
  onOpen?: () => void;
}) {
  const t = useT();
  const [failed, setFailed] = useState(false);
  if (!img) {
    return (
      <span className="choice-thumb is-none">
        <span className="choice-badge">{badge}</span>
      </span>
    );
  }
  if (!hasCopy(img) || failed) {
    const note = missingNote(img, pending, failed);
    return (
      <span
        className="choice-thumb is-broken"
        title={note === "cleared" ? t("thread.choiceImageCleared") : t("thread.choiceImageFailed")}
      >
        <ImageOff size={18} />
        <span className="choice-badge">{badge}</span>
      </span>
    );
  }
  return (
    <span
      className="choice-thumb"
      role="img"
      aria-label={t("thread.choiceImageOpen")}
      title={t("thread.choiceImageOpen")}
      onClick={(e) => {
        stop(e);
        onOpen?.();
      }}
      // A press on the picture is not a press on the row.
      onPointerDown={(e) => e.stopPropagation()}
    >
      <img src={fileSrc(img.path)} alt="" loading="lazy" draggable={false} onError={() => setFailed(true)} />
      <span className="choice-badge">{badge}</span>
      <span className="zoom" aria-hidden="true">
        <Maximize2 size={11} />
      </span>
    </span>
  );
}

/** A picture of the question: the whole of it, or the top of a tall one. */
function QuestionImage({
  img,
  pending,
  count,
  onOpen,
}: {
  img: ChoiceImage;
  pending: boolean;
  count?: string;
  onOpen: () => void;
}) {
  const t = useT();
  const [failed, setFailed] = useState(false);
  if (!hasCopy(img) || failed) {
    const note = missingNote(img, pending, failed);
    return (
      <div className="choice-media is-broken">
        <ImageOff size={18} />
        <span>{note === "cleared" ? t("thread.choiceImageCleared") : t("thread.choiceImageFailed")}</span>
        {img.url ? (
          // Only a link: the address the bot gave, opened in the browser.
          <a href={img.url} target="_blank" rel="noopener noreferrer" className="choice-media-link">
            <ExternalLink size={13} />
            {t("thread.choiceImageLink")}
          </a>
        ) : null}
      </div>
    );
  }
  const src = fileSrc(img.path);
  const tall = isTall(img);
  return (
    <button
      type="button"
      className={"choice-media" + (tall ? " is-tall" : "")}
      aria-label={t("thread.choiceImageOpen")}
      onClick={onOpen}
      // The picture's own size holds its place while it loads.
      style={img.w && img.h && !tall ? { aspectRatio: `${img.w} / ${img.h}` } : undefined}
    >
      <span className="fill" style={{ backgroundImage: `url("${src}")` }} aria-hidden="true" />
      <img src={src} alt="" loading="lazy" draggable={false} onError={() => setFailed(true)} />
      {count ? <span className="choice-count">{count}</span> : null}
      {tall ? (
        <span className="more">
          <Maximize2 size={11} />
          {t("thread.choiceImageTall")}
        </span>
      ) : null}
    </button>
  );
}

/** The question's pictures: one, or several that slide sideways. */
export function ChoiceImages({
  images,
  pending,
  onOpen,
}: {
  images: ChoiceImage[];
  pending: boolean;
  /** Index among the question's pictures that have a copy. */
  onOpen: (index: number) => void;
}) {
  if (!images.length) return null;
  // The big view steps only through pictures it can show.
  let shown = -1;
  const items = images.map((img, i) => {
    const at = hasCopy(img) ? ++shown : -1;
    return (
      <QuestionImage
        key={i}
        img={img}
        pending={pending}
        count={images.length > 1 ? `${i + 1}/${images.length}` : undefined}
        onOpen={() => at >= 0 && onOpen(at)}
      />
    );
  });
  return images.length > 1 ? <div className="choice-gallery">{items}</div> : items[0];
}

/** The question's pictures, as its choice sheet has them beside the list. */
export type SheetPicturesOf = {
  images: ChoiceImage[];
  pending: boolean;
  /** Index among the question's pictures that have a copy, as `ChoiceImages`. */
  onOpen: (index: number) => void;
  /** The big view is up. The sheet steps aside, keeping what was picked. */
  viewing?: boolean;
};

/**
 * The pictures of a question in its choice sheet, which covers the card that
 * shows them. `strip` is a short row above the search (a phone, or a window
 * with no room beside), `side` one large picture with its neighbors under it,
 * `wide` one picture across the top. A press opens the big view, as on the card.
 */
export function SheetPictures({
  images,
  pending,
  onOpen,
  layout,
  compact = false,
  hidden = false,
}: SheetPicturesOf & {
  layout: "strip" | "side" | "wide";
  /** The phone's keyboard is up: the strip gives its room to the list. */
  compact?: boolean;
  hidden?: boolean;
}) {
  const t = useT();
  const [at, setAt] = useState(0);
  const opens = (i: number) => () => {
    const copy = images.slice(0, i + 1).filter(hasCopy).length - 1;
    if (hasCopy(images[i])) onOpen(copy);
  };
  const many = images.length > 1;

  if (layout === "side") {
    const shown = Math.min(at, images.length - 1);
    return (
      <div className="sheet-pictures is-side">
        <div className="sheet-picture-stage">
          <QuestionImage
            key={shown}
            img={images[shown]}
            pending={pending}
            count={many ? `${shown + 1}/${images.length}` : undefined}
            onOpen={opens(shown)}
          />
          {many ? (
            <>
              <button
                type="button"
                className="sheet-picture-step is-prev"
                aria-label={t("select.picturePrev")}
                title={t("select.picturePrev")}
                disabled={shown === 0}
                onClick={() => setAt(shown - 1)}
              >
                <ChevronLeft size={16} />
              </button>
              <button
                type="button"
                className="sheet-picture-step is-next"
                aria-label={t("select.pictureNext")}
                title={t("select.pictureNext")}
                disabled={shown === images.length - 1}
                onClick={() => setAt(shown + 1)}
              >
                <ChevronRight size={16} />
              </button>
            </>
          ) : null}
        </div>
        {many ? (
          <div className="sheet-picture-thumbs">
            {images.map((img, i) => (
              <button
                key={i}
                type="button"
                className={"sheet-picture-thumb" + (i === shown ? " on" : "")}
                aria-label={t("select.pictureShow", { n: i + 1 })}
                aria-pressed={i === shown}
                onClick={() => setAt(i)}
              >
                {hasCopy(img) ? <img src={fileSrc(img.path)} alt="" loading="lazy" draggable={false} /> : <ImageOff size={16} />}
              </button>
            ))}
          </div>
        ) : null}
      </div>
    );
  }

  const broad = !many && isWide(images[0]);
  return (
    <div
      className={
        "sheet-pictures is-" + layout + (broad ? " is-broad" : "") + (compact ? " is-compact" : "")
      }
      hidden={hidden}
    >
      {images.map((img, i) => (
        <QuestionImage key={i} img={img} pending={pending} onOpen={opens(i)} />
      ))}
      {!many && !broad && layout === "strip" ? (
        <p className="sheet-pictures-note">
          <span>{t("select.pictureOne")}</span>
          <span>{t("select.pictureOpen")}</span>
        </p>
      ) : null}
    </div>
  );
}

/**
 * A file that is not a picture, as the composer shows one: its kind, name
 * and size. A press opens it; the × takes it off while the answer is open.
 */
export function FileChip({
  name,
  path,
  size,
  onOpen,
  onRemove,
  gone = false,
}: {
  name: string;
  /** Where the file is, for its right-click menu. */
  path?: string;
  size?: number | null;
  onOpen?: () => void;
  onRemove?: () => void;
  gone?: boolean;
}) {
  const t = useT();
  return (
    <div className={"attach-chip choice-file-chip" + (gone ? " is-gone" : "")} {...fileAttrs(path ? { path } : null)}>
      <button type="button" className="choice-file-open" disabled={gone || !onOpen} title={name} onClick={onOpen}>
        <span className="attach-file">{fileExt(name)}</span>
        <span className="choice-file-text">
          <span className="attach-name">{name}</span>
          <span className="choice-file-size">{gone ? t("thread.choiceFileCleared") : size != null ? byteSize(size) : ""}</span>
        </span>
      </button>
      {onRemove ? (
        <button
          type="button"
          className="attach-remove"
          title={t("composer.detach")}
          aria-label={t("composer.detachNamed", { name })}
          onClick={onRemove}
        >
          <X size={12} />
        </button>
      ) : null}
    </div>
  );
}

/**
 * What the user attached to an answer, kept on the card: pictures as small
 * tiles that open big, other files as chips that open the file.
 */
export function AnswerImages({ images, onOpenFile }: { images: ChoiceImage[]; onOpenFile?: (path: string) => void }) {
  const t = useT();
  const [open, setOpen] = useState<number | null>(null);
  const pictures = images.filter((img) => !img.file);
  const others = images.filter((img) => img.file);
  const kept = pictures.filter(hasCopy);
  if (!images.length) return null;
  const shots: Shot[] = kept.map((img) => ({ src: fileSrc(img.path), alt: "", kind: "image", path: img.path }));
  return (
    <div className="choice-answer-files">
      {pictures.length ? (
        <div className="choice-answer-photos">
          {pictures.map((img, i) => {
            const at = hasCopy(img) ? kept.indexOf(img) : -1;
            return <AnswerTile key={i} img={img} label={t("thread.choiceImageOpen")} onOpen={() => at >= 0 && setOpen(at)} />;
          })}
        </div>
      ) : null}
      {others.length ? (
        <div className="attach-row choice-answer-chips">
          {others.map((img, i) => (
            <AnswerChip key={i} img={img} onOpen={onOpenFile} />
          ))}
        </div>
      ) : null}
      {open !== null ? <MediaPreview shots={shots} start={open} onClose={() => setOpen(null)} /> : null}
    </div>
  );
}

/** A kept file; once the cache is cleared, it says so and opens nothing. */
function AnswerChip({ img, onOpen }: { img: ChoiceImage; onOpen?: (path: string) => void }) {
  const [gone, setGone] = useState(!hasCopy(img));
  const path = img.path || "";
  const name = img.name || path.split("/").pop() || "file";
  // A chip cannot tell from an <img> whether its file is still there; ask.
  useEffect(() => {
    if (!hasCopy(img)) return;
    let live = true;
    void api.fileStates([path]).then(
      (states) => live && setGone(states[path] === "missing"),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [img, path]);
  return <FileChip name={name} size={img.size} gone={gone} onOpen={onOpen && !gone ? () => onOpen(path) : undefined} />;
}
function AnswerTile({ img, label, onOpen }: { img: ChoiceImage; label: string; onOpen: () => void }) {
  const t = useT();
  const [failed, setFailed] = useState(false);
  if (!hasCopy(img) || failed) {
    return (
      <span className="choice-answer-photo is-broken" title={t("thread.choiceImageCleared")}>
        <ImageOff size={16} />
      </span>
    );
  }
  return (
    <button type="button" className="choice-answer-photo" aria-label={label} onClick={onOpen}>
      <img src={fileSrc(img.path)} alt="" loading="lazy" draggable={false} onError={() => setFailed(true)} />
    </button>
  );
}
