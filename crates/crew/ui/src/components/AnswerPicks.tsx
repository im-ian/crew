import { useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent as ReactPointerEvent } from "react";
import { api } from "../api";
import { freePreview, uploadAnswerFiles, type AnswerFile } from "../answerFiles";
import { ChevronDown, ChevronUp, GripVertical, Paperclip, X } from "../icons";
import { optionView, shortLabels } from "../choiceView";
import { useT } from "../LocaleContext";
import type { AgentInfo, ChoiceField, ChoiceOption, Group } from "../types";
import { FileChip, type SheetPicturesOf } from "./ChoiceMedia";
import { FolderPick } from "./FolderPick";
import { MentionChip, GroupChip } from "./MentionChip";
import { MentionMenu } from "./MentionMenu";
import { SelectSheet } from "./SelectSheet";

const calm = () => typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
const MOVE_MS = 180;

// ── Order ─────────────────────────────────────────────────────────────

type Drag = { from: number; over: number; dy: number; settling?: number };

/**
 * Items to put in order. Drag a row by its grip (or anywhere on a desktop;
 * a held press on a phone): the rows it passes slide aside to open its
 * place, and on letting go it slides in. The arrows move a row one step
 * with the same slide. The answer is the items, one per line, in order.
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
  const rows = useRef(new Map<string, HTMLLIElement>());
  const before = useRef(new Map<string, number>());
  const geo = useRef<{ tops: number[]; hs: number[]; gap: number; y0: number } | null>(null);
  const hold = useRef<number | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);

  // Where each row was, so the next order can slide from there.
  const snapshot = () => {
    const m = new Map<string, number>();
    rows.current.forEach((el, key) => m.set(key, el.getBoundingClientRect().top));
    before.current = m;
  };
  useLayoutEffect(() => {
    const prev = before.current;
    before.current = new Map();
    if (calm()) return;
    rows.current.forEach((el, key) => {
      const was = prev.get(key);
      if (was === undefined) return;
      const by = was - el.getBoundingClientRect().top;
      if (Math.abs(by) < 1) return;
      el.style.transition = "none";
      el.style.transform = `translateY(${by}px)`;
      requestAnimationFrame(() => {
        el.style.transition = `transform ${MOVE_MS}ms ease`;
        el.style.transform = "";
      });
    });
  }, [items]);

  const commit = (from: number, to: number) => {
    if (from === to || to < 0 || to >= items.length) return;
    snapshot();
    const next = [...items];
    const [x] = next.splice(from, 1);
    next.splice(to, 0, x);
    onChange(next.join("\n"));
  };

  function measure(y: number) {
    const els = items.map((it) => rows.current.get(it));
    const tops = els.map((el) => el?.getBoundingClientRect().top ?? 0);
    const hs = els.map((el) => el?.offsetHeight ?? 0);
    const gap = tops.length > 1 ? Math.max(0, tops[1] - tops[0] - hs[0]) : 6;
    geo.current = { tops, hs, gap, y0: y };
  }
  function overAt(from: number, dy: number) {
    const g = geo.current;
    if (!g) return from;
    const mid = g.tops[from] + dy + g.hs[from] / 2;
    let over = from;
    for (let i = 0; i < g.tops.length; i++) {
      const c = g.tops[i] + g.hs[i] / 2;
      if (i < from && mid < c) return i;
      if (i > from && mid > c) over = i;
    }
    return over;
  }
  function start(row: HTMLLIElement | null, pointer: number, y: number, i: number) {
    measure(y);
    try {
      row?.setPointerCapture(pointer);
    } catch {
      // The finger already lifted: nothing to drag.
      return;
    }
    setDrag({ from: i, over: i, dy: 0 });
  }
  function down(e: ReactPointerEvent<HTMLElement>, i: number, grip: boolean) {
    if (disabled || drag || e.button > 0) return;
    if ((e.target as HTMLElement).closest(".answer-order-move")) return;
    // A finger holds a row first, so a swipe still scrolls the chat; the grip goes at once.
    const row = e.currentTarget.closest("li");
    const { pointerId, clientY } = e;
    if (e.pointerType === "touch" && !grip) {
      hold.current = window.setTimeout(() => start(row, pointerId, clientY, i), 300);
      return;
    }
    e.preventDefault();
    start(row, pointerId, clientY, i);
  }
  const cancelHold = () => {
    if (hold.current) window.clearTimeout(hold.current);
    hold.current = null;
  };
  function moveTo(e: ReactPointerEvent<HTMLElement>) {
    if (!drag || drag.settling !== undefined || !geo.current) {
      cancelHold();
      return;
    }
    const dy = e.clientY - geo.current.y0;
    setDrag({ ...drag, dy, over: overAt(drag.from, dy) });
  }
  function drop() {
    cancelHold();
    const g = geo.current;
    if (!drag || !g || drag.settling !== undefined) return;
    const { from, over } = drag;
    if (from === over || calm()) {
      setDrag(null);
      if (from !== over) commit(from, over);
      return;
    }
    // Into the open place, then the order changes under it.
    const target = from < over ? g.tops[over] + g.hs[over] - g.hs[from] : g.tops[over];
    setDrag({ ...drag, settling: target - g.tops[from] });
    window.setTimeout(() => {
      setDrag(null);
      commit(from, over);
    }, MOVE_MS);
  }

  function rowStyle(i: number): CSSProperties | undefined {
    if (!drag || !geo.current) return undefined;
    const { from, over, dy, settling } = drag;
    const shift = geo.current.hs[from] + geo.current.gap;
    if (i === from) {
      return settling !== undefined
        ? { transform: `translateY(${settling}px)`, transition: `transform ${MOVE_MS}ms ease` }
        : { transform: `translateY(${dy}px)`, transition: "none" };
    }
    const by = from < over && i > from && i <= over ? -shift : from > over && i >= over && i < from ? shift : 0;
    return { transform: by ? `translateY(${by}px)` : undefined, transition: calm() ? "none" : `transform ${MOVE_MS}ms ease` };
  }

  function gripKeys(e: KeyboardEvent<HTMLButtonElement>, i: number) {
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    e.preventDefault();
    commit(i, i + (e.key === "ArrowUp" ? -1 : 1));
  }

  return (
    <>
      <ol className={"answer-order" + (drag ? " is-dragging" : "")} aria-label={field.label}>
        {items.map((it, i) => (
          <li
            key={it}
            ref={(el) => {
              if (el) rows.current.set(it, el);
              else rows.current.delete(it);
            }}
            className={"answer-order-row" + (drag?.from === i ? " is-lifted" : "")}
            style={rowStyle(i)}
            onPointerDown={(e) => down(e, i, false)}
            onPointerMove={moveTo}
            onPointerUp={drop}
            onPointerCancel={() => {
              cancelHold();
              if (drag?.settling === undefined) setDrag(null);
            }}
          >
            <span className="answer-order-n">{i + 1}</span>
            <span className="answer-order-text">{it}</span>
            <span className="answer-order-move">
              <button type="button" aria-label={t("picker.moveUp", { item: it })} disabled={disabled || i === 0} onClick={() => commit(i, i - 1)}>
                <ChevronUp size={14} />
              </button>
              <button type="button" aria-label={t("picker.moveDown", { item: it })} disabled={disabled || i === items.length - 1} onClick={() => commit(i, i + 1)}>
                <ChevronDown size={14} />
              </button>
            </span>
            <button
              type="button"
              className="answer-order-grip"
              aria-label={t("picker.dragItem", { item: it })}
              disabled={disabled}
              onPointerDown={(e) => {
                e.stopPropagation();
                down(e, i, true);
              }}
              onKeyDown={(e) => gripKeys(e, i)}
            >
              <GripVertical size={16} />
            </button>
          </li>
        ))}
      </ol>
      <p className="answer-say">{t("picker.orderHint")}</p>
    </>
  );
}

// ── Files ─────────────────────────────────────────────────────────────

const base = (p: string) => p.split("/").pop() || p;

/**
 * Files, uploaded the way an answer's attachments are (uploadAnswerFiles,
 * 100MB each) and shown with the same FileChip. The answer is each file's
 * path, one per line.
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
    freePreview(files.find((f) => f.id === id)?.preview);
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
            <FileChip key={f.id} name={f.name} path={f.path} size={f.size} onOpen={onOpen ? () => onOpen(f.path) : undefined} onRemove={disabled ? undefined : () => remove(f.id)} />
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
 * A folder on this Mac, as an absolute path: the group folder's FolderPick.
 * A desktop opens Finder's window, titled with the field's label; a phone,
 * which cannot, types the path.
 */
export function FolderField({
  field,
  id,
  value,
  onChange,
}: {
  field: ChoiceField;
  id: string;
  value: string;
  onChange: (next: string) => void;
}) {
  const t = useT();
  return (
    <>
      <FolderPick id={id} path={value} onPick={() => api.pickFolder(field.label)} onChange={onChange} />
      <p className="answer-say">{t("picker.folderPath")}</p>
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
 * Bots (and groups, when asked) picked the way a mention is: the composer's
 * MentionMenu under the box (faces, the lead's star, groups after), the
 * picks as MentionChip and GroupChip. Arrows and Enter pick; Backspace on
 * an empty box takes the last one off. The answer is `id (name)` each,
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
  const [active, setActive] = useState(0);
  const has = (id: string) => picks.some((p) => p.id === id);
  const w = q.trim().toLowerCase();
  // What is picked is a chip, so the list offers the rest.
  const bots = agents.filter((a) => !has(a.id) && (!w || (a.name || a.id).toLowerCase().includes(w)));
  const shownGroups = field.groups ? groups.filter((g) => !has(g.id) && (!w || g.name.toLowerCase().includes(w))) : [];
  const total = bots.length + shownGroups.length;

  function pick(p: Pick) {
    onChange(writeBots(field.many ? [...picks, p] : [p]));
    setQ("");
    setActive(0);
    if (!field.many) setOpen(false);
  }
  const unpick = (id: string) => onChange(writeBots(picks.filter((p) => p.id !== id)));

  function keys(e: KeyboardEvent<HTMLInputElement>) {
    if (e.nativeEvent.isComposing) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      setOpen(true);
      if (total) setActive((a) => (a + (e.key === "ArrowDown" ? 1 : total - 1)) % total);
    } else if (e.key === "Enter" && open && total) {
      e.preventDefault();
      const i = Math.min(active, total - 1);
      if (i < bots.length) pick({ id: bots[i].id, name: bots[i].name || bots[i].id, group: false });
      else {
        const g = shownGroups[i - bots.length];
        pick({ id: g.id, name: g.name, group: true });
      }
    } else if (e.key === "Escape" && open) {
      e.stopPropagation();
      setOpen(false);
    } else if (e.key === "Backspace" && !q && picks.length) {
      unpick(picks[picks.length - 1].id);
    }
  }

  return (
    <div className="answer-pick">
      <div className="answer-pickbox">
        {picks.map((p) => {
          const a = agents.find((x) => x.id === p.id);
          return (
            <span className="answer-picked" key={p.id}>
              {p.group ? <GroupChip id={p.id} name={p.name} /> : a ? <MentionChip agent={a} /> : <span className="mention-chip">{p.name}</span>}
              {disabled ? null : (
                <button type="button" className="answer-unpick" aria-label={t("picker.unpick", { name: p.name })} onClick={() => unpick(p.id)}>
                  ×
                </button>
              )}
            </span>
          );
        })}
        {field.many || !picks.length ? (
          <input
            value={q}
            disabled={disabled}
            placeholder={t("picker.botPh")}
            aria-label={field.label}
            aria-expanded={open}
            onFocus={() => setOpen(true)}
            onBlur={() => setOpen(false)}
            onChange={(e) => {
              setQ(e.target.value);
              setActive(0);
              setOpen(true);
            }}
            onKeyDown={keys}
          />
        ) : null}
      </div>
      {open && !disabled && total ? (
        <MentionMenu
          className="answer-menu"
          bots={bots}
          groups={shownGroups as Group[]}
          active={Math.min(active, total - 1)}
          onPick={(a) => pick({ id: a.id, name: a.name || a.id, group: false })}
          onPickGroup={(g) => pick({ id: g.id, name: g.name, group: true })}
        />
      ) : null}
    </div>
  );
}

// ── Many options: the select sheet ────────────────────────────────────

/** Options past this many open in the app's searchable SelectSheet, not as rows. */
export const SEARCH_OVER = 6;

/**
 * A question's options when there are many: the picks as chips (× takes one
 * off), and a field that counts them and opens the app's SelectSheet with
 * its search (several may be checked when the question takes several).
 */
export function OptionPick({
  options,
  selected,
  multi,
  disabled,
  label,
  typeable,
  onToggle,
  onRemove,
  onPickMany,
  pictures,
}: {
  options: ChoiceOption[];
  selected: string[];
  multi?: boolean;
  disabled?: boolean;
  label: string;
  /** The card has its own field to type an answer in. */
  typeable?: boolean;
  onToggle: (id: string) => void;
  /** Takes one pick off: a chip's ×, and (each in turn) the sheet's 모두 지우기. */
  onRemove: (id: string) => void;
  /** Sets every pick at once: the sheet's 모두 선택 (several). */
  onPickMany?: (ids: string[]) => void;
  /** The question's pictures, which the sheet covers: it shows them itself. */
  pictures?: SheetPicturesOf;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const short = shortLabels(options);
  const views = options.map((o, i) => ({ o, view: optionView(o, i, short) }));
  const chosen = views.filter(({ o }) => selected.includes(o.id));
  return (
    <div className="answer-combo">
      {chosen.length ? (
        <div className="answer-chips">
          {chosen.map(({ o, view }) => {
            const name = view.title || view.badge;
            return (
              <span className="answer-chip" key={o.id}>
                <span className="choice-badge">{view.badge}</span>
                {view.title ? <span className="answer-chip-name">{view.title}</span> : null}
                {disabled ? null : (
                  <button
                    type="button"
                    className="answer-chip-x"
                    aria-label={t("picker.unpick", { name })}
                    title={t("picker.unpick", { name })}
                    onClick={() => onRemove(o.id)}
                  >
                    <X size={12} />
                  </button>
                )}
              </span>
            );
          })}
        </div>
      ) : null}
      <button
        type="button"
        className="select-trigger answer-trigger"
        aria-haspopup="listbox"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => setOpen(true)}
      >
        <span className={"answer-trigger-value" + (chosen.length ? "" : " is-empty")}>
          {chosen.length
            ? t("picker.pickedOf", { total: options.length, count: chosen.length })
            : t("picker.optionsPh", { count: options.length })}
        </span>
        <ChevronDown size={14} />
      </button>
      <SelectSheet
        open={open}
        title={label}
        choice
        multi={multi}
        typeable={typeable}
        picked={selected}
        value={selected[0] ?? ""}
        options={views.map(({ o, view }) => ({
          value: o.id,
          label: view.title,
          badge: view.badge,
          desc: view.sub ?? undefined,
          recommended: o.recommended,
          exclusive: o.exclusive,
        }))}
        onChange={onToggle}
        onClear={() => selected.forEach(onRemove)}
        onPickMany={onPickMany}
        pictures={pictures}
        onClose={() => setOpen(false)}
      />
      {/* Several: the card's own line above already says so. */}
      {multi ? null : <p className="answer-say">{t("picker.oneOption")}</p>}
    </div>
  );
}
