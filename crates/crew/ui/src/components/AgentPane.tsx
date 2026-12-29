import { handleBackdropPointerDown } from "../dialogLayer";
import { useT } from "../LocaleContext";
import type { AgentInfo, ChatMessage, CliKind, Group, PaneTab, Routine } from "../types";
import { ArchivePane } from "./ArchivePane";
import { FeedbackPane } from "./FeedbackPane";
import { InfoPane } from "./InfoPane";
import { RoutinesModal } from "./RoutinesModal";
import { CloseButton } from "./CloseButton";
import { SubCleanup, leadsGroup } from "./SubCleanup";

const TABS: {
  id: PaneTab;
  labelKey: "pane.tab.info" | "pane.tab.routines" | "pane.tab.archive" | "pane.tab.feedback";
}[] = [
  { id: "info", labelKey: "pane.tab.info" },
  { id: "routines", labelKey: "pane.tab.routines" },
  { id: "archive", labelKey: "pane.tab.archive" },
  { id: "feedback", labelKey: "pane.tab.feedback" },
];

/** The sheet's tabs, in order. */
export const PANE_TABS: readonly PaneTab[] = TABS.map((tab) => tab.id);

type Props = {
  open: boolean;
  tab: PaneTab;
  agent: AgentInfo | null;
  onTab: (tab: PaneTab) => void;
  onClose: () => void;
  onReset: () => void;
  onRemove: () => void;
  onArchive: () => void;
  onSetFace: (shape?: string | null, color?: string | null) => Promise<void>;
  onSave: (fields: {
    name: string;
    model: string;
    effort: string;
    cwd: string;
  }) => Promise<void>;
  onSetCli: (cli: CliKind, cmd?: string) => Promise<boolean>;
  onToggleRoutine: (r: Routine) => Promise<void>;
  onSkipRoutine?: (r: Routine, skip: boolean) => Promise<void>;
  onDeleteRoutine: (r: Routine) => Promise<void>;
  onRunRoutine: (r: Routine) => Promise<void>;
  agents: readonly AgentInfo[];
  groups: readonly Group[];
  /** The open chat's lines, when that chat is this bot's. */
  messages: readonly ChatMessage[] | null;
  /** Shows the line an archived link or file came from, in its bot's chat. */
  onJump: (agent: string, msgId: string) => void;
};

export function AgentPane({
  open,
  tab,
  agent,
  onTab,
  onClose,
  onReset,
  onRemove,
  onArchive,
  onSetFace,
  onSave,
  onSetCli,
  onToggleRoutine,
  onSkipRoutine,
  onDeleteRoutine,
  onRunRoutine,
  agents,
  groups,
  messages,
  onJump,
}: Props) {
  const t = useT();
  return (
    <div
      className={"overlay" + (open ? " open" : "")}
      onPointerDown={(e) => handleBackdropPointerDown(e, onClose)}
    >
      <div className="sheet agent-sheet">
        <div className="sheet-head">
          <h3>{agent?.name || agent?.id || t("common.bot")}</h3>
          <CloseButton label={t("common.close")} onClick={onClose} />
        </div>
        <div className="pane-tabs" role="tablist">
          {TABS.map((tabDef) => (
            <button
              key={tabDef.id}
              type="button"
              role="tab"
              aria-selected={tab === tabDef.id}
              className={tab === tabDef.id ? "on" : ""}
              onClick={() => onTab(tabDef.id)}
            >
              {t(tabDef.labelKey)}
            </button>
          ))}
        </div>
        <div className="sheet-body">
          <div hidden={tab !== "info"}>
            <InfoPane
              open={open}
              agent={agent}
              onReset={onReset}
              onRemove={onRemove}
              onArchive={onArchive}
              onSetFace={onSetFace}
              onSave={onSave}
              onSetCli={onSetCli}
            />
            <SubCleanup open={open && tab === "info"} agent={agent} leads={leadsGroup(groups, agent?.id)} />
          </div>
          <div hidden={tab !== "routines"}>
            <RoutinesModal
              open={open}
              agent={agent}
              onToggle={onToggleRoutine}
              onSkip={onSkipRoutine}
              onDelete={onDeleteRoutine}
              onRun={onRunRoutine}
            />
          </div>
          <div hidden={tab !== "archive"}>
            <ArchivePane
              open={open && tab === "archive"}
              agent={agent}
              agents={agents}
              groups={groups}
              messages={messages}
              onJump={onJump}
            />
          </div>
          <div hidden={tab !== "feedback"}>
            <FeedbackPane open={open && tab === "feedback"} agent={agent} onJump={onJump} />
          </div>
        </div>
      </div>
    </div>
  );
}
