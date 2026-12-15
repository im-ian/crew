import { useEffect, useState } from "react";
import { api } from "./api";

const CLEARED = "crew:uploads-cleared";

/** A file Crew keeps itself: something pasted, drawn or attached. */
export function isCrewUpload(path: string): boolean {
  return /\/Application Support\/crew\/uploads\//.test(path);
}

/** Settings cleared stored files, so what is on screen looks again. */
export function uploadsCleared() {
  window.dispatchEvent(new Event(CLEARED));
}

/**
 * True once a file Crew kept is no longer there, so its message can say so
 * without a click. Other paths are never asked about.
 */
export function useUploadGone(path: string | null | undefined): boolean {
  const [gone, setGone] = useState(false);
  useEffect(() => {
    setGone(false);
    if (!path || !isCrewUpload(path)) return;
    let live = true;
    const look = () =>
      void Promise.resolve(api.fileStates?.([path])).then(
        (states) => live && setGone(states?.[path] === "missing"),
        () => {},
      );
    look();
    window.addEventListener(CLEARED, look);
    return () => {
      live = false;
      window.removeEventListener(CLEARED, look);
    };
  }, [path]);
  return gone;
}
