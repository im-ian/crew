import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { api, errMsg } from "../api";
import { byteSize } from "../askImages";
import type { MessageKey } from "../i18n";
import { CircleHelp, Ellipsis, Folder, ImageIcon, Lock, Paperclip, Trash2 } from "../icons";
import { useT } from "../LocaleContext";
import type { StorageCard, StorageCardId, StorageReport } from "../types";
import { uploadsCleared } from "../uploadGone";
import { usePopover } from "../usePopover";
import { Modal } from "./Modal";

/** How old a file must be to be cleared, in days; null is any age. */
const AGES: readonly { days: number | null; label: MessageKey }[] = [
  { days: null, label: "settings.files.age.all" },
  { days: 30, label: "settings.files.age.30" },
  { days: 90, label: "settings.files.age.90" },
];

const CARDS: Record<StorageCardId, { title: MessageKey; what: MessageKey; icon: ReactNode }> = {
  images: { title: "settings.files.images", what: "settings.files.images.what", icon: <ImageIcon size={16} /> },
  cards: { title: "settings.files.cards", what: "settings.files.cards.what", icon: <CircleHelp size={16} /> },
  attached: { title: "settings.files.attached", what: "settings.files.attached.what", icon: <Paperclip size={16} /> },
  other: { title: "settings.files.other", what: "settings.files.other.what", icon: <Folder size={16} /> },
};

/** Settings › Storage: the files Crew keeps, in four cards, and clearing them. */
export function StorageSettings({ active }: { active: boolean }) {
  const t = useT();
  const [days, setDays] = useState<number | null>(null);
  const [report, setReport] = useState<StorageReport | null>(null);
  const [asking, setAsking] = useState<StorageCard | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [error, setError] = useState("");
  // A late answer for another age range is dropped.
  const latest = useRef(0);

  async function load(purge: boolean, card: StorageCardId | null, used: boolean, age: number | null) {
    const turn = ++latest.current;
    setError("");
    setNote("");
    if (purge) setBusy(true);
    try {
      const next = await api.storageFiles(purge, card, used, age);
      if (purge) uploadsCleared();
      if (turn !== latest.current) return;
      setReport(next);
      if (purge) {
        setNote(
          next.unread_records
            ? t("settings.files.unread", { count: next.unread_records })
            : t("settings.files.done", { files: next.removed_files, size: byteSize(next.removed_bytes) }),
        );
      }
    } catch (err) {
      if (turn === latest.current) setError(errMsg(err));
    } finally {
      if (purge) setBusy(false);
    }
  }

  useEffect(() => {
    if (active) void load(false, null, false, days);
    else setAsking(null);
  }, [active, days]);

  const cards = report?.cards ?? [];
  const sum = (pick: (card: StorageCard) => number) => cards.reduce((total, card) => total + pick(card), 0);
  const bytes = sum((c) => c.bytes);
  const unused = sum((c) => c.unused_files);

  return (
    <div className="storage">
      <div className="storage-total">
        <b>{report ? byteSize(bytes) : "…"}</b>
        {report ? <span>{t("settings.files.total", { files: sum((c) => c.files) })}</span> : null}
      </div>
      <button
        type="button"
        className="vault-new-btn storage-all"
        disabled={busy || !unused}
        onClick={() => void load(true, null, false, days)}
      >
        <Trash2 size={14} />
        {unused ? t("settings.files.deleteAll", { files: unused }) : t("settings.files.deleteAllNone")}
      </button>
      <div className="storage-bar" aria-hidden="true">
        {cards.map((card) =>
          card.bytes ? <i key={card.id} data-card={card.id} style={{ flexGrow: card.bytes }} /> : null,
        )}
      </div>
      <div className="pill-tabs storage-age" role="tablist">
        {AGES.map((age) => (
          <button
            key={age.label}
            type="button"
            role="tab"
            aria-selected={days === age.days}
            className={days === age.days ? "on" : ""}
            disabled={busy}
            onClick={() => setDays(age.days)}
          >
            {t(age.label)}
          </button>
        ))}
      </div>
      <ul className="storage-cards">
        {cards.map((card) => (
          <CardTile
            key={card.id}
            card={card}
            active={active}
            busy={busy}
            onDelete={() => void load(true, card.id, false, days)}
            onDeleteUsed={() => setAsking(card)}
          />
        ))}
      </ul>
      <div className="storage-foot-notes">
        <p className="apply-note">{t("settings.files.keep")}</p>
        {note ? <p className="apply-note" role="status">{note}</p> : null}
        {error ? <p className="field-hint mobile-error" role="alert">{error}</p> : null}
      </div>
      <UsedConfirm
        card={asking}
        onCancel={() => setAsking(null)}
        onConfirm={(card) => {
          setAsking(null);
          void load(true, card.id, true, days);
        }}
      />
    </div>
  );
}

function CardTile({
  card,
  active,
  busy,
  onDelete,
  onDeleteUsed,
}: {
  card: StorageCard;
  active: boolean;
  busy: boolean;
  onDelete: () => void;
  onDeleteUsed: () => void;
}) {
  const t = useT();
  const menu = usePopover(active);
  const look = CARDS[card.id];
  const title = t(look.title);
  return (
    <li className="storage-card" data-card={card.id}>
      <div className="storage-card-top">
        <span className="storage-tile">{look.icon}</span>
        <div className="storage-name">
          <b>{title}</b>
          <span>{t(look.what)}</span>
        </div>
        <div className="storage-more" ref={menu.rootRef}>
          <button
            type="button"
            className={"archive-act" + (menu.open ? " is-open" : "")}
            aria-label={t("settings.files.more", { card: title })}
            aria-haspopup="menu"
            aria-expanded={menu.open}
            onClick={() => menu.setOpen((open) => !open)}
          >
            <Ellipsis size={18} />
          </button>
          {menu.open ? (
            <div className="vault-menu" role="menu">
              <button
                type="button"
                role="menuitem"
                className="storage-danger"
                disabled={busy || !card.used_files}
                onClick={() => {
                  menu.setOpen(false);
                  onDeleteUsed();
                }}
              >
                {t("settings.files.deleteUsed")}
              </button>
            </div>
          ) : null}
        </div>
      </div>
      <div className="storage-size">
        <b>{byteSize(card.bytes)}</b>
        <span>{t("settings.files.count", { files: card.files })}</span>
        {card.kept_files ? (
          <span className="storage-kept">
            <Lock size={12} />
            {t("settings.files.kept", { files: card.kept_files })}
          </span>
        ) : null}
      </div>
      <div className="storage-unused">
        {card.unused_files ? (
          <>
            <span>
              {t("settings.files.unused")}{" "}
              <b>{t("settings.files.amount", { files: card.unused_files, size: byteSize(card.unused_bytes) })}</b>
            </span>
            <button type="button" className="ghost sm storage-delete" disabled={busy} onClick={onDelete}>
              {t("settings.files.delete")}
            </button>
          </>
        ) : (
          <span className="storage-none">{t("settings.files.none")}</span>
        )}
      </div>
    </li>
  );
}

/** Asked before files a chat still shows are deleted. */
function UsedConfirm({
  card,
  onCancel,
  onConfirm,
}: {
  card: StorageCard | null;
  onCancel: () => void;
  onConfirm: (card: StorageCard) => void;
}) {
  const t = useT();
  const { open, setOpen, rootRef } = usePopover(!!card);
  // Escape closes this question, not the settings behind it.
  const wasOpen = useRef(false);
  useEffect(() => setOpen(!!card), [card, setOpen]);
  useEffect(() => {
    if (wasOpen.current && !open && card) onCancel();
    wasOpen.current = open;
  }, [open]);
  if (!card) return null;
  const files = card.unused_files + card.used_files;
  const size = byteSize(card.unused_bytes + card.used_bytes);
  return createPortal(
    <div ref={rootRef}>
      <Modal
        open
        className="storage-confirm"
        title={t("settings.files.confirm.title")}
        onClose={onCancel}
        closeButton={false}
      >
        <p>
          {t("settings.files.confirm.lead", { card: t(CARDS[card.id].title) })}
          <b>{t("settings.files.confirm.what", { files, size })}</b>
          {t("settings.files.confirm.rest", { used: card.used_files })}
        </p>
        <p className="apply-note">
          {[
            card.kept_files ? t("settings.files.kept", { files: card.kept_files }) : "",
            card.recent_files ? t("settings.files.confirm.recent", { files: card.recent_files }) : "",
            card.locked_files ? t("settings.files.confirm.locked", { files: card.locked_files }) : "",
            t("settings.files.confirm.noUndo"),
          ]
            .filter(Boolean)
            .join(" ")}
        </p>
        <div className="actions spread">
          <button type="button" className="ghost" onClick={onCancel}>
            {t("common.cancel")}
          </button>
          <button type="button" className="danger" onClick={() => onConfirm(card)}>
            {t("settings.files.confirm.ok", { files })}
          </button>
        </div>
      </Modal>
    </div>,
    document.body,
  );
}
