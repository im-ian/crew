import { useState, type MouseEvent, type KeyboardEvent } from "react";
import { hasCopy, isTall, missingNote } from "../askImages";
import { useT } from "../LocaleContext";
import { fileSrc } from "../transport";
import type { ChoiceImage, ChoiceQuestion } from "../types";
import { ExternalLink, ImageOff, Maximize2 } from "../icons";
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

/** Photos the user attached to an answer, kept small on the card; a tap opens them big. */
export function AnswerImages({ images }: { images: ChoiceImage[] }) {
  const t = useT();
  const [open, setOpen] = useState<number | null>(null);
  const kept = images.filter(hasCopy);
  if (!images.length) return null;
  const shots: Shot[] = kept.map((img) => ({ src: fileSrc(img.path), alt: "", kind: "image", path: img.path }));
  return (
    <div className="choice-answer-photos">
      {images.map((img, i) => {
        const at = hasCopy(img) ? kept.indexOf(img) : -1;
        return (
          <AnswerTile key={i} img={img} label={t("thread.choiceImageOpen")} onOpen={() => at >= 0 && setOpen(at)} />
        );
      })}
      {open !== null ? <MediaPreview shots={shots} start={open} onClose={() => setOpen(null)} /> : null}
    </div>
  );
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
