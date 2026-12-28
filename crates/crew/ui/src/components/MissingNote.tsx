import type { ReactNode } from "react";
import { fileAttrs } from "../fileMenu";
import { refusalKey, type MediaRefusal } from "../hiddenMedia";
import { FileX, ImageOff } from "../icons";
import { useT } from "../LocaleContext";
import { missingReason } from "../markdown";
import { isCrewUpload } from "../uploadGone";

// A file Crew saved has its dot written as `_` (`…-image_png`).
const PICTURE = /[._](png|jpe?g|gif|webp|bmp|heic|avif|svg|mp4|m4v|mov|webm|ogv|mkv)$/i;

/** Where a file on this Mac was looked for, and why it is not shown. */
export function MissingNote({
  path,
  name,
  inline = false,
  reason,
}: {
  path: string;
  name?: ReactNode;
  inline?: boolean;
  reason?: MediaRefusal;
}) {
  const t = useT();
  const cause = reason ?? missingReason(path);
  // A file Crew kept itself has no place the user would know to look.
  const why =
    cause === "missing" && isCrewUpload(path) ? t("file.gone") : t(refusalKey(cause), { path });
  const Mark = PICTURE.test(path) ? ImageOff : FileX;
  return (
    <span className={"md-missing" + (inline ? " is-inline" : "")} role="note" title={path} {...fileAttrs({ path })}>
      {name ? <span className="md-missing-name">{name}</span> : null}
      <span className="md-missing-why">
        {cause === "missing" ? <Mark className="md-mark" size={14} /> : null}
        {why}
      </span>
    </span>
  );
}
