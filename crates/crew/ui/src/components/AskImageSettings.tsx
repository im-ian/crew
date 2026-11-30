import { useEffect, useState } from "react";
import { api, errMsg } from "../api";
import { byteSize } from "../askImages";
import { useT } from "../LocaleContext";
import type { AskImageCache } from "../types";

/** How far back a clean-up reaches: every answered card, or only old ones. */
const OLD_DAYS = 30;

/**
 * Settings › Chat: what the pictures on question cards take, and a button
 * that clears them. A card still waiting for an answer keeps its pictures;
 * one that is done shows that its picture was cleared.
 */
export function AskImageSettings({ active }: { active: boolean }) {
  const t = useT();
  const [cache, setCache] = useState<AskImageCache | null>(null);
  const [range, setRange] = useState<"all" | "old">("all");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    if (!active) return;
    void api.askImageCache().then(setCache, (err) => setError(errMsg(err)));
  }, [active]);

  async function clear() {
    setBusy(true);
    setNote("");
    setError("");
    try {
      const next = await api.askImageCache(true, range === "old" ? OLD_DAYS : null);
      setCache(next);
      const files = next.removed_files ?? 0;
      setNote(
        files
          ? t("settings.askImages.cleared", { files, size: byteSize(next.removed_bytes ?? 0) })
          : t("settings.askImages.none"),
      );
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setBusy(false);
    }
  }

  const clearable = !!cache && cache.files > cache.open_files;
  return (
    <div className="ask-image-cache">
      <div className="settings-notify">
        <span className="field">{t("settings.askImages")}</span>
        <span className="ask-image-size">
          {cache
            ? cache.files
              ? t("settings.askImages.size", { size: byteSize(cache.bytes), files: cache.files })
              : t("settings.askImages.empty")
            : "…"}
        </span>
      </div>
      {cache && cache.open_files ? (
        <p className="apply-note">
          {t("settings.askImages.open", { files: cache.open_files, size: byteSize(cache.open_bytes) })}
        </p>
      ) : null}
      <div className="ask-image-clear">
        <select
          className="textin"
          aria-label={t("settings.askImages")}
          value={range}
          disabled={busy}
          onChange={(e) => setRange(e.target.value as "all" | "old")}
        >
          <option value="all">{t("settings.askImages.range.all")}</option>
          <option value="old">{t("settings.askImages.range.old")}</option>
        </select>
        <button type="button" className="ghost" disabled={busy || !clearable} onClick={() => void clear()}>
          {t("settings.askImages.clear")}
        </button>
      </div>
      <p className="apply-note">{t("settings.askImages.note")}</p>
      {note ? <p className="apply-note">{note}</p> : null}
      {error ? <p className="field-hint mobile-error">{error}</p> : null}
    </div>
  );
}
