import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useLocale } from "../LocaleContext";
import { koTopic } from "../koParticle";
import type { ConfirmKind } from "../types";
import { Modal } from "./Modal";

type Props = {
  open: boolean;
  kind: ConfirmKind;
  onCancel: () => void;
  onConfirm: (dropRoutines: boolean) => void;
  /** Routers the bot being removed stands in for. */
  represents?: string[];
  /** The router being left, and my name on it. */
  leaving?: { alias: string; name: string } | null;
  /** The group being put away, and what goes with it. */
  archiving?: { name: string; bots: number; routines: number; working: number } | null;
  /** The archived group or bot being deleted for good. */
  deleting?: { name: string; bots: number } | null;
  /**
   * The bot being put away: its routines, whether it is at work, the group it
   * leads and the sub bots that are its own.
   */
  archivingBot?: { name: string; routines: number; working: boolean; leads: string | null; subs: number } | null;
  /** A group's lead being moved out of it, and the group it leads. */
  movingLead?: { bot: string; from: string } | null;
  /**
   * The bot being removed is a sub bot: whether its maker keeps its chat
   * (`archive_on_remove`), or null while that is not known.
   */
  removingSub?: { kept: boolean | null } | null;
  /** A shorter chat retention: the new time and what it deletes now. */
  retention?: { period: string; rows: number; chats: number } | null;
  /** The secret values about to be masked: how many secrets, in how many places. */
  masking?: { secrets: string; places: string } | null;
  /** The skill, template, rule, login or secret the question is about. */
  item?: string;
  /**
   * Callers still pass this when the question is asked from inside a window.
   * Every confirm is portaled above that window now, so the flag no longer
   * changes where it is drawn.
   */
  over?: boolean;
};

export function ConfirmDialog({
  open,
  kind,
  onCancel,
  onConfirm,
  represents = [],
  leaving = null,
  archiving = null,
  deleting = null,
  archivingBot = null,
  movingLead = null,
  removingSub = null,
  retention = null,
  masking = null,
  item = "",
}: Props) {
  const { locale, t } = useLocale();
  const [drop, setDrop] = useState(false);

  useEffect(() => {
    if (open) setDrop(false);
  }, [open]);

  const cancelRef = useRef<HTMLButtonElement>(null);
  const cancel = useRef(onCancel);
  cancel.current = onCancel;
  useEffect(() => {
    if (!open) return;
    cancelRef.current?.focus();
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      cancel.current();
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [open]);

  let title = t("confirm.reset.title");
  let body: ReactNode = t("confirm.reset.body");
  let ok = t("confirm.reset.ok");
  let okClass = "primary";
  let showToggle = true;
  let back = t("common.cancel");
  /** A short second line under the body. */
  let note = "";

  if (kind === "remove" && removingSub) {
    // Its chat goes or stays as its maker set, as the daemon removes it.
    title = t("confirm.removeSub.title");
    body =
      removingSub.kept === null
        ? t("confirm.removeSub.body")
        : removingSub.kept
          ? t("confirm.removeSub.bodyKept")
          : t("confirm.removeSub.bodyGone");
    if (represents.length) note = t("confirm.removeSub.rep", { alias: represents.join(", ") });
    ok = t("common.delete");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "remove") {
    title = t("confirm.remove.title");
    body = represents.length
      ? t("confirm.remove.bodyRep", { alias: represents.join(", ") })
      : t("confirm.remove.body");
    ok = t("common.delete");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "leave-remote") {
    title = t("confirm.leaveRemote.title", { alias: leaving?.alias ?? "" });
    body = t("confirm.leaveRemote.body", { name: leaving?.name ?? "" });
    ok = t("confirm.leaveRemote.ok");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "archive-group") {
    title = t("confirm.archiveGroup.title");
    body = t("confirm.archiveGroup.body", {
      name: archiving?.name ?? "",
      bots: String(archiving?.bots ?? 0),
      routines: String(archiving?.routines ?? 0),
    });
    ok = t("confirm.archiveGroup.ok");
    showToggle = false;
  } else if (kind === "delete-archived") {
    title = t("confirm.deleteArchived.title");
    body = t("confirm.deleteArchived.body", {
      name: deleting?.name ?? "",
      bots: String(deleting?.bots ?? 0),
    });
    ok = t("confirm.deleteArchived.ok");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "archive-bot") {
    title = t("confirm.archiveBot.title");
    body = [
      t("confirm.archiveBot.body", { name: archivingBot?.name ?? "" }),
      archivingBot?.routines ? t("confirm.archiveBot.routines", { n: String(archivingBot.routines) }) : "",
    ]
      .filter(Boolean)
      .join(" ");
    note = [
      archivingBot?.leads ? t("confirm.archiveBot.lead", { group: archivingBot.leads }) : "",
      archivingBot?.subs ? t("confirm.archiveBot.subs", { n: String(archivingBot.subs) }) : "",
    ]
      .filter(Boolean)
      .join(" ");
    ok = t("confirm.archiveBot.ok");
    showToggle = false;
  } else if (kind === "delete-archived-bot") {
    title = t("confirm.deleteArchivedBot.title");
    body = t("confirm.deleteArchivedBot.body", { name: deleting?.name ?? "" });
    ok = t("confirm.deleteArchived.ok");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "move-lead") {
    const bot = movingLead?.bot ?? "";
    const group = movingLead?.from ?? "";
    title = t("confirm.moveLead.title");
    // Korean puts the name's own 은/는 on it: "설계자는", "디자인팀은".
    body = t("confirm.moveLead.body", { bot: locale === "ko" ? koTopic(bot) : bot, group });
    note = t("confirm.moveLead.note", { group });
    ok = t("confirm.moveLead.ok");
    showToggle = false;
  } else if (kind === "delete-skill") {
    title = t("confirm.deleteSkill.title");
    body = t("confirm.deleteSkill.body", { name: item });
    ok = t("common.delete");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "delete-template" || kind === "delete-lesson") {
    const template = kind === "delete-template";
    title = t(template ? "confirm.deleteTemplate.title" : "confirm.deleteLesson.title");
    body = t(template ? "confirm.deleteTemplate.body" : "confirm.deleteLesson.body", { name: item });
    ok = t("common.delete");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "discard-edits") {
    title = t("confirm.discardEdits.title");
    body = t("confirm.discardEdits.body");
    ok = t("confirm.discardEdits.ok");
    back = t("confirm.discardEdits.keep");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "overwrite-skill") {
    title = t("confirm.overwriteSkill.title");
    body = t("confirm.overwriteSkill.body", { name: item });
    ok = t("confirm.overwriteSkill.ok");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "delete-account" || kind === "delete-secret") {
    const account = kind === "delete-account";
    title = t(account ? "confirm.deleteAccount.title" : "confirm.deleteSecret.title");
    body = t(account ? "confirm.deleteAccount.body" : "confirm.deleteSecret.body", { name: item });
    ok = t("common.delete");
    okClass = "danger";
    showToggle = false;
  } else if (kind === "mask-secrets") {
    title = t("confirm.mask.title");
    const { secrets = "", places = "" } = masking ?? {};
    // The two counts stand out in the sentence, wherever a language puts them.
    body = t("confirm.mask.body", { secrets, places })
      .split(new RegExp(`(${secrets}|${places})`))
      .map((part, i) => (i % 2 ? <b key={i}>{part}</b> : part));
    note = t("confirm.mask.note");
    ok = t("scan.mask.button", { places });
    okClass = "danger";
    showToggle = false;
  } else if (kind === "shorten-retention") {
    const period = retention?.period ?? "";
    const rows = retention?.rows ?? 0;
    title = t("confirm.retention.title");
    body = rows
      ? t("confirm.retention.body", { period, rows: rows.toLocaleString(locale), chats: String(retention?.chats ?? 0) })
      : t("confirm.retention.none", { period });
    ok = t(rows ? "confirm.retention.ok" : "confirm.retention.okNone");
    if (rows) okClass = "danger";
    showToggle = false;
  } else if (kind === "remove-group") {
    title = t("confirm.removeGroup.title");
    body = t("confirm.removeGroup.body");
    ok = t("common.delete");
    okClass = "danger";
    showToggle = false;
  }

  const dialog = (
    <Modal
      open={open}
      title={title}
      onClose={onCancel}
      closeButton={false}
      className={kind === "mask-secrets" ? "storage-confirm" : undefined}
    >
      <p>{body}</p>
      {note ? <p className={kind === "mask-secrets" ? "apply-note" : "confirm-note"}>{note}</p> : null}
      {kind === "archive-group" && archiving && archiving.working > 0 ? (
        <p role="alert" className="confirm-working">
          {t("confirm.archiveGroup.working", { n: String(archiving.working) })}
        </p>
      ) : null}
      {kind === "archive-bot" && archivingBot?.working ? (
        <p role="alert" className="confirm-working">
          {t("confirm.archiveBot.working")}
        </p>
      ) : null}
      {showToggle ? (
        <label className="toggle">
          <input
            type="checkbox"
            checked={drop}
            onChange={(e) => setDrop(e.target.checked)}
          />
          {t("confirm.reset.dropRoutines")}
        </label>
      ) : null}
      <div className="actions spread">
        <button ref={cancelRef} type="button" className="ghost" onClick={onCancel}>
          {back}
        </button>
        <button type="button" className={okClass} onClick={() => onConfirm(drop)}>
          {ok}
        </button>
      </div>
    </Modal>
  );
  // On the body, above every sheet and window. A sheet's transform (the phone
  // root) and its stacking would otherwise hold the question under the scrim.
  if (!open || typeof document === "undefined") return null;
  return createPortal(<div className="confirm-over">{dialog}</div>, document.body);
}
