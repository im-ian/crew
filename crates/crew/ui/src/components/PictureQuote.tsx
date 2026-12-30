import { useState } from "react";
import { FileText, ImageOff } from "../icons";
import { useT } from "../LocaleContext";
import { isWindowsPath } from "../fileRef";
import { fileName, mediaKind } from "../markdown";
import { PICTURE_FROM, pictureQuote } from "../reply";
import { fileSrc } from "../transport";
import { MediaPreview } from "./MediaPreview";
import { SentPreviewOpen } from "./RegionNotes";

const IMAGE = /\.(png|jpe?g|gif|webp|bmp|avif|heic|heif|svg)$/i;

/** What a quoted picture is, from its name. Null for a file that is not a picture or a clip. */
export function quoteKind(name: string): "image" | "video" | "audio" | null {
  return mediaKind(name) ?? (IMAGE.test(name) ? "image" : null);
}

/** A path the thumbnail can load: a Mac file, or a Windows drive path. */
function quoteFileSrc(ref: string): string | null {
  return ref.startsWith("/") || isWindowsPath(ref) ? fileSrc(ref) : null;
}

type Quote = NonNullable<ReturnType<typeof pictureQuote>>;

/**
 * The picture a reply is about, on one line: a small thumbnail, "사진", and its
 * name. Pressing it opens that picture in the preview again. A picture that is
 * gone from disk says "사진 없음". It is the picture's own quote, drawn where a
 * reply to a message shows that message's (`ReplyQuote`), and shares its shape.
 */
export function PictureQuote({
  quote,
  refs,
  onPreview,
  agent,
}: {
  quote: Quote;
  /** Several pictures quoted as one: all of them. It says how many, not a name. */
  refs?: readonly string[];
  onPreview?: (open: boolean) => void;
  /** This chat, so reopening draws the areas that were sent about the original. */
  agent?: string | null;
}) {
  const t = useT();
  const [gone, setGone] = useState(false);
  const [markedGone, setMarkedGone] = useState(false);
  const [open, setOpen] = useState(false);
  const name = quote.src === "name" ? quote.name : fileName(quote.name) || quote.name;
  const kind = quoteKind(name);
  const original = quote.src === "url" ? quote.ref : quote.src === "path" ? quoteFileSrc(quote.ref) : null;
  // The copy with the user's boxes drawn on it stands in for the picture while it is there.
  const marked = quote.regions && !markedGone ? quoteFileSrc(quote.regions.marked) : null;
  const src = marked ?? original;
  const canOpen = !!src && !!kind && !gone;
  const drawn = kind === "image" && !!src && !gone;
  const missing = !drawn && (kind === "image" || quote.src === "name");
  const regions = quote.regions ? t("thread.pictureRegions", { n: quote.regions.count }) : "";
  const many = refs && refs.length > 1 ? refs : null;
  const label = many ? t("thread.pictures", { n: many.length }) : t(missing ? "thread.pictureGone" : "thread.picture");
  const about = [`${t("thread.replyToPicture")}: ${many ? label : name}`, regions, missing ? t("thread.pictureGone") : ""]
    .filter(Boolean)
    .join(", ");
  // What the preview of a group pages through: the ones it can load.
  const shots = (many ?? []).flatMap((ref) => {
    const one = pictureQuote({ from: PICTURE_FROM, snippet: ref });
    const at = one?.src === "url" ? ref : one?.src === "path" ? quoteFileSrc(ref) : null;
    return one && at ? [{ src: at, alt: one.name, kind: "image" as const, path: one.src === "path" ? ref : undefined }] : [];
  });
  const show = (on: boolean) => {
    setOpen(on);
    onPreview?.(on);
  };
  return (
    <>
      <button
        type="button"
        className="reply-quote is-picture"
        title={about}
        aria-label={canOpen ? `${about} (${t("thread.pictureOpen")})` : about}
        disabled={!canOpen}
        onClick={() => show(true)}
      >
        <span className="reply-quote-thumb">
          {drawn ? (
            <img src={src} alt="" draggable={false} onError={() => (marked ? setMarkedGone(true) : setGone(true))} />
          ) : missing ? (
            <ImageOff size={12} />
          ) : (
            <FileText size={12} />
          )}
        </span>
        <b className={"reply-quote-who" + (missing ? " is-kept" : "")}>
          {label}
        </b>
        {many ? null : <span className="reply-quote-text">{name}</span>}
        {regions ? <span className="reply-quote-regions">{regions}</span> : null}
      </button>
      {open && many ? (
        <MediaPreview shots={shots} start={0} onClose={() => show(false)} />
      ) : open && kind === "image" && quote.src !== "name" ? (
        <SentPreviewOpen
          path={quote.ref}
          marked={quote.regions?.marked}
          name={name}
          agent={agent}
          onClose={() => show(false)}
        />
      ) : open && src && kind ? (
        <MediaPreview
          shots={[{ src, alt: name, kind, path: quote.src === "path" ? quote.ref : undefined }]}
          start={0}
          onClose={() => show(false)}
        />
      ) : null}
    </>
  );
}
