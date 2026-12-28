import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, type FileState, type GithubState } from "../api";
import {
  dayOf,
  fileIsMissing,
  shownKind,
  newestFirst,
  previewKind,
  type ArchiveDay,
  type ArchiveItem,
  type ArchiveKind,
  type ArchiveTab,
} from "../archive";
import { useArchivePages } from "../archivePages";
import { useFileOpen, opensInPanel } from "../fileRef";
import {
  ArrowUpRight,
  BookOpen,
  CircleDot,
  CornerDownRight,
  FileCode,
  FileText,
  FileX,
  GitPullRequest,
  Globe,
  ImageIcon,
  ImageOff,
  Pin,
  Search,
  Tag,
} from "../icons";
import { groupBots } from "../leadGroup";
import { useLocale } from "../LocaleContext";
import { FILE_TRASHED, fileAttrs } from "../fileMenu";
import { useFileLocks } from "../fileLocks";
import { knownFileSrc } from "../transport";
import type { AgentInfo, ChatMessage, Group } from "../types";
import { Avatar } from "./Avatar";
import { MediaPreview, type Shot } from "./MediaPreview";
import { Modal } from "./Modal";
import { LockMark } from "./LockMark";

const ICON: Record<ArchiveKind, (p: { size?: number }) => ReactNode> = {
  pr: GitPullRequest,
  issue: CircleDot,
  release: Tag,
  doc: BookOpen,
  link: Globe,
  text: FileText,
  code: FileCode,
  image: ImageIcon,
  file: FileText,
};

const DAYS: ArchiveDay[] = ["today", "week", "older"];

/**
 * The bot info sheet's 보관함: links and files its chat brought up, from the
 * daemon's index, a page at a time. A lead's also gathers its group's. Pins,
 * GitHub state and whether a file is still there are optional: a command that
 * is missing or fails leaves that part out.
 */
export function ArchivePane({
  open,
  agent,
  agents,
  groups,
  messages,
  onJump,
}: {
  open: boolean;
  agent: AgentInfo | null;
  agents: readonly AgentInfo[];
  groups: readonly Group[];
  /** The open chat's lines, when that chat is this bot's. */
  messages: readonly ChatMessage[] | null;
  onJump: (agent: string, msgId: string) => void;
}) {
  const { t, locale } = useLocale();
  const openFile = useFileOpen();
  const [sub, setSub] = useState<ArchiveTab>("links");
  const [query, setQuery] = useState("");
  const [askedQuery, setAskedQuery] = useState("");
  const [pins, setPins] = useState<Set<string>>(new Set());
  const locks = useFileLocks();
  const [states, setStates] = useState<Record<string, GithubState>>({});
  const [fileStates, setFileStates] = useState<Record<string, FileState>>({});
  const [drops, setDrops] = useState<Set<string>>(new Set());
  const [askDrop, setAskDrop] = useState(false);
  useEffect(() => {
    const gone = (e: Event) => setFileStates((p) => ({ ...p, [(e as CustomEvent<string>).detail]: "missing" }));
    window.addEventListener(FILE_TRASHED, gone);
    return () => window.removeEventListener(FILE_TRASHED, gone);
  }, []);
  const [preview, setPreview] = useState<{ shots: Shot[]; start: number; gen: number } | null>(null);
  const previewGen = useRef(0);
  const dropping = useRef(false);
  const id = agent?.id ?? null;

  // A lead's archive holds what its group's bots brought up too; whose each is shows.
  const mates = useMemo(() => {
    const group = id ? groups.find((g) => g.lead === id) : undefined;
    return group ? groupBots(group, agents).filter((a) => a.id !== id) : [];
  }, [groups, agents, id]);

  // A search waits for the typing to stop.
  useEffect(() => {
    const timer = setTimeout(() => setAskedQuery(query), 150);
    return () => clearTimeout(timer);
  }, [query]);

  const last = messages?.[messages.length - 1];
  const stamp = messages ? `${messages.length}:${last?.id ?? ""}:${last?.text.length ?? 0}` : "";
  const { sheet, counts, gone, failed, retry, more, reload } = useArchivePages({ open, id, tab: sub, query: askedQuery, stamp });

  useEffect(() => {
    if (!open || !id) return;
    let left = false;
    api.archivePins(id).then((list) => !left && setPins(new Set(list)), () => {});
    return () => {
      left = true;
    };
  }, [open, id]);

  const items = useMemo(() => {
    const byKey = new Map<string, ArchiveItem>();
    for (const item of [...(sheet?.pinned ?? []), ...(sheet?.items ?? [])]) {
      if (!drops.has(item.key)) byKey.set(item.key, item);
    }
    return newestFirst([...byKey.values()]);
  }, [sheet, drops]);

  // GitHub state and whether files are there, asked once per new address.
  const asked = useMemo(() => new Set<string>(), [id]);
  useEffect(() => {
    if (!open || !items.length) return;
    const urls = items.filter((i) => (i.kind === "pr" || i.kind === "issue") && i.url && !asked.has(i.url)).map((i) => i.url!);
    const paths = items.filter((i) => i.path && !asked.has(i.path)).map((i) => i.path!);
    for (const k of [...urls, ...paths]) asked.add(k);
    if (urls.length) api.githubStates(urls).then((s) => setStates((p) => ({ ...p, ...s })), () => {});
    if (paths.length) api.fileStates(paths).then((e) => setFileStates((p) => ({ ...p, ...e })), () => {});
  }, [open, items, asked]);

  // Further down the list, the next page is asked for.
  const end = useRef<HTMLDivElement>(null);
  const next = sheet?.next ? `${sheet.next.ts}:${sheet.next.key}` : "";
  useEffect(() => {
    const el = end.current;
    if (!el || typeof IntersectionObserver === "undefined") return;
    const watch = new IntersectionObserver((seen) => seen.some((e) => e.isIntersecting) && more(), { rootMargin: "240px" });
    watch.observe(el);
    return () => watch.disconnect();
  }, [next, sub, askedQuery]);

  const shown = items;
  const pinned = sub === "images" ? [] : shown.filter((i) => pins.has(i.key));
  const rest = sub === "images" ? shown : shown.filter((i) => !pins.has(i.key));
  const now = Date.now();
  const byAgent = new Map(agents.map((a) => [a.id, a]));

  // Every tab shares this count. A link has no path, so #572's missing file
  // never includes it. Search does not change the count.
  const goneByKey = new Map(
    [...gone, ...items.filter((item) => item.path && fileIsMissing(fileStates[item.path]))]
      .filter((item) => !drops.has(item.key))
      .map((item) => [item.key, item]),
  );
  const goneKeys = [...goneByKey.keys()];

  async function confirmDrop() {
    if (!id || dropping.current) return;
    dropping.current = true;
    try {
      const list = await api.dropArchive(id, goneKeys);
      setDrops(new Set(list));
      setAskDrop(false);
      reload();
    } catch {
      // The rows stay. The dialog stays so they can try again or cancel.
    } finally {
      dropping.current = false;
    }
  }

  function togglePin(item: ArchiveItem) {
    if (!id) return;
    const on = !pins.has(item.key);
    setPins((prev) => {
      const next = new Set(prev);
      if (on) next.add(item.key);
      else next.delete(item.key);
      return next;
    });
    api.setArchivePin(id, item.key, on).then(
      (list) => {
        setPins(new Set(list));
        reload();
      },
      () => {},
    );
  }

  function openItem(item: ArchiveItem) {
    if (item.url) void api.openUrl(item.url);
    else if (item.path && openFile && opensInPanel(item.path)) openFile.open({ path: item.path });
    else if (item.path) void api.openPath(item.path);
  }

  // Pictures and clips, in the order this tab draws them, so the preview's
  // arrows follow the sheet. A missing file is left out.
  const album =
    sub === "images"
      ? rest
      : [...pinned, ...DAYS.flatMap((day) => rest.filter((i) => dayOf(i.ts, now) === day))];

  function shotsFor(list: readonly ArchiveItem[]): Shot[] {
    const shots: Shot[] = [];
    for (const item of list) {
      const kind = previewKind(item);
      if (!item.path || !kind) continue;
      const state = fileStates[item.path];
      if (fileIsMissing(state) || state === "blocked") continue;
      shots.push({ src: knownFileSrc(item.path), alt: item.title, kind, path: item.path });
    }
    return shots;
  }

  // A click and a double click both open the preview, so the first half of a
  // double click does not also hand the file to another app.
  function openPreview(item: ArchiveItem) {
    const shots = shotsFor(album);
    const start = shots.findIndex((s) => s.path === item.path);
    if (start < 0) return;
    previewGen.current += 1;
    setPreview({ shots, start, gen: previewGen.current });
  }

  const when = (ts: number) => {
    const d = new Date(ts);
    return dayOf(ts, now) === "today"
      ? d.toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" })
      : d.toLocaleDateString(locale, { month: "short", day: "numeric" });
  };

  function row(item: ArchiveItem) {
    const fileState = item.path ? fileStates[item.path] : undefined;
    const gone = fileIsMissing(fileState);
    const blocked = fileState === "blocked";
    const gh = item.url ? states[item.url] : undefined;
    const kind = shownKind(item, gh);
    // A file that is gone says so by its icon; the words are its name and tooltip.
    const Icon = !gone ? ICON[kind] : kind === "image" ? ImageOff : FileX;
    const face = mates.length ? byAgent.get(item.agent) : undefined;
    const from = item.from ? t(`archive.from.${item.from}`) : "";
    // A file that is gone is struck through; one in a place no file is shown from is only said to be.
    const note = gone ? "" : blocked ? t("archive.blocked") : from;
    const what =
      kind === "pr" || kind === "issue"
        ? `${item.where} · ${t(`archive.kind.${kind}`)} #${item.num}`
        : item.kind === "release"
          ? `${item.where} · ${t("archive.kind.release")}`
          : item.where;
    return (
      <div
        key={item.key}
        className={"archive-item" + (gone ? " is-missing" : "")}
        title={item.url ?? item.path}
        {...fileAttrs(item.path ? { path: item.path } : null)}
        onDoubleClick={() => {
          if (!gone && !blocked && previewKind(item)) openPreview(item);
        }}
      >
        <span
          className={`archive-icon kind-${kind}`}
          {...(gone ? { role: "img", "aria-label": t("archive.gone"), title: t("archive.gone") } : {})}
        >
          <Icon />
        </span>
        <div className="archive-text">
          <div className="archive-title">{gh?.title || item.title}</div>
          <div className="archive-meta">
            {item.path && locks.has(item.path) ? <LockMark /> : null}
            {face ? (
              <Avatar as="span" noTrack className="archive-face" id={face.id} name={face.name} src={face.avatar} shape={face.avatar_shape} color={face.avatar_color} />
            ) : null}
            {/* On the meta line: after a title cut at two lines it was cut too. */}
            {gh ? <span className={`archive-badge is-${gh.state}`}>{t(`archive.state.${gh.state}`)}</span> : null}
            <span className="archive-where">{note ? `${what} · ${note}` : what}</span>
          </div>
        </div>
        <span className="archive-when">{when(item.ts)}</span>
        <div className="archive-actions" onDoubleClick={(e) => e.stopPropagation()}>
          <button
            type="button"
            className={"archive-act" + (pins.has(item.key) ? " is-on" : "")}
            title={pins.has(item.key) ? t("archive.unpin") : t("archive.pin")}
            aria-label={pins.has(item.key) ? t("archive.unpin") : t("archive.pin")}
            aria-pressed={pins.has(item.key)}
            onClick={() => togglePin(item)}
          >
            <Pin size={15} />
          </button>
          <button
            type="button"
            className="archive-act"
            title={t("archive.jump")}
            aria-label={t("archive.jump")}
            onClick={() => onJump(item.agent, item.msgId)}
          >
            <CornerDownRight size={15} />
          </button>
          {gone || blocked ? null : (
            <button
              type="button"
              className="archive-act archive-open"
              title={t("archive.open")}
              aria-label={t("archive.open")}
              onClick={() => (previewKind(item) ? openPreview(item) : openItem(item))}
            >
              <ArrowUpRight size={15} />
            </button>
          )}
        </div>
      </div>
    );
  }

  const tabs: { id: ArchiveTab; label: string }[] = [
    { id: "links", label: t("archive.links") },
    { id: "files", label: t("archive.files") },
    { id: "images", label: t("archive.images") },
  ];

  const notLoaded = (
    <div className="archive-failed" role="alert">
      <p className="apply-note is-error">{t("archive.loadFailed")}</p>
      <button type="button" className="ghost sm" onClick={retry}>
        {t("archive.retry")}
      </button>
    </div>
  );

  return (
    <div className="archive">
      <div className="pill-tabs archive-tabs" role="tablist">
        {tabs.map((tab) => (
          <button
            key={tab.id}
            type="button"
            role="tab"
            aria-selected={sub === tab.id}
            className={sub === tab.id ? "on" : ""}
            onClick={() => setSub(tab.id)}
          >
            {tab.label} {counts ? <span>{counts[tab.id]}</span> : null}
          </button>
        ))}
      </div>
      <div className="archive-tools">
        <label className="search-field archive-search">
          <Search size={14} />
          <input
            type="search"
            aria-label={t("archive.search")}
            placeholder={t("archive.search")}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            autoComplete="off"
            spellCheck={false}
          />
        </label>
        {goneKeys.length > 0 ? (
          <button
            type="button"
            className="icon-btn archive-drop"
            title={t("archive.dropGone", { n: String(goneKeys.length) })}
            aria-label={t("archive.dropGone", { n: String(goneKeys.length) })}
            onClick={() => setAskDrop(true)}
          >
            <FileX size={16} />
          </button>
        ) : null}
      </div>
      {failed === "rows" ? notLoaded : null}
      {!sheet ? (
        failed ? null : (
          <p className="apply-note archive-loading" role="status">
            {t("archive.loading")}
          </p>
        )
      ) : !shown.length ? (
        <p className="apply-note">{askedQuery ? t("archive.noMatch") : t(`archive.empty.${sub}`)}</p>
      ) : sub === "images" ? (
        <div className="archive-grid">
          {rest.map((item) => {
            const fileState = item.path ? fileStates[item.path] : undefined;
            const gone = fileIsMissing(fileState);
            const blocked = fileState === "blocked";
            return (
              <button
                key={item.key}
                type="button"
                className="archive-shot"
                title={gone ? `${t("archive.gone")}\n${item.path}` : item.path}
                {...fileAttrs(item.path ? { path: item.path } : null)}
                aria-label={gone ? `${item.title} · ${t("archive.gone")}` : item.title}
                onClick={() => (gone || blocked ? onJump(item.agent, item.msgId) : openPreview(item))}
                onDoubleClick={(e) => {
                  if (gone || blocked) return;
                  e.preventDefault();
                  openPreview(item);
                }}
              >
                {gone ? (
                  <span className="archive-shot-gone">
                    <ImageOff size={20} />
                  </span>
                ) : blocked ? (
                  <span className="archive-shot-gone">{t("archive.blocked")}</span>
                ) : (
                  <img src={knownFileSrc(item.path!)} alt="" loading="lazy" />
                )}
                {item.path && locks.has(item.path) ? <LockMark corner /> : null}
                <span className="archive-shot-name">{item.title}</span>
              </button>
            );
          })}
        </div>
      ) : (
        <>
          {pinned.length ? (
            <>
              <div className="pane-label archive-label">{t("archive.pinned")}</div>
              <div className="archive-list">{pinned.map(row)}</div>
            </>
          ) : null}
          {DAYS.map((day) => {
            const part = rest.filter((i) => dayOf(i.ts, now) === day);
            if (!part.length) return null;
            return (
              <div key={day} className="archive-day">
                <div className="pane-label archive-label">{t(`archive.day.${day}`)}</div>
                <div className="archive-list">{part.map(row)}</div>
              </div>
            );
          })}
        </>
      )}
      {failed === "more" ? notLoaded : null}
      {sheet?.next ? <div ref={end} className="archive-more" aria-hidden="true" /> : null}
      {preview ? (
        <MediaPreview key={preview.gen} shots={preview.shots} start={preview.start} onClose={() => setPreview(null)} />
      ) : null}
      {askDrop ? (
        <Modal open title={t("archive.dropGone.title", { n: String(goneKeys.length) })} onClose={() => setAskDrop(false)} closeButton={false}>
          <p>{t("archive.dropGone.body")}</p>
          <div className="actions spread">
            <button type="button" className="ghost" onClick={() => setAskDrop(false)}>
              {t("common.cancel")}
            </button>
            <button type="button" className="danger" onClick={() => void confirmDrop()}>
              {t("archive.dropGone.ok")}
            </button>
          </div>
        </Modal>
      ) : null}
    </div>
  );
}
