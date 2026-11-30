import { api } from "./api";
import { MAX_PHOTOS } from "./askImages";
import { readFileData } from "./fileData";
import { isWeb, uploadFailure, webUpload } from "./web";

/** A photo attached to a question card's answer, waiting to be sent. */
export type AnswerPhoto = {
  id: string;
  name: string;
  /** Where `save_upload` (or the phone's upload) put it. */
  path: string;
  preview: string;
};

/** The event Composer sends a question card when Finder files are dropped on it. */
export const PHOTO_DROP = "crew-photo-drop";

/** The largest photo an answer takes, as the daemon checks it. */
export const MAX_PHOTO_BYTES = 10 * 1024 * 1024;

export type PhotoRefusal = "notImage" | "tooLarge" | "tooMany" | { error: string };

/**
 * Upload the pictures among `files` the way the composer does, up to what
 * the answer still takes. What is refused comes back by name and why.
 */
export async function uploadAnswerPhotos(
  files: Iterable<File>,
  have: number,
): Promise<{ photos: AnswerPhoto[]; refused: { name: string; why: PhotoRefusal }[] }> {
  const photos: AnswerPhoto[] = [];
  const refused: { name: string; why: PhotoRefusal }[] = [];
  for (const file of files) {
    if (!file.type.startsWith("image/")) {
      refused.push({ name: file.name, why: "notImage" });
      continue;
    }
    if (file.size > MAX_PHOTO_BYTES) {
      refused.push({ name: file.name, why: "tooLarge" });
      continue;
    }
    if (have + photos.length >= MAX_PHOTOS) {
      refused.push({ name: file.name, why: "tooMany" });
      continue;
    }
    try {
      const data = isWeb() ? null : await readFileData(file);
      const path = data === null ? await webUpload(file, file.name) : await api.saveUpload(file.name, data);
      photos.push({
        id: `${Date.now()}-${photos.length}-${file.name}`,
        name: file.name,
        path,
        preview: data ?? URL.createObjectURL(file),
      });
    } catch (err) {
      const why = uploadFailure(err);
      refused.push({ name: file.name, why: why === "tooLarge" ? "tooLarge" : typeof why === "string" ? { error: why } : why });
    }
  }
  return { photos, refused };
}

/** Files a paste or a drop carries, pictures or not. */
export function carriedFiles(data: DataTransfer | null | undefined): File[] {
  return data?.files?.length ? Array.from(data.files) : [];
}
