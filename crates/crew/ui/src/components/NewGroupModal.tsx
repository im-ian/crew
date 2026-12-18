import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { NewLeadInput } from "../api";
import { folderName } from "../groups";
import type { TFn } from "../i18n";
import { LoaderCircle } from "../icons";
import { type LeadDraft, blankLead, leadName, leadReady, newLeadInput } from "../leadBot";
import { useT } from "../LocaleContext";
import { useMobile } from "../mobile";
import { SettingRow, SettingSwitch } from "./Field";
import { FolderPick } from "./FolderPick";
import { HelpTip } from "./HelpTip";
import { LeadBotForm } from "./LeadBotForm";
import { Modal } from "./Modal";

export type NewGroup = {
  name: string;
  path: string;
  memory: string;
  worktree: boolean;
  /** The bot made with the group to lead it. */
  lead: NewLeadInput;
};

type Props = {
  open: boolean;
  onClose: () => void;
  onPickFolder: () => Promise<string | null>;
  /**
   * Makes the group and its lead together. Resolves to why it could not, or
   * null once it is made; the caller closes the dialog then.
   */
  onCreate: (group: NewGroup) => Promise<string | null>;
};

/**
 * A new group with its lead bot: on the left the group (name, folder,
 * worktrees, notes), on the right the lead as the New bot form makes a bot
 * (face, name, AI). Its name follows the group's until the user types one.
 * A phone shows the lead first, in one column.
 */
export function NewGroupModal({ open, onClose, onPickFolder, onCreate }: Props) {
  const t = useT();
  const mobile = useMobile();
  const [name, setName] = useState("");
  const [path, setPath] = useState("");
  const [memory, setMemory] = useState("");
  const [worktree, setWorktree] = useState(true);
  const [lead, setLead] = useState<LeadDraft>(blankLead);
  const [leadError, setLeadError] = useState<{ field: "name" | "cmd"; message: string } | null>(null);
  const [making, setMaking] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const leadRef = useRef<HTMLInputElement>(null);
  const nameEdited = useRef(false);

  useEffect(() => {
    if (!open) return;
    setMaking(false);
    setFailure(null);
    setName("");
    setPath("");
    setMemory("");
    setWorktree(true);
    setLead(blankLead());
    setLeadError(null);
    nameEdited.current = false;
    const timer = window.setTimeout(() => nameRef.current?.focus(), 0);
    return () => window.clearTimeout(timer);
  }, [open]);

  async function submit() {
    if (making) return;
    const group = name.trim();
    if (!group) {
      nameRef.current?.focus();
      return;
    }
    const botName = leadName(lead, group, t).trim();
    if (!leadReady(lead, botName)) {
      setLeadError(
        botName ? { field: "cmd", message: t("lead.cmdRequired") } : { field: "name", message: t("lead.nameRequired") },
      );
      if (!botName) leadRef.current?.focus();
      return;
    }
    setLeadError(null);
    setFailure(null);
    setMaking(true);
    try {
      const why = await onCreate({ name: group, path: path.trim(), memory, worktree, lead: newLeadInput(lead, botName) });
      if (why) setFailure(why);
    } catch (err) {
      setFailure(err instanceof Error ? err.message : String(err));
    } finally {
      setMaking(false);
    }
  }

  const enter = (e: KeyboardEvent) => {
    if (e.key === "Enter" && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void submit();
    }
  };

  // A phone shows the lead first, in one column, and reads it first too.
  const leadBox = (
    <section className="set-group ng-lead">
      <div className="set-group-title ng-lead-title">
        <h5>{t("lead.section")}</h5>
        <HelpTip label={t("lead.help")} active={open}>
          {t("lead.helpText")}
        </HelpTip>
      </div>
      <div className="set-box ng-form lead-form">
        <LeadBotForm
          draft={lead}
          onDraft={(change) => {
            setLead(change);
            setLeadError(null);
          }}
          groupName={name}
          active={open}
          idBase="new-group-lead"
          nameRef={leadRef}
          nameError={leadError?.field === "name" ? leadError.message : null}
          cmdError={leadError?.field === "cmd" ? leadError.message : null}
          onEnter={() => void submit()}
        />
      </div>
    </section>
  );

  return (
    <Modal open={open} title={t("newGroup.title")} onClose={onClose} className="ng-dialog">
      <fieldset className="ng-fieldset" disabled={making}>
        <div className="ng-cols">
          {mobile ? leadBox : null}
          <section className="set-group ng-group">
            <h5 className="set-group-title">{t("newGroup.groupBox")}</h5>
            <div className="set-box ng-form">
              <SettingRow label={t("field.name")} htmlFor="new-group-name" note={t("newGroup.nameHint")} className="ng-row">
                <input
                  id="new-group-name"
                  ref={nameRef}
                  className="textin"
                  placeholder={t("newGroup.namePh")}
                  autoComplete="off"
                  value={name}
                  onChange={(e) => {
                    nameEdited.current = true;
                    setName(e.target.value);
                  }}
                  onKeyDown={enter}
                />
              </SettingRow>
              <SettingRow label={t("newGroup.folder")} htmlFor="new-group-path" note={t("group.folderHint")} className="ng-row">
                <FolderPick
                  id="new-group-path"
                  path={path}
                  onPick={onPickFolder}
                  onChange={(picked) => {
                    setPath(picked);
                    if (picked && !nameEdited.current) setName(folderName(picked));
                  }}
                />
              </SettingRow>
              <SettingSwitch
                id="new-group-worktree"
                label={t("groupSettings.worktree")}
                note={t("newGroup.worktreeHint")}
                checked={worktree}
                title={worktree ? t("common.on") : t("common.off")}
                onChange={(e) => setWorktree(e.target.checked)}
              />
            </div>
            <div className="set-box ng-form">
              <SettingRow label={t("groupSettings.memoryLabel")} htmlFor="new-group-memory" note={t("groupSettings.memoryNote")} wide>
                <textarea
                  id="new-group-memory"
                  className="textin memory"
                  placeholder={t("groupSettings.memoryPh")}
                  value={memory}
                  onChange={(e) => setMemory(e.target.value)}
                />
              </SettingRow>
            </div>
          </section>
          {mobile ? null : leadBox}
        </div>
      </fieldset>
      <NewGroupFoot
        t={t}
        making={making}
        failure={failure}
        canCreate={!!name.trim()}
        onClose={onClose}
        onCreate={() => void submit()}
      />
    </Modal>
  );
}

/** "…: {error}. …" reads once whether or not the error ends a sentence. */
function bare(error: string): string {
  return error.trim().replace(/[.。]+$/, "");
}

/**
 * The dialog's foot: the create button, spinning while the group and its
 * lead are made, and why they could not be. Nothing is left behind by a
 * failure (the daemon makes both or neither), so the button stays.
 */
export function NewGroupFoot({
  t,
  making,
  failure,
  canCreate,
  onClose,
  onCreate,
}: {
  t: TFn;
  making: boolean;
  failure: string | null;
  canCreate: boolean;
  onClose: () => void;
  onCreate: () => void;
}) {
  return (
    <>
      {failure ? (
        <p className="ng-error" role="alert">
          {t("newGroup.failReserve", { error: bare(failure) })}
        </p>
      ) : null}
      <div className="actions spread">
        <button type="button" className="ghost" disabled={making} onClick={onClose}>
          {t("common.cancel")}
        </button>
        <button
          type="button"
          className="primary ng-create"
          disabled={!canCreate || making}
          aria-busy={making}
          onClick={onCreate}
        >
          {making ? (
            <>
              <LoaderCircle className="spin" size={14} />
              {t("newGroup.makingGroup")}
            </>
          ) : (
            t("newGroup.create")
          )}
        </button>
      </div>
    </>
  );
}
