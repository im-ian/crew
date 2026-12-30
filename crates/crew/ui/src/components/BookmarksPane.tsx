import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { bookmarkDay, bookmarkLines, previewWords, type BookmarkDay, type BookmarkMemo } from "../bookmarkList";
import { BotLabelProvider } from "../BotLabelContext";
import { botLabel, botSearchText } from "../botLabel";
import { listStamp, messageClockParts } from "../clock";
import { Bookmark, FileText, ImageIcon, Menu, Search } from "../icons";
import { useLocale } from "../LocaleContext";
import { mentionRuns, mentionText } from "../mentions";
import { loadRemoteLayout, railOrdinals, remoteSections } from "../remote";
import { knownFileSrc } from "../transport";
import type { AgentInfo, BookmarkItem, Group, RemoteInfo } from "../types";
import { Avatar } from "./Avatar";
import { MentionRunsView } from "./MentionChip";

type Props = {
  /** Still bookmarked, newest message first. Null until the first read. */
  items: BookmarkItem[] | null;
  failed: boolean;
  onRetry: () => void;
  agents: AgentInfo[];
  groups: Group[];
  /** With `agents`, decides the numbers the sidebar gives bots of one name. */
  remotes: RemoteInfo[];
  memo: BookmarkMemo;
  phone: boolean;
  onOpen: (agent: string, id: string, part?: BookmarkItem["part"]) => void;
  onRemove: (item: BookmarkItem) => void;
  onOpenRail?: () => void;
};

/** How many of a message's pictures a line draws. */
const SHOTS = 4;

const DAY_KEYS = {
  today: "archive.day.today",
  yesterday: "bookmark.yesterday",
  earlier: "archive.day.older",
} as const;

const CARD_KEYS = {
  question: "bookmark.card.question",
  approval: "bookmark.card.approval",
  secret: "bookmark.card.secret",
} as const;

export function BookmarksPane({
  items,
  failed,
  onRetry,
  agents,
  groups,
  remotes,
  memo,
  phone,
  onOpen,
  onRemove,
  onOpenRail,
}: Props) {
  const { t, locale } = useLocale();
  const [picked, setPicked] = useState(memo.bot);
  const [query, setQuery] = useState(memo.query);
  const [noPicture, setNoPicture] = useState<string[]>([]);
  const body = useRef<HTMLDivElement>(null);
  const tabRow = useRef<HTMLDivElement>(null);
  const restored = useRef(false);
  // The row to focus once the one taken off has left.
  const focusAt = useRef<number | null>(null);
  const now = Date.now();
  const list = bookmarkLines(items ?? []);
  const bots = new Map(agents.map((a) => [a.id, a]));
  const nameOf = (id: string) => bots.get(id)?.name || id;
  // A tab for each bot, in the order its newest line comes.
  const tabs = new Map<string, number>();
  for (const [item] of list) tabs.set(item.agent, (tabs.get(item.agent) ?? 0) + 1);
  const bot = picked && tabs.has(picked) ? picked : null;
  // A name two bots in the list share gets its group; hovering and a screen
  // reader get the group either way.
  const named = new Map<string, number>();
  for (const id of tabs.keys()) named.set(nameOf(id), (named.get(nameOf(id)) ?? 0) + 1);
  const labelOf = (id: string) => {
    const agent = bots.get(id);
    return agent ? botLabel(agent, groups) : id;
  };
  // Where the group does not tell two apart either, each takes its sidebar number.
  const labels = new Map<string, number>();
  for (const id of tabs.keys()) labels.set(labelOf(id), (labels.get(labelOf(id)) ?? 0) + 1);
  const ordinals = railOrdinals(
    agents,
    remoteSections(agents, remotes, locale, loadRemoteLayout().bots),
  );
  const numberOf = (id: string) => (labels.get(labelOf(id))! > 1 ? ordinals.get(id) : undefined);
  const fullName = (id: string) => {
    const n = numberOf(id);
    return n ? `${labelOf(id)} #${n}` : labelOf(id);
  };
  const shownName = (id: string) => (named.get(nameOf(id))! > 1 ? labelOf(id) : nameOf(id));
  const ordinalMark = (id: string) => {
    const n = numberOf(id);
    return n ? <span className="name-ordinal">#{n}</span> : null;
  };
  const searchName = (id: string) => {
    const agent = bots.get(id);
    return agent ? botSearchText(agent, groups) : id;
  };
  const face = (id: string, className: string) => {
    const agent = bots.get(id);
    return (
      <Avatar
        as="span"
        noTrack
        className={className}
        id={id}
        name={nameOf(id)}
        src={agent?.avatar}
        shape={agent?.avatar_shape}
        color={agent?.avatar_color}
      />
    );
  };
  const needle = query.trim().toLocaleLowerCase();
  const rows = list.filter(
    (line) =>
      (!bot || line[0].agent === bot) &&
      (!needle ||
        [
          searchName(line[0].agent),
          fullName(line[0].agent),
          mentionText(previewWords(line[0].preview), agents, groups),
          ...line.map((i) => i.name ?? ""),
        ].some((s) => s.toLocaleLowerCase().includes(needle))),
  );
  const days: { day: BookmarkDay; rows: BookmarkItem[][] }[] = [];
  for (const line of rows) {
    const day = bookmarkDay(line[0].ts, now);
    if (days[days.length - 1]?.day !== day) days.push({ day, rows: [] });
    days[days.length - 1].rows.push(line);
  }

  useLayoutEffect(() => {
    if (restored.current || !items || !body.current) return;
    restored.current = true;
    body.current.scrollTop = memo.scroll;
  }, [items, memo]);

  // The picked tab may be past the edge of the row. Only that row scrolls:
  // scrollIntoView would move the list under it too.
  const hasTabs = tabs.size > 0;
  useLayoutEffect(() => {
    const row = tabRow.current;
    const on = row?.querySelector<HTMLElement>("button.on");
    if (!row || !on) return;
    const edge = row.getBoundingClientRect();
    const at = on.getBoundingClientRect();
    if (at.left < edge.left) row.scrollLeft -= edge.left - at.left;
    else if (at.right > edge.right) row.scrollLeft += at.right - edge.right;
  }, [bot, hasTabs]);

  useLayoutEffect(() => {
    const at = focusAt.current;
    if (at === null) return;
    focusAt.current = null;
    const left = body.current?.querySelectorAll<HTMLElement>(".bm-open");
    left?.[Math.min(at, left.length - 1)]?.focus();
  }, [rows.length]);

  function pick(id: string | null) {
    memo.bot = id;
    setPicked(id);
    if (body.current) body.current.scrollTop = 0;
  }

  function find(value: string) {
    memo.query = value;
    setQuery(value);
  }

  function onKeys(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
    const row = (e.target as Element).closest(".bm-row");
    if (!row) return;
    const all = [...e.currentTarget.querySelectorAll(".bm-row")];
    const next = all[all.indexOf(row) + (e.key === "ArrowDown" ? 1 : -1)];
    e.preventDefault();
    next?.querySelector<HTMLElement>(".bm-open")?.focus();
  }

  function stamp(ts: number, day: BookmarkDay): string {
    if (day !== "earlier") return messageClockParts(ts, locale, now).time;
    const sameYear = new Date(ts).getFullYear() === new Date(now).getFullYear();
    return sameYear ? messageClockParts(ts, locale, now).day : listStamp(ts, locale, now);
  }

  // Stands over the line's own button, so each picture can be pressed by itself.
  function album(line: BookmarkItem[], label: string) {
    const more = line.length - SHOTS;
    return (
      <span className="bm-album">
        {line[0].mine ? (
          <span className="bm-me" aria-hidden="true">
            {t("thread.you")}
          </span>
        ) : null}
        {line.slice(0, SHOTS).map((item, i) => {
          const name = item.name || t("thread.picture");
          const rest = i === SHOTS - 1 && more > 0 ? more : 0;
          const src = item.path && !noPicture.includes(item.path) ? item.path : null;
          return (
            <button
              key={JSON.stringify(item.part)}
              type="button"
              className="bm-shot"
              title={name}
              aria-label={rest ? `${name}, +${rest}` : name}
              onClick={() => onOpen(item.agent, item.id, item.part)}
            >
              {src ? (
                <img
                  src={knownFileSrc(src)}
                  alt=""
                  loading="lazy"
                  onError={() => setNoPicture((cur) => [...cur, src])}
                />
              ) : (
                <ImageIcon size={18} />
              )}
              {rest ? <span className="bm-shot-more">+{rest}</span> : null}
            </button>
          );
        })}
        <span className="bm-attach-name" aria-hidden="true">
          {label}
        </span>
      </span>
    );
  }

  function row(line: BookmarkItem[], day: BookmarkDay) {
    const item = line[0];
    const many = line.length > 1 ? t("thread.pictures", { n: line.length }) : null;
    const full = fullName(item.agent);
    const shown = shownName(item.agent);
    // One message can have a line for each part of it that is bookmarked.
    // Its pictures are one line, whichever of them are left.
    const part = item.part?.kind === "image" ? "pictures" : (item.part?.kind ?? "");
    const key = `${item.agent}:${item.id}:${part}`;
    const picture =
      item.attachment === "image" && item.path && !noPicture.includes(item.path) ? item.path : null;
    const kind = item.attachment === "image" ? t("thread.picture") : t("archive.files");
    return (
      <li key={key} className="bm-row">
        <button type="button" className="bm-open" onClick={() => onOpen(item.agent, item.id, item.part)}>
          {face(item.agent, "bm-face")}
          <span className="bm-text">
            <span className="bm-line">
              <span className="bm-name" title={full}>
                {shown === full ? (
                  <span className="bm-name-text">{shown}</span>
                ) : (
                  <>
                    <span className="bm-name-shown" aria-hidden="true">
                      <span className="bm-name-text">{shown}</span>
                      {ordinalMark(item.agent)}
                    </span>
                    <span className="sr-only">{full}</span>
                  </>
                )}
              </span>
              <time className="bm-time" dateTime={new Date(item.ts).toISOString()}>
                {stamp(item.ts, day)}
              </time>
            </span>
            {many ? (
              <span className="bm-album-room">
                <span className="sr-only">
                  {item.mine ? `${t("thread.you")} ` : ""}
                  {many}
                </span>
              </span>
            ) : item.preview || item.card ? (
              <span className="bm-preview">
                {item.mine ? <span className="bm-me">{t("thread.you")}</span> : null}
                {item.card ? <span className="bm-me">{t(CARD_KEYS[item.card])}</span> : null}
                <BotLabelProvider viewer={item.agent}>
                  <MentionRunsView runs={mentionRuns(previewWords(item.preview), agents, groups)} />
                </BotLabelProvider>
              </span>
            ) : (
              <span className="bm-attach">
                {item.mine ? <span className="bm-me">{t("thread.you")}</span> : null}
                {picture ? (
                  <img
                    className="bm-thumb"
                    src={knownFileSrc(picture)}
                    alt=""
                    loading="lazy"
                    onError={() => setNoPicture((cur) => [...cur, picture])}
                  />
                ) : (
                  <span className="bm-kind">
                    {item.attachment === "image" ? <ImageIcon size={18} /> : <FileText size={18} />}
                  </span>
                )}
                <span className="bm-attach-name">{item.name || kind}</span>
              </span>
            )}
          </span>
        </button>
        {many ? album(line, many) : null}
        <button
          type="button"
          className="bm-remove"
          title={t("bookmark.remove")}
          aria-label={t("bookmark.remove")}
          onClick={(e) => {
            const all = [...(body.current?.querySelectorAll(".bm-row") ?? [])];
            focusAt.current = all.indexOf(e.currentTarget.closest(".bm-row")!);
            line.forEach(onRemove);
          }}
        >
          <Bookmark size={16} fill="currentColor" />
        </button>
      </li>
    );
  }

  // A read that failed is never "no bookmarks", and neither is one still on its way.
  const none = !failed && items !== null && !list.length;

  return (
    <section className="bm-pane" aria-label={t("bookmark.title")}>
      <header className="bm-head" data-tauri-drag-region="deep">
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
        <h2 className="bm-title">
          <Bookmark size={16} fill="currentColor" />
          {t("bookmark.title")}
        </h2>
      </header>
      <div
        className="bm-body"
        ref={body}
        onScroll={(e) => {
          if (restored.current) memo.scroll = e.currentTarget.scrollTop;
        }}
        onKeyDown={onKeys}
      >
        <div className="bm-col">
          {failed ? (
            <div className="bm-failed" role="alert">
              <p className="apply-note is-error">{t("bookmark.loadFailed")}</p>
              <button type="button" className="ghost sm" onClick={onRetry}>
                {t("archive.retry")}
              </button>
            </div>
          ) : null}
          {list.length ? (
            <>
              <div className="bm-tools">
                <div className="pill-tabs bm-tabs" role="tablist" ref={tabRow}>
                  {[null, ...tabs.keys()].map((id) => (
                    <button
                      key={id ?? ""}
                      type="button"
                      role="tab"
                      aria-selected={bot === id}
                      className={bot === id ? "on" : ""}
                      title={id ? fullName(id) : undefined}
                      aria-label={id ? `${fullName(id)} ${tabs.get(id)}` : undefined}
                      onClick={() => pick(id)}
                    >
                      {id ? face(id, "bm-tab-face") : null}
                      {id ? shownName(id) : t("bookmark.all")}
                      {id ? ordinalMark(id) : null}
                      <span>{id ? tabs.get(id) : list.length}</span>
                    </button>
                  ))}
                </div>
                <label className="search-field bm-search">
                  <Search size={14} />
                  <input
                    type="search"
                    placeholder={t("bookmark.find")}
                    aria-label={t("bookmark.find")}
                    autoComplete="off"
                    spellCheck={false}
                    value={query}
                    onChange={(e) => find(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key !== "Escape" || e.nativeEvent.isComposing || !query) return;
                      e.preventDefault();
                      find("");
                    }}
                  />
                </label>
              </div>
              {days.map((group) => (
                <section key={group.day} className="bm-day">
                  <h3 className="bm-day-label">{t(DAY_KEYS[group.day])}</h3>
                  <ul className="bm-list">{group.rows.map((line) => row(line, group.day))}</ul>
                </section>
              ))}
              {rows.length ? null : (
                <p className="bm-none" role="status">
                  {t("bookmark.noMatch")}
                </p>
              )}
            </>
          ) : none ? (
            <div className="bm-empty">
              <div className="bm-empty-art" aria-hidden="true">
                <span />
                <i>
                  <Bookmark size={14} fill="currentColor" />
                </i>
              </div>
              <p className="bm-empty-title">{t("bookmark.empty")}</p>
              <p>{t(phone ? "bookmark.empty.phone" : "bookmark.empty.pc")}</p>
            </div>
          ) : null}
        </div>
      </div>
    </section>
  );
}
