import { useState } from "react";
import { FileText } from "../icons";
import { useT } from "../LocaleContext";
import { fileName, mediaKind } from "../markdown";
import type { pictureQuote } from "../reply";
import { fileSrc } from "../transport";
import { MediaPreview } from "./MediaPreview";

const IMAGE = /\.(png|jpe?g|gif|webp|bmp|avif|heic|heif|svg)$/i;

/** What a quoted picture is, from its name. Null for a file that is not a picture or a clip. */
export function quoteKind(name: string): "image" | "video" | "audio" | null {
  return mediaKind(name) ?? (IMAGE.test(name) ? "image" : null);
}

type Quote = NonNullable<ReturnType<typeof pictureQuote>>;

/**
 * The picture a reply is about: a small thumbnail and its name, over the
 * reply's words. Pressing it opens that picture in the preview again. A
 * picture that is gone from disk shows "사진 없음" where the thumbnail was.
 * It is the picture's own quote, drawn where a reply to a message shows that
 * message's (`ReplyQuote`), and shares its balloon and spacing.
 */
export function PictureQuote({ quote, alone = false }: { quote: Quote; alone?: boolean }) {
  const t = useT();
  const [gone, setGone] = useState(false);
  const [markedGone, setMarkedGone] = useState(false);
  const [open, setOpen] = useState(false);
  const name = quote.src === "name" ? quote.name : fileName(quote.name) || quote.name;
  const kind = quoteKind(name);
  const original =
    quote.src === "url" ? quote.ref : quote.src === "path" && quote.ref.startsWith("/") ? fileSrc(quote.ref) : null;
  // The copy with the user's boxes drawn on it stands in for the picture while it is there.
  const marked = quote.regions && quote.regions.marked.startsWith("/") && !markedGone ? fileSrc(quote.regions.marked) : null;
  const src = marked ?? original;
  const canOpen = !!src && !!kind && !gone;
  return (
    <>
      <button
        type="button"
        className={"reply-quote is-picture" + (alone ? " is-alone" : "")}
        title={t("thread.pictureOpen")}
        disabled={!canOpen}
        onClick={() => setOpen(true)}
      >
        <span className="reply-quote-thumb">
          {kind === "image" && src && !gone ? (
            <img src={src} alt="" draggable={false} onError={() => (marked ? setMarkedGone(true) : setGone(true))} />
          ) : kind === "image" || quote.src === "name" ? (
            <span className="reply-quote-thumb-none">{t("thread.pictureGone")}</span>
          ) : (
            <FileText size={16} />
          )}
        </span>
        <span className="reply-quote-pic">
          <span className="reply-quote-to">{t("thread.replyToPicture")}</span>
          <span className="reply-quote-text">{name}</span>
          {quote.regions ? (
            <span className="reply-quote-regions">{t("thread.pictureRegions", { n: quote.regions.count })}</span>
          ) : null}
        </span>
      </button>
      {open && src && kind ? (
        <MediaPreview
          shots={[{ src, alt: name, kind, path: quote.src === "path" ? quote.ref : undefined }]}
          start={0}
          onClose={() => setOpen(false)}
        />
      ) : null}
    </>
  );
}
