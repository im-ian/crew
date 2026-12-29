import { useState } from "react";
import { useLocale, useT } from "../LocaleContext";
import type { ArchivedGroup } from "../types";
import { Avatar } from "./Avatar";
import { ChevronDown } from "../icons";

/** Faces shown for one group; the rest are counted. */
const FACES = 3;

type Props = {
  groups: readonly ArchivedGroup[];
  onRestore: (entry: ArchivedGroup) => void;
  /** Asks first: deleting from the archive is for good. */
  onDelete: (entry: ArchivedGroup) => void;
};

/**
 * What is archived, under the rail: each group with its bots' faces, and each
 * bot put away on its own, with the day, to bring back or to delete for good.
 * Cleared sub bots sit in their own fold under that, because there can be
 * many. The count on the title is only what the user archived. Folded until
 * opened, and nothing at all when nothing is archived.
 */
export function ArchivedGroups({ groups, onRestore, onDelete }: Props) {
  const t = useT();
  const { locale } = useLocale();
  const [open, setOpen] = useState(false);
  const [subsOpen, setSubsOpen] = useState(false);
  const kept = groups.filter((g) => !g.cleared);
  const subs = groups.filter((g) => g.cleared);
  if (!groups.length) return null;
  return (
    <section className="archived-groups" aria-label={t("archived.title")}>
      <button
        type="button"
        className={"archived-head" + (open ? " is-open" : "")}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <ChevronDown className="archived-chevron" size={14} />
        <span className="archived-title">{t("archived.title")}</span>
        {kept.length > 0 ? <span className="archived-count">{kept.length}</span> : null}
      </button>
      {open ? (
        <ul className="archived-list">
          {kept.map((g) => (
            <Row key={(g.solo ? "bot:" : "") + g.id} entry={g} locale={locale} onRestore={onRestore} onDelete={onDelete} />
          ))}
          {subs.length > 0 ? (
            <li className="archived-subs">
              <button
                type="button"
                className={"archived-head archived-subhead" + (subsOpen ? " is-open" : "")}
                aria-expanded={subsOpen}
                onClick={() => setSubsOpen(!subsOpen)}
              >
                <ChevronDown className="archived-chevron" size={14} />
                <span className="archived-title">{t("archived.subs")}</span>
                <span className="archived-count">{subs.length}</span>
              </button>
              {subsOpen ? (
                <ul className="archived-sublist">
                  {subs.map((g) => (
                    <Row key={"sub:" + g.id} entry={g} locale={locale} onRestore={onRestore} onDelete={onDelete} />
                  ))}
                </ul>
              ) : null}
            </li>
          ) : null}
        </ul>
      ) : null}
    </section>
  );
}

function Row({
  entry,
  locale,
  onRestore,
  onDelete,
}: {
  entry: ArchivedGroup;
  locale: string;
  onRestore: (entry: ArchivedGroup) => void;
  onDelete: (entry: ArchivedGroup) => void;
}) {
  const t = useT();
  const dateOf = (ms: number, month: "short" | "long") =>
    new Date(ms).toLocaleDateString(locale, { month, day: "numeric" });
  return (
    <li className="archived-row">
      <div className="archived-info">
        <span className="archived-name" title={entry.name}>
          {entry.name}
        </span>
        <span className="archived-meta">
          <span className="archived-faces">
            {entry.bots.slice(0, FACES).map((b) => (
              <Avatar
                key={b.id}
                as="span"
                noTrack
                className="archived-face"
                id={b.id}
                name={b.name}
                src={b.avatar}
                shape={b.avatar_shape}
                color={b.avatar_color}
                title={b.name}
              />
            ))}
            {entry.bots.length > FACES ? (
              <span className="archived-more">+{entry.bots.length - FACES}</span>
            ) : null}
          </span>
          {entry.cleared ? (
            <>
              {entry.maker ? <span className="archived-from">{t("archived.madeBy", { name: entry.maker })}</span> : null}
              {entry.purge_at != null ? (
                <span>{t("archived.purgeOn", { date: dateOf(entry.purge_at, "long") })}</span>
              ) : null}
            </>
          ) : (
            <>
              {entry.solo ? (
                entry.from ? <span className="archived-from">{entry.from}</span> : null
              ) : (
                <span>{t("archived.bots", { n: String(entry.bots.length) })}</span>
              )}
              <span>{t("archived.on", { date: dateOf(entry.archived_at, "short") })}</span>
            </>
          )}
        </span>
      </div>
      <div className="archived-acts">
        <button type="button" className="ghost sm" onClick={() => onRestore(entry)}>
          {t("archived.restore")}
        </button>
        <button type="button" className="ghost sm danger-text" onClick={() => onDelete(entry)}>
          {t("archived.delete")}
        </button>
      </div>
    </li>
  );
}
