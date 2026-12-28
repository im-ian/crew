import { useMemo } from "react";
import { BotLabelProvider, useLabelGroups } from "../BotLabelContext";
import { listStamp } from "../clock";
import { Layers, Star, Users } from "../icons";
import { CloseButton } from "./CloseButton";
import { useLocale, useT } from "../LocaleContext";
import { mentionRuns } from "../mentions";
import { useGoneNames, withGoneNames } from "../goneNames";
import { asleepOf, coveredOf } from "../rest";
import { alsoWaiting, askingAmong, briefStatus, restingOn, waitingUserPhrase, type StatusTone } from "../statusView";
import { nestSubs, type Nest } from "../subBots";
import type { AgentInfo, Group } from "../types";
import { watchCount } from "../watchView";
import { Avatar } from "./Avatar";
import { ClearLine } from "./ClearLine";
import { StatusMark } from "./StatusMark";
import { MentionRunsView } from "./MentionChip";
import { SidePane } from "./SidePane";

/**
 * The states a row says with its dot alone, as the header does: the colour
 * says it, and the word stays for the pointer. Asleep and waiting keep their
 * words, which say why or on whom.
 */
const LIST_DOTS: ReadonlySet<StatusTone> = new Set(["working", "blocked", "exited", "idle", "watching"]);

/**
 * The bots of the group the open chat leads, beside the chat: each with its
 * face, what it is doing, and its last line. A row opens that bot's chat.
 */
export function LeadGroupPane({
  group,
  bots,
  agents,
  leadId,
  onPick,
  onClose,
}: {
  group: Group;
  /** The group's bots in sidebar order (`groupBots`). */
  bots: AgentInfo[];
  /** Every bot, so a mention in a preview reads as a name. */
  agents: AgentInfo[];
  leadId: string;
  onPick: (id: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  return (
    <SidePane labelledBy="lead-pane-title" focusKey={group.id} className="lead-pane">
      <div className="titlebar-align" data-tauri-drag-region />
      <header className="peek-head file-head" data-tauri-drag-region="deep">
        <Users className="file-head-icon" size={16} />
        <div className="file-head-text">
          <h2 id="lead-pane-title" className="file-name">
            {t("leadPane.title", { group: group.name })}
          </h2>
          <p className="file-dir">{t("leadPane.count", { count: bots.length })}</p>
        </div>
        <CloseButton label={t("leadPane.close")} onClick={onClose} />
      </header>
      <div className="lead-pane-body">
        {bots.length ? (
          // Sub bots sit under the bot that made it, as in the sidebar.
          nestSubs(bots.map((bot) => ({ id: bot.id, agent: bot })), leadId).map(({ item, nest }) => (
            <GroupBotRow
              key={item.id}
              bot={item.agent}
              agents={agents}
              lead={item.id === leadId}
              nest={nest}
              onPick={() => onPick(item.id)}
            />
          ))
        ) : (
          <p className="file-state">{t("leadPane.empty")}</p>
        )}
      </div>
    </SidePane>
  );
}

function GroupBotRow({
  bot,
  agents,
  lead,
  nest,
  onPick,
}: {
  bot: AgentInfo;
  agents: AgentInfo[];
  /** The open chat: it leads the group, so it carries the star. */
  lead: boolean;
  /** A sub bot under the bot that made it; `last` ends the tree line. */
  nest?: Nest;
  onPick: () => void;
}) {
  const t = useT();
  const { locale } = useLocale();
  const labelGroups = useLabelGroups();
  const gone = useGoneNames();
  const named = useMemo(() => withGoneNames(agents, gone), [agents, gone]);
  const name = bot.name || bot.id;
  const brief = briefStatus(bot, t);
  // Waiting on the user says on whom; another state that also waits on bots
  // keeps "기다리는 중 n" in words beside its dot.
  const status =
    brief.tone === "waiting"
      ? { ...brief, text: waitingUserPhrase(askingAmong(restingOn(bot), agents), t) ?? brief.text }
      : brief;
  const also = alsoWaiting(bot, t);
  const asleep = !!asleepOf(bot);
  const watches = watchCount(bot);
  // A sub bot made the lead drops the chip; Crew makes it a plain bot as it
  // leads, so the rest goes with the next list.
  const clears = !bot.remote && !!bot.sub;
  const sub = clears && !lead;
  const maker = sub ? agents.find((a) => a.id === bot.sub?.made_by) : undefined;
  const subTitle = sub ? t("sidebar.subOf", { name: maker?.name || bot.sub?.made_by || "" }) : "";
  const ts = bot.last_ts || 0;
  const stamp = listStamp(ts, locale);
  const runs = useMemo(
    () => mentionRuns(bot.preview || "", named, labelGroups),
    [bot.preview, named, labelGroups],
  );
  const task = (bot.task || "").trim();
  return (
    <button
      type="button"
      className={
        "rail-row lead-row" +
        (lead ? " active" : "") +
        (asleep ? " is-asleep" : "") +
        (nest ? " sub-nested" + (nest === "last" ? " sub-last" : "") : "")
      }
      aria-current={lead ? "page" : undefined}
      onClick={onPick}
    >
      <Avatar
        id={bot.id}
        name={name}
        src={bot.avatar}
        shape={bot.avatar_shape}
        color={bot.avatar_color}
        badge={bot.status}
        status={bot.status}
        asleep={asleep}
        waiting={restingOn(bot).length > 0}
      />
      <div className="rail-row-text">
        <div className="agent-name">
          <span className="agent-name-label">
            {lead ? (
              <span className="lead-mark" title={t("sidebar.groupLead")}>
                <Star size={14} />
              </span>
            ) : null}
            <span className="agent-name-text">{name}</span>
            {sub ? (
              <span className="sub-chip" title={subTitle}>
                {t("sidebar.subChip")}
              </span>
            ) : null}
            {watches ? (
              <span className="watch-count" title={t("sidebar.watchCount", { count: watches })}>
                <Layers size={11} strokeWidth={2.4} />
                {watches}
              </span>
            ) : null}
          </span>
          {stamp ? (
            <time className="rail-stamp" dateTime={new Date(ts).toISOString()}>
              {stamp}
            </time>
          ) : null}
        </div>
        {task ? (
          <div className="lead-task" title={task}>
            {task}
          </div>
        ) : clears && !asleep && bot.status === "idle" && bot.clears_at ? (
          // A resting sub bot says when Crew clears it away, as in the sidebar.
          <ClearLine at={bot.clears_at} />
        ) : (
          <div className="lead-row-line">
            <StatusMark status={status} covered={coveredOf(bot)} dots={LIST_DOTS} small />
            {also ? <span className="head-status is-waiting is-quiet">{also}</span> : null}
            {bot.preview ? (
              <span className="agent-preview lead-row-preview">
                {/* The preview is this bot's chat, so its group is the one left off. */}
                <BotLabelProvider viewer={bot.id}>
                  <MentionRunsView runs={runs} />
                </BotLabelProvider>
              </span>
            ) : null}
          </div>
        )}
      </div>
    </button>
  );
}
