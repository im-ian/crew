import { useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { api } from "../api";
import { uploadAnswerFiles, type AnswerFile } from "../answerFiles";
import { ChevronDown, ChevronUp, Folder, GripVertical, Paperclip, Search, Star, X, Check } from "../icons";
import { useLocale, useT } from "../LocaleContext";
import { isWeb } from "../web";
import type { AgentInfo, ChoiceField, ChoiceOption, Group } from "../types";
import { Avatar } from "./Avatar";
import { FileChip } from "./ChoiceMedia";

// ── Order ─────────────────────────────────────────────────────────────

/**
 * Items to put in order: drag a row (a press on a phone, a held press), or
 * use its arrows. The answer is the items, one per line, in that order.
 */
export function OrderField({
  field,
  value,
  disabled,
  onChange,
}: {
  field: ChoiceField;
  value: string;
  disabled?: boolean;
  onChange: (next: string) => void;
}) {
  const t = useT();
  const items = useMemo(() => {
    const given = field.items || [];
    const got = value ? value.split("\n").filter((x) => given.includes(x)) : [];
    return got.length === given.length ? got : given;
  }, [field.items, value]);
  const list = useRef<HTMLOListElement | null>(null);
  const [drag, setDrag] = useState<{ from: number; over: number } | null>(null);
  const hold = useRef<number | null>(null);

  const move = (from: number, to: number) => {
    if (from === to || to < 0 || to >= items.length) return;
    const next = [...items];
    const [x] = next.splice(from, 1);
    next.splice(to, 0, x);
    onChange(next.join("\n"));
  };
  const rowAt = (y: number) => {
    const rows = [...(list.current?.children || [])] as HTMLElement[];
    const i = rows.findIndex((r) => y < r.getBoundingClientRect().top + r.offsetHeight / 2);
    return i < 0 ? rows.length - 1 : i;
  };

  function down(e: ReactPointerEvent<HTMLLIElement>, i: number) {
    if (disabled || (e.target as HTMLElement).closest("button")) return;
    const el = e.currentTarget;
    const start = () => {
      el.setPointerCapture(e.pointerId);
      setDrag({ from: i, over: i });
    };
    // A finger holds first, so a swipe still scrolls the chat.
    if (e.pointerType === "touch") hold.current = window.setTimeout(start, 300);
    else start();
  }
  const cancelHold = () => {
    if (hold.current) window.clearTimeout(hold.current);
    hold.current = null;
  };

  return (
    <>
      <ol className="answer-order" ref={list} aria-label={field.label}>
        {items.map((it, i) => {
          const at = drag && drag.over === i && drag.from !== i;
          return (
            <li
              key={it}
              className={"answer-order-row" + (drag?.from === i ? " is-drag" : "") + (at ? (drag.from < i ? " is-below" : " is-above") : "")}
              onPointerDown={(e) => down(e, i)}
              onPointerMove={(e) => {
                if (hold.current && !drag) cancelHold();
                if (drag) setDrag({ ...drag, over: rowAt(e.clientY) });
              }}
              onPointerUp={() => {
                cancelHold();
                if (drag) move(drag.from, drag.over);
                setDrag(null);
              }}
              onPointerCancel={() => {
                cancelHold();
                setDrag(null);
              }}
            >
              <span className="answer-order-n">{i + 1}</span>
              <span className="answer-order-grip" aria-hidden="true">
                <GripVertical size={14} />
              </span>
              <span className="answer-order-text">{it}</span>
              <span className="answer-order-move">
                <button type="button" aria-label={t("picker.moveUp", { item: it })} disabled={disabled || i === 0} onClick={() => move(i, i - 1)}>
                  <ChevronUp size={14} />
                </button>
                <button type="button" aria-label={t("picker.moveDown", { item: it })} disabled={disabled || i === items.length - 1} onClick={() => move(i, i + 1)}>
                  <ChevronDown size={14} />
                </button>
              </span>
            </li>
          );
        })}
      </ol>
      <p className="answer-say">{t("picker.orderHint")}</p>
    </>
  );
}

// ── Files ─────────────────────────────────────────────────────────────

const base = (p: string) => p.split("/").pop() || p;

/**
 * Files, uploaded the way an answer's attachments are (100MB each): chips
 * under a drop area. The answer is each file's path, one per line.
 */
export function FileField({
  field,
  value,
  disabled,
  onChange,
  onOpen,
}: {
  field: ChoiceField;
  value: string;
  disabled?: boolean;
  onChange: (next: string) => void;
  onOpen?: (path: string) => void;
}) {
  const t = useT();
  const input = useRef<HTMLInputElement | null>(null);
  const [files, setFiles] = useState<AnswerFile[]>(() =>
    value
      .split("\n")
      .filter(Boolean)
      .map((p, i) => ({ id: `${i}-${p}`, name: base(p), path: p, image: false })),
  );
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);

  async function add(list: Iterable<File>) {
    setBusy(true);
    setNote("");
    const keep = field.many ? files : [];
    const got = await uploadAnswerFiles(list, keep.length);
    const next = [...keep, ...(field.many ? got.files : got.files.slice(0, 1))];
    setFiles(next);
    onChange(next.map((f) => f.path).join("\n"));
    if (got.refused.length) {
      const r = got.refused[0];
      setNote(r.why === "tooLarge" ? t("picker.fileTooLarge", { name: r.name }) : r.why === "tooMany" ? t("picker.fileTooMany") : t("picker.fileFailed", { name: r.name }));
    }
    setBusy(false);
  }
  function remove(id: string) {
    const next = files.filter((f) => f.id !== id);
    setFiles(next);
    onChange(next.map((f) => f.path).join("\n"));
  }

  return (
    <>
      <input
        ref={input}
        type="file"
        hidden
        multiple={!!field.many}
        accept={field.accept || undefined}
        onChange={(e) => {
          if (e.target.files?.length) void add(e.target.files);
          e.target.value = "";
        }}
      />
      <button
        type="button"
        className="answer-drop"
        disabled={disabled || busy}
        onClick={() => input.current?.click()}
        onDragOver={(e) => e.dataTransfer.types.includes("Files") && e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          if (e.dataTransfer.files.length) void add(e.dataTransfer.files);
        }}
      >
        <Paperclip size={15} />
        <span>{busy ? t("picker.uploading") : files.length && !field.many ? t("picker.fileReplace") : t("picker.fileAdd")}</span>
      </button>
      {files.length ? (
        <div className="attach-row answer-files">
          {files.map((f) => (
            <FileChip key={f.id} name={f.name} size={f.size} onOpen={onOpen ? () => onOpen(f.path) : undefined} onRemove={disabled ? undefined : () => remove(f.id)} />
          ))}
        </div>
      ) : null}
      <p className={"answer-say" + (note ? " is-bad" : "")}>
        {note || [field.accept || t("picker.anyFile"), t("picker.fileLimit"), field.many ? t("picker.fileMany") : ""].filter(Boolean).join(" · ")}
      </p>
    </>
  );
}

// ── Folder ────────────────────────────────────────────────────────────

/**
 * A folder on this Mac, as an absolute path. A desktop opens Finder's folder
 * window; a phone cannot, so it offers the folders bots work in and a box
 * for a path.
 */
export function FolderField({
  field,
  value,
  disabled,
  agents,
  onChange,
}: {
  field: ChoiceField;
  value: string;
  disabled?: boolean;
  agents: AgentInfo[];
  onChange: (next: string) => void;
}) {
  const t = useT();
  const web = isWeb();
  const recent = useMemo(() => {
    const seen = new Set<string>();
    for (const a of agents) if (a.cwd && a.cwd.startsWith("/") && !a.remote) seen.add(a.cwd.replace(/\/+$/, ""));
    return [...seen].slice(0, 6);
  }, [agents]);
  const [typed, setTyped] = useState(recent.includes(value) ? "" : value);
  const bad = !!typed && !typed.startsWith("/");

  async function pick() {
    const got = await api.pickFolder(field.label);
    if (got) onChange(got);
  }

  if (!web) {
    return (
      <>
        <div className="answer-folder">
          <span className={"answer-path" + (value ? "" : " is-empty")} title={value}>
            <Folder size={15} />
            <span>{value || t("picker.noFolder")}</span>
          </span>
          <button type="button" className="ghost sm" disabled={disabled} onClick={() => void pick().catch(() => {})}>
            {value ? t("picker.otherFolder") : t("picker.pickFolder")}
          </button>
        </div>
        <p className="answer-say">{t("picker.folderNote")}</p>
      </>
    );
  }
  return (
    <>
      {recent.length ? (
        <div className="answer-recent" role="listbox" aria-label={t("picker.recentFolders")}>
          {recent.map((p) => (
            <button
              key={p}
              type="button"
              role="option"
              aria-selected={p === value}
              className={p === value ? "is-on" : ""}
              disabled={disabled}
              onClick={() => {
                setTyped("");
                onChange(p);
              }}
            >
              <Folder size={15} />
              <span className="answer-recent-p">
                <b>{base(p)}</b>
                <span>{p}</span>
              </span>
              {p === value ? <Check size={15} /> : null}
            </button>
          ))}
        </div>
      ) : null}
      <input
        className={"textin answer-line mono" + (bad ? " is-bad" : "")}
        value={typed}
        placeholder="/Users/…"
        spellCheck={false}
        autoCapitalize="off"
        disabled={disabled}
        aria-label={t("picker.typePath")}
        onChange={(e) => {
          const v = e.target.value.trim();
          setTyped(e.target.value);
          onChange(v.startsWith("/") ? v : "");
        }}
      />
      <p className={"answer-say" + (bad ? " is-bad" : "")}>{bad ? t("picker.badPath") : t("picker.phoneFolder")}</p>
    </>
  );
}

// ── Bots and groups ───────────────────────────────────────────────────

type Pick = { id: string; name: string; group: boolean };

/** `bot-x (구현), group:g1 (Crew)` back to what was picked. */
export function readBots(value: string): Pick[] {
  return value
    .split(", ")
    .map((s) => /^(group:)?(\S+) \((.*)\)$/.exec(s.trim()))
    .filter((m): m is RegExpExecArray => !!m)
    .map((m) => ({ id: m[2], name: m[3], group: !!m[1] }));
}
export function writeBots(picks: Pick[]): string {
  return picks.map((p) => `${p.group ? "group:" : ""}${p.id} (${p.name})`).join(", ");
}

/**
 * Bots (and groups, when asked) picked from the roster the way a mention
 * is: a face, a name, the lead's star. The answer is `id (name)` each,
 * `group:id (name)` for a group.
 */
export function BotField({
  field,
  value,
  disabled,
  agents,
  groups,
  onChange,
}: {
  field: ChoiceField;
  value: string;
  disabled?: boolean;
  agents: AgentInfo[];
  groups: readonly Group[];
  onChange: (next: string) => void;
}) {
  const t = useT();
  const picks = readBots(value);
  const [q, setQ] = useState("");
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement | null>(null);
  const leads = useMemo(() => new Set(groups.map((g) => g.lead).filter(Boolean) as string[]), [groups]);
  const w = q.trim().toLowerCase();
  const bots = agents.filter((a) => !w || (a.name || a.id).toLowerCase().includes(w));
  const shownGroups = field.groups ? groups.filter((g) => !w || g.name.toLowerCase().includes(w)) : [];
  const has = (id: string) => picks.some((p) => p.id === id);

  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  function toggle(p: Pick) {
    const next = has(p.id) ? picks.filter((x) => x.id !== p.id) : field.many ? [...picks, p] : [p];
    onChange(writeBots(next));
    setQ("");
    if (!field.many) setOpen(false);
  }
  const agentOf = (id: string) => agents.find((a) => a.id === id);

  return (
    <div className="answer-pick" ref={box}>
      <div className="answer-pickbox" onClick={() => !disabled && setOpen(true)}>
        {picks.map((p) => {
          const a = agentOf(p.id);
          return (
            <span className="answer-tag" key={p.id}>
              {p.group ? (
                <span className="answer-group-ico"><Folder size={12} /></span>
              ) : (
                <Avatar className="answer-tag-face" id={p.id} name={p.name} src={a?.avatar} shape={a?.avatar_shape} color={a?.avatar_color} />
              )}
              {p.name}
              {disabled ? null : (
                <button type="button" aria-label={t("picker.unpick", { name: p.name })} onClick={(e) => { e.stopPropagation(); toggle(p); }}>
                  <X size={12} />
                </button>
              )}
            </span>
          );
        })}
        <input
          value={q}
          disabled={disabled}
          placeholder={field.many ? (field.groups ? t("picker.findBotsGroups") : t("picker.findBots")) : t("picker.findBot")}
          aria-label={field.label}
          onFocus={() => setOpen(true)}
          onChange={(e) => {
            setQ(e.target.value);
            setOpen(true);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") setOpen(false);
            if (e.key === "Backspace" && !q && picks.length) toggle(picks[picks.length - 1]);
          }}
        />
      </div>
      {open && !disabled ? (
        <div className="mention-menu answer-menu" role="listbox">
          {bots.length ? <div className="mention-head">{t("picker.bots")}</div> : null}
          {bots.map((a) => (
            <button key={a.id} type="button" role="option" aria-selected={has(a.id)} className="mention-item" onMouseDown={(e) => e.preventDefault()} onClick={() => toggle({ id: a.id, name: a.name || a.id, group: false })}>
              <Avatar className="mention-avatar" id={a.id} name={a.name || a.id} src={a.avatar} shape={a.avatar_shape} color={a.avatar_color} />
              {leads.has(a.id) ? <span className="lead-mark mention-lead" aria-hidden><Star size={14} /></span> : null}
              <span className="mention-name">{a.name || a.id}</span>
              {has(a.id) ? <Check size={15} className="answer-check" /> : null}
            </button>
          ))}
          {shownGroups.length ? <div className="mention-head mention-sep">{t("picker.groups")}</div> : null}
          {shownGroups.map((g) => (
            <button key={g.id} type="button" role="option" aria-selected={has(g.id)} className="mention-item" onMouseDown={(e) => e.preventDefault()} onClick={() => toggle({ id: g.id, name: g.name, group: true })}>
              <span className="answer-group-ico is-big"><Folder size={14} /></span>
              <span className="mention-name">{g.name}</span>
              <span className="answer-sub">{t("picker.groupSize", { count: g.items.length })}</span>
              {has(g.id) ? <Check size={15} className="answer-check" /> : null}
            </button>
          ))}
          {!bots.length && !shownGroups.length ? <div className="answer-empty">{t("picker.noBot")}</div> : null}
        </div>
      ) : null}
    </div>
  );
}

// ── Many options: a searchable list ───────────────────────────────────

/** Options past this many are a searchable list, not a column of buttons. */
export const SEARCH_OVER = 6;

/**
 * A question's options when there are many: a search box over a list, picks
 * as chips (several when the question takes several).
 */
export function OptionSearch({
  options,
  selected,
  multi,
  disabled,
  label,
  onToggle,
}: {
  options: ChoiceOption[];
  selected: string[];
  multi?: boolean;
  disabled?: boolean;
  label: string;
  onToggle: (id: string) => void;
}) {
  const t = useT();
  const { locale } = useLocale();
  const [q, setQ] = useState("");
  const w = q.trim().toLowerCase();
  const shown = options.filter((o) => !w || `${o.label} ${o.description ?? ""}`.toLowerCase().includes(w));
  const chosen = options.filter((o) => selected.includes(o.id));
  return (
    <div className="answer-combo">
      <div className="answer-pickbox">
        <Search size={14} />
        {chosen.map((o) => (
          <span className="answer-tag is-plain" key={o.id}>
            {o.label}
            {disabled ? null : (
              <button type="button" aria-label={t("picker.unpick", { name: o.label })} onClick={() => onToggle(o.id)}>
                <X size={12} />
              </button>
            )}
          </span>
        ))}
        <input
          value={q}
          disabled={disabled}
          placeholder={t("picker.searchOptions", { count: options.length })}
          aria-label={label}
          lang={locale}
          onChange={(e) => setQ(e.target.value)}
        />
      </div>
      <div className="mention-menu answer-menu is-static" role="listbox" aria-multiselectable={multi || undefined}>
        {shown.map((o) => {
          const on = selected.includes(o.id);
          return (
            <button key={o.id} type="button" role="option" aria-selected={on} className="mention-item" disabled={disabled} onClick={() => onToggle(o.id)}>
              <span className="mention-name">{o.label}</span>
              {o.description ? <span className="answer-sub">{o.description}</span> : null}
              {on ? <Check size={15} className="answer-check" /> : null}
            </button>
          );
        })}
        {!shown.length ? <div className="answer-empty">{t("picker.noOption", { q: q.trim() })}</div> : null}
      </div>
      <p className="answer-say">{multi ? t("picker.manyOptions") : t("picker.oneOption")}</p>
    </div>
  );
}
