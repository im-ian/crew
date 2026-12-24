import { useEffect, useState } from "react";
import { useT } from "../LocaleContext";
import { fileAttrs } from "../fileMenu";
import { Play, X } from "../icons";
import type { PictureMarks, PictureRegion } from "../pictureRegions";
import { MediaPreview, type Shot } from "./MediaPreview";

/** A photo or clip waiting in the composer, in the order it was attached. */
export type AttachPhoto = {
  id: string;
  name: string;
  path: string;
  preview: string;
  media?: "video";
  /** Boxes drawn on it, to go with it. */
  regions?: PictureRegion[];
};

/**
 * Thumbnails above the composer. A press or Enter opens the same preview a
 * sent picture uses. The remove button sits outside that control, so taking
 * a file off does not open it. `inRow` draws them small, as chips of the line
 * they share with quotes and files. With `onMarks` boxes can be drawn on a
 * picture before it is sent; the holder keeps them.
 */
export function AttachPhotos({
  photos,
  onRemove,
  onMarks,
  inRow = false,
}: {
  photos: AttachPhoto[];
  onRemove: (id: string) => void;
  onMarks?: (id: string, marks: PictureMarks) => void;
  inRow?: boolean;
}) {
  const t = useT();
  const [openId, setOpenId] = useState<string | null>(null);
  const index = photos.findIndex((a) => a.id === openId);
  // A chat switch swaps the row in place. Drop a preview whose file is gone,
  // so coming back does not open it again.
  useEffect(() => {
    if (openId && index < 0) setOpenId(null);
  }, [openId, index]);
  const shots: Shot[] = photos.map((a) => ({
    src: a.preview,
    alt: a.name,
    kind: a.media === "video" ? "video" : "image",
    path: a.path,
  }));
  const items = photos.map((a) => {
    const count = a.regions?.length ? t("thread.pictureRegions", { n: a.regions.length }) : "";
    return (
      <div
        key={a.id}
        className={inRow ? "attach-chip is-photo" : "attach-photo"}
        data-chip={inRow || undefined}
        title={inRow ? a.name : undefined}
        {...fileAttrs({ path: a.path })}
      >
        <button
          type="button"
          className="attach-photo-frame"
          aria-label={count ? `${a.name}, ${count}` : a.name}
          onClick={() => setOpenId(a.id)}
          onKeyDown={(e) => {
            if (e.key !== "Enter" && e.key !== " ") return;
            e.preventDefault();
            setOpenId(a.id);
          }}
        >
          {a.media === "video" ? (
            <>
              <video src={`${a.preview}#t=0.1`} muted playsInline preload="metadata" />
              <span className="attach-play">
                <Play size={inRow ? 8 : 12} className="md-media-play" />
              </span>
            </>
          ) : (
            <img src={a.preview} alt="" decoding="async" />
          )}
          {count ? <span className="attach-regions">{count}</span> : null}
        </button>
        <button
          type="button"
          className="attach-remove"
          title={t("composer.detach")}
          aria-label={t("composer.detachNamed", { name: a.name })}
          onClick={() => onRemove(a.id)}
        >
          <X size={12} />
        </button>
      </div>
    );
  });
  return (
    <>
      {inRow ? items : <div className={"attach-photos" + (photos.length === 1 ? " is-one" : "")}>{items}</div>}
      {index >= 0 ? (
        <MediaPreview
          shots={shots}
          start={index}
          onClose={() => setOpenId(null)}
          reply={false}
          marks={
            onMarks && {
              of: (i) => photos[i]?.regions ?? [],
              set: (i, marks) => {
                if (photos[i]) onMarks(photos[i].id, marks);
              },
            }
          }
        />
      ) : null}
    </>
  );
}
