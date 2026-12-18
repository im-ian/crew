import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { useLocale } from "../LocaleContext";
import { cliFromCmd, cliLabel, headerChip, headerModelLine, pinnedDefault } from "../options";
import { isOnline, remoteLabel } from "../remote";
import type { AgentInfo, CliKind, Group } from "../types";
import { WhoButton } from "./WhoButton";
import { ArrowRight, Info, Menu, Users, X } from "../icons";
import { AiLogo } from "../aiLogo";
import { coveredLine, coveredOf } from "../rest";
import { statusView, waitingFailed, waitingList } from "../statusView";
import { WaitStatus } from "./WaitingOn";
import type { StatusTone } from "../statusView";

/** The header states that are one word, shown as their colored dot alone. */
const DOT_ONLY: ReadonlySet<StatusTone> = new Set(["working", "blocked", "exited"]);

type Props = {
  currentAgent: AgentInfo | null;
  /** Every bot, to name the ones this bot waits on. */
  agents?: readonly AgentInfo[];
  groups: readonly Group[];
  onOpenInfo: () => void;
  /** Set when this bot leads its sidebar group: opens the group's bots beside the chat. */
  onOpenGroup?: () => void;
  /** That panel is open now. */
  groupOpen?: boolean;
  onRenameAgent: (id: string, name: string) => void;
  /** Opens another bot's chat: a chip of a bot this one waits on. */
  onSelectAgent?: (id: string) => void;
  /** Set on a split half: closes it, and the other half takes the room. */
  onClose?: () => void;
  /** Set on a phone, where the rail is a drawer: opens it. */
  onOpenRail?: () => void;
};

export function ChatHeader({
  currentAgent,
  agents = [],
  groups,
  onOpenInfo,
  onOpenGroup,
  groupOpen = false,
  onRenameAgent,
  onSelectAgent,
  onClose,
  onOpenRail,
}: Props) {
  const { t } = useLocale();
  const cli = currentAgent ? cliFromCmd(currentAgent.cmd, currentAgent.headless) : null;
  const savedModel = currentAgent?.model?.trim() || "";
  // Keyed by CLI so a slow list cannot paint the previous bot's default.
  // Null is a real answer (installed, no default id). A missing key is not.
  const [defaults, setDefaults] = useState<Partial<Record<CliKind, string | null>>>({});
  const defaultsRef = useRef(defaults);
  defaultsRef.current = defaults;
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!cli || savedModel || cli in defaultsRef.current) return;
    let cancelled = false;
    api
      .listModels(cli)
      .then((list) => {
        if (cancelled) return;
        const pinned = pinnedDefault(list);
        if (pinned === undefined) return;
        setDefaults((prev) => (cli in prev ? prev : { ...prev, [cli]: pinned }));
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [cli, savedModel, attempt]);

  useEffect(() => {
    const retry = () => setAttempt((n) => n + 1);
    window.addEventListener("focus", retry);
    return () => window.removeEventListener("focus", retry);
  }, []);

  // A teammate's bot runs on their PC: its AI is theirs to know, and what
  // this window can say is whether that PC is on the router.
  const remote = !!currentAgent?.remote;
  const line = !currentAgent
    ? null
    : remote
      ? isOnline(currentAgent)
        ? t("header.remoteOnline")
        : t("header.remoteOffline")
      : headerModelLine(currentAgent, groups, cli ? defaults[cli] : null, t);
  const status = statusView(currentAgent, Date.now(), t);
  const covered = coveredOf(currentAgent);
  // A bot of this PC: its AI, model and effort in one chip. Its group is in
  // the sidebar, so it is only in the words under the pointer.
  const chip = currentAgent && !remote ? headerChip(currentAgent, cli ? defaults[cli] : null, t) : null;
  const working = currentAgent?.status === "working";
  // The status line names a cover only while the bot rests. The chip also
  // keeps it through a turn the other AI is running, so the edge turns
  // around the two logos.
  const chipCover = covered ?? (working && !remote ? (currentAgent?.covered ?? null) : null);
  // The chip carries these two states itself: another AI answering, and work
  // under way (its edge turns). Other states keep their own mark.
  const inChip = !!chip && (status?.tone === "working" || status?.tone === "covered");

  const identity = currentAgent ? (
    <WhoButton
      agent={currentAgent}
      who={remote ? remoteLabel(currentAgent) : currentAgent.name || currentAgent.id}
      title={t("header.botInfo")}
      onClick={remote ? undefined : onOpenInfo}
      onRename={
        currentAgent && !remote
          ? (name) => onRenameAgent(currentAgent.id, name)
          : undefined
      }
    />
  ) : (
    <span className="head-empty">{t("header.pickChat")}</span>
  );

  return (
    // `deep` moves the window from the empty header. Buttons stay clicks.
    <header data-tauri-drag-region="deep">
      {onOpenRail ? (
        <button
          type="button"
          className="head-action head-rail"
          title={t("header.openRail")}
          aria-label={t("header.openRail")}
          onClick={onOpenRail}
        >
          <Menu />
        </button>
      ) : null}
      <div className="head-identity">
        {identity}
        {chip && currentAgent ? (
          <span
            className={"head-chip" + (chipCover ? " is-covered" : "") + (working ? " is-working" : "")}
            title={chipCover ? coveredLine(chipCover, t) : (line ?? undefined)}
          >
            {chipCover ? (
              // The bot's own AI, then the one answering for it. Its model is
              // not the one running, and the cover's own model is set in the
              // AI list, so the chip names the AI that is answering.
              <>
                <span className="cover-route" role="img" aria-label={coveredLine(chipCover, t)}>
                  <AiLogo cli={chipCover.from} size={12} />
                  <ArrowRight className="cover-arrow" size={10} strokeWidth={2.4} />
                  <AiLogo cli={chipCover.to} size={12} />
                </span>
                <span className="head-chip-model" aria-hidden>
                  {cliLabel(chipCover.to as CliKind, t)}
                </span>
              </>
            ) : (
              <>
                <AiLogo cli={chip.cli} size={12} />
                <span className="head-chip-model">{chip.model}</span>
                {chip.effort ? <span className="head-chip-effort">{chip.effort}</span> : null}
              </>
            )}
            {working ? <span className="sr-only">{t("header.statusWorking")}</span> : null}
          </span>
        ) : line && remote ? (
          <span className={"head-run" + (isOnline(currentAgent) ? " is-online" : "")} title={line}>
            {line}
          </span>
        ) : null}
        {status && status.tone !== "waiting" && !inChip ? (
          status.tone === "covered" && covered ? (
            // The bot's own AI, then the one answering for it, as their logos
            // alone; the sentence under the pointer and for screen readers
            // says why, and whether it is on an API key.
            <span className="head-status is-covered" role="img" title={status.text} aria-label={status.text}>
              <span className="cover-route" aria-hidden>
                <AiLogo cli={covered.from} />
                <ArrowRight className="cover-arrow" size={12} strokeWidth={2.4} />
                <AiLogo cli={covered.to} />
              </span>
            </span>
          ) : DOT_ONLY.has(status.tone) ? (
            // A one-word state is the dot alone: its color already says it,
            // and the word stays for the pointer and for screen readers.
            <span
              className={"head-status is-" + status.tone + " is-dot"}
              role="img"
              title={status.text}
              aria-label={status.text}
            />
          ) : (
            <span
              className={"head-status is-" + status.tone}
              title={status.text}
            >
              <span className="head-status-text">{status.text}</span>
            </span>
          )
        ) : null}
        {currentAgent ? (
          // Mounted whatever the status, so the chip of the bot that answered
          // still glows and folds out once that answer has this bot at work.
          <WaitStatus
            key={currentAgent.id}
            ids={waitingList(currentAgent)}
            failed={waitingFailed(currentAgent)}
            agents={agents}
            onOpen={onSelectAgent}
          />
        ) : null}
      </div>
      {currentAgent && onOpenGroup ? (
        <button
          type="button"
          className={"head-action" + (groupOpen ? " is-on" : "")}
          title={t("header.groupBots")}
          aria-label={t("header.groupBots")}
          aria-pressed={groupOpen}
          onClick={onOpenGroup}
        >
          <Users />
        </button>
      ) : null}
      {currentAgent && !remote ? (
        <button
          type="button"
          className="head-action"
          title={t("header.botInfo")}
          aria-label={t("header.botInfo")}
          onClick={onOpenInfo}
        >
          <Info />
        </button>
      ) : null}
      {onClose ? (
        <button
          type="button"
          className="head-action"
          title={t("split.close")}
          aria-label={t("split.close")}
          onClick={onClose}
        >
          <X />
        </button>
      ) : null}
    </header>
  );
}
