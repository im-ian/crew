import { api } from "./api";
import { MAX_PHOTOS } from "./askImages";
import { readFileData } from "./fileData";
import { knownFileSrc } from "./transport";
import { isWeb, UPLOAD_LIMIT, uploadFailure, webUpload } from "./web";

/** A file attached to a question card's answer, waiting to be sent. */
export type AnswerFile = {
  id: string;
  name: string;
  /** Where `save_upload` (or the phone's upload, or Finder) put it. */
  path: string;
  /** Shown as a thumbnail; anything else is a chip. */
  image: boolean;
  /** Bytes, when known (a Finder drop does not say). */
  size?: number;
  preview?: string;
};

/** What the answer sends of a file: where it is, and the name the user saw. */
export type AnswerAttach = { path: string; name: string };

/** The event Composer sends a question card when Finder files are dropped on it. */
export const FILE_DROP = "crew-file-drop";

/** The largest file an answer takes: what the composer takes. */
export const MAX_FILE_BYTES = UPLOAD_LIMIT;

export type FileRefusal = "tooLarge" | "tooMany" | { error: string };

const PICTURE = /^image\/(png|jpe?g|gif|webp|heic|svg\+xml)$/i;
/** File names an answer shows as a picture, for a Finder drop that has no type. */
export const PICTURE_NAME = /\.(png|jpe?g|gif|webp|heic|svg)$/i;

/**
 * Upload `files` the way the composer does, any kind, up to what the answer
 * still takes. What is refused comes back by name and why.
 */
export async function uploadAnswerFiles(
  files: Iterable<File>,
  have: number,
): Promise<{ files: AnswerFile[]; refused: { name: string; why: FileRefusal }[] }> {
  const out: AnswerFile[] = [];
  const refused: { name: string; why: FileRefusal }[] = [];
  for (const file of files) {
    if (file.size > MAX_FILE_BYTES) {
      refused.push({ name: file.name, why: "tooLarge" });
      continue;
    }
    if (have + out.length >= MAX_PHOTOS) {
      refused.push({ name: file.name, why: "tooMany" });
      continue;
    }
    try {
      const image = PICTURE.test(file.type);
      const data = isWeb() ? null : await readFileData(file);
      const path = data === null ? await webUpload(file, file.name) : await api.saveUpload(file.name, data);
      out.push({
        id: `${Date.now()}-${out.length}-${file.name}`,
        name: file.name,
        path,
        image,
        size: file.size,
        preview: image ? thumbSrc(file, data === null ? null : path) : undefined,
      });
    } catch (err) {
      const why = uploadFailure(err);
      refused.push({ name: file.name, why: why === "tooLarge" ? "tooLarge" : typeof why === "string" ? { error: why } : why });
    }
  }
  return { files: out, refused };
}

/**
 * A picture's thumbnail: the file saved on this Mac, which a draft holds as an
 * address alone, never the base64 read to send it. A phone (`saved` null) holds
 * the file itself, and so does an SVG: a saved name has no extension to say it
 * is one.
 */
export function thumbSrc(file: File, saved: string | null): string {
  // `saved` is the path the upload wrote. `%20` in it is the file's name.
  return saved && file.type !== "image/svg+xml" ? knownFileSrc(saved) : URL.createObjectURL(file);
}

/** Lets go of the memory a taken-off file's thumbnail holds. */
export function freePreview(preview: string | undefined): void {
  if (preview?.startsWith("blob:")) URL.revokeObjectURL(preview);
}

/** Files a paste or a drop carries. */
export function carriedFiles(data: DataTransfer | null | undefined): File[] {
  return data?.files?.length ? Array.from(data.files) : [];
}

/** The short kind a file chip shows: its extension, or FILE. */
export function fileExt(name: string): string {
  const i = name.lastIndexOf(".");
  if (i <= 0 || i === name.length - 1) return "FILE";
  return name.slice(i + 1).slice(0, 4).toUpperCase();
}
