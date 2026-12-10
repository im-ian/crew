import { useEffect, useState } from "react";
import { api, errMsg } from "../api";
import { byteSize } from "../askImages";
import type { MessageKey } from "../i18n";
import { useT } from "../LocaleContext";
import type { AskImageCache } from "../types";
import { Select } from "./Select";

/** How far back a clean-up reaches: everything it may clear, or only old files. */
const OLD_DAYS = 30;

/** A store Crew fills on its own and the user may clear. */
export type CacheItem = {
  id: string;
  label: MessageKey;
  /** What "all" clears. */
  all: MessageKey;
  empty: MessageKey;
  note: MessageKey;
  /** What it takes; with `purge`, after clearing (only files older than the days, when given). */
  load: (purge: boolean, olderThanDays: number | null) => Promise<AskImageCache>;
};

/**
 * Crew's own stores, safe to clear. Question attachments keep those of cards
 * still waiting; copies from hidden folders are made again when a chat shows
 * them. Files the user attached to a message are not here: nothing makes
 * them again.
 */
export const CACHES: readonly CacheItem[] = [
  {
    id: "asks",
    label: "settings.askImages",
    all: "settings.askImages.range.all",
    empty: "settings.askImages.empty",
    note: "settings.askImages.note",
    load: (purge, days) => api.askImageCache(purge, days),
  },
  {
    id: "hidden-media",
    label: "settings.hiddenMedia",
    all: "settings.hiddenMedia.range.all",
    empty: "settings.hiddenMedia.empty",
    note: "settings.hiddenMedia.note",
    load: (purge, days) => api.hiddenMediaCache(purge, days),
  },
];

/** Settings › Storage: each of Crew's stores, what it takes, and a way to clear it. */
export function StorageSettings({ active, items = CACHES }: { active: boolean; items?: readonly CacheItem[] }) {
  return (
    <div className="storage-list">
      {items.map((item) => (
        <CacheRow key={item.id} item={item} active={active} />
      ))}
    </div>
  );
}

function CacheRow({ item, active }: { item: CacheItem; active: boolean }) {
  const t = useT();
  const [cache, setCache] = useState<AskImageCache | null>(null);
  const [range, setRange] = useState<"all" | "old">("all");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    if (!active) return;
    void item.load(false, null).then(setCache, (err) => setError(errMsg(err)));
  }, [active, item]);

  async function clear() {
    setBusy(true);
    setNote("");
    setError("");
    try {
      const next = await item.load(true, range === "old" ? OLD_DAYS : null);
      setCache(next);
      const files = next.removed_files ?? 0;
      setNote(
        files
          ? t("settings.storage.cleared", { files, size: byteSize(next.removed_bytes ?? 0) })
          : t("settings.storage.none"),
      );
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setBusy(false);
    }
  }

  const clearable = !!cache && cache.files > cache.open_files;
  return (
    <div className="ask-image-cache" data-cache={item.id}>
      <div className="settings-notify">
        <span className="field">{t(item.label)}</span>
        <span className="ask-image-size">
          {cache
            ? cache.files
              ? t("settings.storage.size", { size: byteSize(cache.bytes), files: cache.files })
              : t(item.empty)
            : "…"}
        </span>
      </div>
      <div className="ask-image-clear">
        <Select
          ariaLabel={t(item.label)}
          value={range}
          disabled={busy}
          options={[
            { value: "all", label: t(item.all) },
            { value: "old", label: t("settings.storage.range.old") },
          ]}
          onChange={setRange}
        />
        <button type="button" className="ghost" disabled={busy || !clearable} onClick={() => void clear()}>
          {t("settings.storage.clear")}
        </button>
      </div>
      {/* Every word about the store sits under its controls, in one place. */}
      <p className="apply-note">
        {t(item.note)}
        {cache && cache.open_files
          ? " " + t("settings.askImages.open", { files: cache.open_files, size: byteSize(cache.open_bytes) })
          : ""}
      </p>
      {note ? <p className="apply-note">{note}</p> : null}
      {error ? <p className="field-hint mobile-error">{error}</p> : null}
    </div>
  );
}
