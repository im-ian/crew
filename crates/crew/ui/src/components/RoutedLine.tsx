import { useLocale, useT } from "../LocaleContext";
import { Bot } from "../icons";
import { koSubject } from "../koParticle";
import type { AgentInfo, ChoiceCard } from "../types";

/** What a card is about, in one line: its title, else its first question. */
function aboutOf(card: ChoiceCard): string {
  const first = card.questions?.[0];
  return (card.title || first?.header || first?.question || "").replace(/\s+/g, " ").trim();
}

/**
 * A question a bot asked while doing another bot's work. Crew sent it to that
 * bot, so the chat that asked does not show a card the user could answer,
 * only where the question went and how it ended.
 */
export function RoutedLine({ card, agents }: { card: ChoiceCard; agents: AgentInfo[] }) {
  const t = useT();
  const { locale } = useLocale();
  const routed = card.routed;
  if (!routed) return null;
  const nameOf = (id: string) => agents.find((a) => a.id === id)?.name || id;
  const boss = nameOf(routed.to);
  const subject = (name: string) => (locale === "ko" ? koSubject(name) : name);
  let said: string;
  if (card.state === "pending") {
    said = routed.copy ? t("route.withUser", { name: boss }) : t("route.asked", { name: boss });
  } else if (card.state === "answered") {
    said = card.answered_by ? t("route.answeredBy", { who: subject(nameOf(card.answered_by)) }) : t("route.answeredByUser");
  } else if (card.closed_by_bot) {
    said = t("route.takenBack");
  } else if (card.closed_by_user) {
    said = t("route.closedByUser");
  } else {
    said = t("route.closed");
  }
  const about = aboutOf(card);
  return (
    <div className="route-line" data-card-id={card.id} title={about}>
      <Bot size={14} strokeWidth={2} aria-hidden />
      <span className="route-said">{said}</span>
      {about ? <span className="route-about">{about}</span> : null}
    </div>
  );
}

/** The tag over the user's copy of a teammate's question: whose it is. */
export function RouteTag({ card, agents }: { card: ChoiceCard; agents: AgentInfo[] }) {
  const t = useT();
  if (!card.for_bot) return null;
  const name = agents.find((a) => a.id === card.for_bot?.bot)?.name || card.for_bot.bot;
  return (
    <div className="route-tag">
      <Bot size={14} strokeWidth={2} aria-hidden />
      <span>{t("route.forBot", { name })}</span>
    </div>
  );
}
