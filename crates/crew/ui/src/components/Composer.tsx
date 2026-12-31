import { forwardRef, useEffect, useImperativeHandle, useMemo, useReducer, useRef, useState } from "react";
import type { AgentInfo, EditResult, Group, Kind, Skill, SkillUse } from "../types";
import { api } from "../api";
import { useT } from "../LocaleContext";
import { fileAttrs } from "../fileMenu";
import { useBotLabel, useLabelGroups } from "../BotLabelContext";
import { mediaKind } from "../markdown";
import { knownFileSrc } from "../transport";
import { linkEl, linkPieces, pasteLinks, piecesNodes } from "../inputLinks";
import { heardSkills, SKILL_MARK, unmarkSkills, type SkillBodyOf } from "../skillLine";
import { SkillBody, SkillChip } from "./SkillChip";
import { pasteAttaches, pastedText, pasteName, secretInPaste } from "../longPaste";
import { readClipboard } from "../clipboard";
import { PasteChip } from "./PasteChip";
import { useInputLinkTip } from "./InputLinkTip";
import { groupCandidates, mentionIds } from "../mentions";
import { sendSteers, steerFor, type Delivery, type Steer } from "../deliveryPref";
import { composerAfterSend } from "../sendGate";
import { stepQueuePick } from "../queuePick";
import { MAX_REPLIES, oneLine, PICTURE_FROM, pictureQuote, previewAttach, sameReply, withReply, type ReplyTarget } from "../reply";
import { closePreview, openPreview, previewClosesOnSend, previewMark, usePreviewChip, usePreviewNote, usePreviewRegions, usePreviewSlot } from "../previewNote";
import { regionNote, saveMarks, splitRegionNote, type PictureMarks } from "../pictureRegions";
import { PictureQuote } from "./PictureQuote";
import { caretClientPoint, type CaretPoint } from "../caretPoint";
import { droppedAttaches, type PathKind } from "../dropAttach";
import { ReplyQuote, namedQuotes, quoteFrom } from "./ReplyQuote";
import { ForwardLabel } from "./Forward";
import { sameForward, type Forward } from "../forward";
import { isWeb, uploadFailure, webUpload } from "../web";
import { readFileData } from "../fileData";
import { thumbSrc } from "../answerFiles";
import { fileExt, FILE_DROP } from "../answerFiles";
import { enterAction, enterBreaksLine, enterHint, useEnterBreaksLine } from "../composerEnter";
import { fitInput, focusWentToCard, foldInput } from "../composerFit";
import { GroupChip, MentionChip } from "./MentionChip";
import { isPutAway, putAway, type Suggestion } from "../nextSay";
import { MentionMenu } from "./MentionMenu";
import {
  appendEditorText,
  caretTextContext,
  insertChip,
  isEditorEmpty,
  clearLeftovers,
  mentionBefore,
  mentionCandidates,
  renderChip,
  serializeEditor,
  typedHandle,
  type MentionQuery,
} from "./mentionEditor";
import { ArrowUp, CircleDot, Folder, Paperclip, PenLine, Plus, StopSquare, X } from "../icons";
import { DrawPad } from "./DrawPad";
import { AttachPhotos, type AttachPhoto } from "./AttachPhotos";
import { ChipRow } from "./ChipRow";

export type ComposerHandle = {
  focus: () => void;
  attach: () => void;
  /** Attaches files already on the Mac, by their paths. */
  attachPaths: (paths: string[]) => void;
  /**
   * `focus: false` leaves the caret where it is. Type-to-quote focuses on
   * keydown, before the browser inserts that key, and a later move would drop
   * or repeat the first jamo.
   */
  replyTo: (target: ReplyTarget, opts?: { focus?: boolean }) => void;
  /** Adds forwarded messages to the draft of chat `key` (`agent:<id>`), which may not be open yet. */
  forward: (key: string, list: Forward[]) => void;
  /**
   * Add the words that go with the quote just taken, once. Does not send, and
   * does not drop what is there. Nothing is added when that quote was refused.
   */
  appendText: (extra: string) => void;
  /**
   * Change a message still waiting for the bot. `text` is a marked line and
   * `skills` carries the text of each pick in it.
   */
  edit: (messageId: string, text: string, replies: ReplyTarget[], skills?: SkillUse[], forwards?: Forward[]) => void;
};

type Props = {
  agents: AgentInfo[];
  selected: string | null;
  selectedKind: Kind;
  /** Bumps each time a chat is opened, including the one already on screen. */
  focusNonce?: number;
  placeholder: string;
  /** False when the daemon did not take the message. The draft comes back. */
  onSend: (raw: string, steer: Steer, skills?: SkillUse[]) => Promise<boolean>;
  onEdit?: (messageId: string, raw: string, skills?: SkillUse[]) => Promise<EditResult>;
  /** User lines still waiting, oldest first. */
  waitingIds?: string[];
  /** The waiting line ArrowUp is on, if any. */
  queuePick?: string | null;
  onQueuePick?: (id: string | null) => void;
  /**
   * Enter in the empty box while lines wait, with the picked line (null for
   * none). True when it did something, so the key is spent.
   */
  onWaitingEnter?: (pick: string | null) => boolean;
  busy?: boolean;
  /** The bot is mid-turn, so a message can stop it and go now instead of waiting. */
  canSteer?: boolean;
  /** Whether the bot's reply is coming out as of now: the setting does not cut into it. */
  replyFlowing?: () => boolean;
  /** The bot answered and only watches background work: a send waits for it. */
  watching?: boolean;
  /** The bot is compacting its session: the setting does not cut into it. */
  compacting?: boolean;
  /** A subagent of the bot is running: the setting does not cut into it. */
  delegating?: boolean;
  /** Queue waits behind a working bot. Interrupt cuts in on a normal send. */
  delivery?: Delivery;
  onStop?: () => void;
  onOpenSkills?: () => void;
  onJump?: (id: string) => void;
  /** Bots whose composer still holds unsent text, files, or a reply. */
  onDrafts?: (ids: string[]) => void;
  /** Caret while a prompt is being typed. Null when the field is idle. */
  onCaret?: (point: CaretPoint | null) => void;
  /**
   * What to offer as the next message: a faint line with Tab on a computer, a
   * chip on a phone. The window leaves it null while the bot works, a card is
   * open, or the setting is off.
   */
  suggest?: Suggestion | null;
};

type Mention = { start: number; query: string };

type Draft = { html: string; attaches: Attach[]; replies: ReplyTarget[]; forwards: Forward[] };

/** A waiting message open in the editor, and what was typed before it. */
type Editing = { id: string; text: string; was: Draft };

type Attach = {
  id: string;
  name: string;
  path: string;
  image: boolean;
  media?: "video" | "audio";
  preview?: string;
  /** A folder dropped from Finder, at its own path. */
  dir?: boolean;
  /** Boxes drawn on the picture. `note` is what goes with it, once their copy is saved. */
  marks?: PictureMarks & { note?: string };
  /** A long paste: its text. `path` is empty until it is saved. */
  pasted?: string;
};

export const Composer = forwardRef<ComposerHandle, Props>(function Composer({
  agents,
  selected,
  selectedKind,
  focusNonce = 0,
  placeholder,
  onSend,
  onEdit,
  waitingIds = [],
  queuePick = null,
  onQueuePick,
  onWaitingEnter,
  busy = false,
  canSteer = false,
  replyFlowing,
  watching = false,
  compacting = false,
  delegating = false,
  delivery = "interrupt",
  onStop,
  onOpenSkills,
  onJump,
  onDrafts,
  onCaret,
  suggest = null,
}, ref) {
  const t = useT();
  // A picture preview is open over the chat: the bar asks for a note about it.
  const previewNote = usePreviewNote();
  const previewRegions = usePreviewRegions();
  const previewChip = usePreviewChip();
  const previewSlot = usePreviewSlot();
  const labelOf = useBotLabel();
  const groups = useLabelGroups();
  const inputRef = useRef<HTMLDivElement>(null);
  const linkTip = useInputLinkTip(inputRef);
  const composing = useRef(false);
  // A tall draft sits at one line while the user answers a question card.
  const restingRef = useRef(false);
  const cardPress = useRef(false);
  const [resting, setResting] = useState(false);
  // Return breaks the line on a phone; its keyboard says so.
  const phoneEnter = useEnterBreaksLine();
  const [mention, setMention] = useState<MentionQuery | null>(null);
  const [mentionIdx, setMentionIdx] = useState(0);
  const [empty, setEmpty] = useState(true);
  // What Esc put away is kept by chat (`nextSay`); this draws the box again.
  const [, redraw] = useReducer((n: number) => n + 1, 0);
  // A message just went to this chat, and the bot is not at work on it yet:
  // what was offered then is not offered again until it is.
  const [spent, setSpent] = useState<{ chat: string; reply: string | null } | null>(null);
  const sendingRef = useRef(false);
  const [slash, setSlash] = useState<Mention | null>(null);
  const [slashIdx, setSlashIdx] = useState(0);
  // The chip in the box whose text is being read.
  const [openSkill, setOpenSkill] = useState<HTMLElement | null>(null);
  // Whose list it is goes with it: another chat's is never offered here.
  const [fetched, setSkills] = useState<{ bot: string | null; list: Skill[] }>({ bot: null, list: [] });
  const skills = useMemo(() => (fetched.bot === selected ? fetched.list : []), [fetched, selected]);
  const [attaches, setAttaches] = useState<Attach[]>([]);
  const [drawing, setDrawing] = useState(false);
  const [plusOpen, setPlusOpen] = useState(false);
  const [plusSkills, setPlusSkills] = useState(false);
  // The quotes picked for this message, in order.
  const [replies, setReplies] = useState<ReplyTarget[]>([]);
  // A quote past the limit was asked for: say why it was not added.
  const [quoteFull, setQuoteFull] = useState(false);
  const quoteRefused = useRef(false);
  // Once there is room again the notice is done with, however the room came.
  useEffect(() => {
    if (replies.length < MAX_REPLIES) setQuoteFull(false);
  }, [replies]);
  // Messages forwarded to this chat, to go with what is written here.
  const [forwards, setForwards] = useState<Forward[]>([]);
  const [editing, setEditing] = useState<Editing | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const plusRef = useRef<HTMLDivElement>(null);
  const pendingSteer = useRef(false);
  /** The next paste was asked for as plain words (⌘⇧V). */
  const plainPaste = useRef(false);
  const onDraftsRef = useRef(onDrafts);
  onDraftsRef.current = onDrafts;

  function focusEditor() {
    const el = inputRef.current;
    if (!el) return;
    el.focus();
    const sel = window.getSelection();
    if (!sel) return;
    const range = document.createRange();
    range.selectNodeContents(el);
    range.collapse(false);
    sel.removeAllRanges();
    sel.addRange(range);
  }

  useImperativeHandle(ref, () => ({
    focus: focusEditor,
    attachPaths(paths: string[]) {
      void attachAt(paths);
    },
    attach() {
      fileRef.current?.click();
    },
    replyTo(target: ReplyTarget, opts?: { focus?: boolean }) {
      // Read and written through the ref: two picks can come before a render.
      const cur = repliesRef.current;
      quoteRefused.current = false;
      if (!cur.some((quote) => sameReply(quote, target))) {
        if (cur.length >= MAX_REPLIES) {
          quoteRefused.current = true;
          setQuoteFull(true);
        } else {
          repliesRef.current = [...cur, target];
          setReplies(repliesRef.current);
        }
      }
      if (opts?.focus !== false) queueMicrotask(focusEditor);
    },
    forward(key: string, list: Forward[]) {
      const add = (cur: Forward[]) => [...cur, ...list.filter((f) => !cur.some((was) => sameForward(was, f)))];
      if (key === prevKey.current) {
        forwardsRef.current = add(forwardsRef.current);
        setForwards(forwardsRef.current);
      } else {
        // The chat is not open yet: it takes them with the rest of its draft.
        const draft = drafts.current.get(key) ?? { html: "", attaches: [], replies: [], forwards: [] };
        drafts.current.set(key, { ...draft, forwards: add(draft.forwards) });
      }
      queueMicrotask(focusEditor);
    },
    appendText(extra: string) {
      const el = inputRef.current;
      if (!el || quoteRefused.current) return;
      if (serializeEditor(el).includes(extra)) {
        queueMicrotask(focusEditor);
        return;
      }
      appendEditorText(el, extra);
      refreshEmpty();
      fit();
      queueMicrotask(focusEditor);
    },
    edit(id: string, text: string, targets: ReplyTarget[], skills?: SkillUse[], carried: Forward[] = []) {
      const el = inputRef.current;
      if (!el) return;
      if (editingRef.current) for (const a of attachRef.current) revokePreview(a);
      const was = editingRef.current?.was ?? {
        html: isEditorEmpty(el) ? "" : el.innerHTML,
        attaches: attachRef.current,
        replies: repliesRef.current,
        forwards: forwardsRef.current,
      };
      fillEditor(el, text, skills);
      setAttaches([]);
      setReplies(targets);
      setForwards(carried);
      setEditing({ id, text, was });
      setMention(null);
      setSlash(null);
      refreshEmpty();
      fit();
      queueMicrotask(focusEditor);
    },
  }));

  const { bots: matches, near: mentionNear, nests: mentionNests } = useMemo(
    () =>
      mention?.sigil === "@"
        ? mentionCandidates(agents, groups, mention.query, selectedKind === "agent" ? selected : null)
        : { bots: [], near: 0, nests: [] },
    [agents, groups, mention, selected, selectedKind],
  );
  const groupMatches = useMemo(
    () => (mention?.sigil === "#" ? groupCandidates(groups, mention.query) : []),
    [groups, mention],
  );
  const menuCount = matches.length + groupMatches.length;

  const skillMatches = useMemo(() => {
    if (!slash) return [];
    const q = slash.query.toLowerCase();
    return skills
      .filter((s) => !q || s.name.toLowerCase().includes(q))
      .slice(0, 8);
  }, [skills, slash]);

  // Refetched whenever a `/` menu opens, so a skill written in Settings shows up
  // without a restart.
  const slashOpening = !!slash;
  useEffect(() => {
    if (!slashOpening && !plusSkills) return;
    const bot = selected;
    void api
      .listSkills(bot ?? undefined)
      .then((list) => setSkills({ bot, list }))
      .catch(() => setSkills({ bot, list: [] }));
  }, [slashOpening, plusSkills, selected]);

  function closePlus() {
    setPlusOpen(false);
    setPlusSkills(false);
  }

  useEffect(() => {
    if (!plusOpen) return;
    function onDoc(e: MouseEvent) {
      if (!plusRef.current?.contains(e.target as Node)) closePlus();
    }
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        closePlus();
      }
    }
    document.addEventListener("mousedown", onDoc);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDoc);
      document.removeEventListener("keydown", onKey);
    };
  }, [plusOpen]);

  function fit() {
    const el = inputRef.current;
    if (!el) return;
    // Growing now would cover the card again. The draft is still in the field.
    if (restingRef.current) {
      foldInput(el);
      return;
    }
    fitInput(el);
  }

  // Folding on the press would move the option out from under the finger,
  // because the tall field grows up and shrinking it moves the card. The click
  // answers first; the field sits down after. A key moving focus has no press.
  useEffect(() => {
    function rest() {
      restingRef.current = true;
      setResting(true);
      const el = inputRef.current;
      if (!el) return;
      el.classList.add("is-resting");
      foldInput(el);
      // The phone keyboard stays up while this field keeps focus, and covers the card.
      if (document.activeElement === el) el.blur();
    }
    function wake() {
      if (!restingRef.current) return;
      restingRef.current = false;
      setResting(false);
      const el = inputRef.current;
      if (!el) return;
      el.classList.remove("is-resting");
      fitInput(el);
    }
    function onPointerDown(e: PointerEvent) {
      if (focusWentToCard(e.target)) cardPress.current = true;
    }
    function onFocusIn(e: FocusEvent) {
      const t = e.target;
      if (!(t instanceof Element)) return;
      if (t === inputRef.current || (inputRef.current && t.closest(".composer-input") === inputRef.current)) {
        cardPress.current = false;
        wake();
        return;
      }
      if (focusWentToCard(t) && !cardPress.current) rest();
    }
    function onClick(e: MouseEvent) {
      const onCard = focusWentToCard(e.target);
      cardPress.current = false;
      if (onCard) rest();
    }
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("click", onClick);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("click", onClick);
    };
  }, []);

  function refreshEmpty() {
    const el = inputRef.current;
    // Not mid-composition: the IME's own nodes are not leftovers yet.
    if (el && !composing.current) clearLeftovers(el);
    setEmpty(!el || isEditorEmpty(el));
  }

  function takeSuggestion(text: string) {
    const el = inputRef.current;
    if (!el) return;
    el.textContent = text;
    const range = document.createRange();
    range.selectNodeContents(el);
    range.collapse(false);
    const sel = window.getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
    el.focus();
    refreshEmpty();
    fit();
  }

  function scanMention() {
    if (composing.current) return;
    const ctx = caretTextContext(inputRef.current);
    if (!ctx) {
      // An emptied field leaves the caret outside any text: no word to finish.
      setMention(null);
      setSlash(null);
      return;
    }
    const before = ctx.node.textContent?.slice(0, ctx.offset) ?? "";
    const slashM = before.match(/(^|[\s])\/(\S*)$/);
    if (slashM) {
      setSlash({
        start: before.length - slashM[2].length - 1,
        query: slashM[2],
      });
    } else {
      setSlash(null);
    }
    const m = mentionBefore(before);
    if (!m) {
      setMention(null);
      return;
    }
    setMention((prev) => {
      if (prev && prev.start === m.start && prev.query === m.query && prev.sigil === m.sigil) {
        return prev;
      }
      return m;
    });
  }

  function placeChip(make: () => HTMLElement): boolean {
    if (!insertChip(inputRef.current, make)) return false;
    setMention(null);
    refreshEmpty();
    fit();
    return true;
  }

  function pickMention(agent: AgentInfo) {
    placeChip(() => renderChip(<MentionChip agent={agent} label={labelOf(agent)} />));
  }

  function pickGroup(group: Group) {
    placeChip(() => renderChip(<GroupChip id={group.id} name={group.name} />));
  }

  /** The row the arrow keys are on, as a pick. */
  function pickActive(i: number) {
    const agent = matches[i];
    if (agent) return pickMention(agent);
    const group = groupMatches[i - matches.length] ?? groupMatches[0];
    if (group) return pickGroup(group);
    if (matches[0]) pickMention(matches[0]);
  }

  function pickSkill(skill: Skill) {
    const el = inputRef.current;
    if (!el) return;
    insertSkillChip(el, renderChip(<SkillChip name={skill.name} body={skill.body.trim()} />));
    setSlash(null);
    refreshEmpty();
    fit();
  }

  /** A file that could not be attached, as the line the attach row shows. */
  function uploadMessage(name: string, err: unknown): string {
    const why = uploadFailure(err);
    if (why === "tooLarge") return t("composer.uploadTooLarge", { name });
    if (why === "unreachable") return t("composer.uploadOffline", { name });
    if (why === "unpaired") return t("composer.uploadUnpaired", { name });
    return t("composer.uploadFailed", { name, error: why.error });
  }

  async function attachFiles(files: FileList | File[]) {
    const next: Attach[] = [];
    const failed: string[] = [];
    setUploadErrors([]);
    // Each file on its own: one too large does not drop the rest.
    for (const file of Array.from(files)) {
      try {
        const media = mediaKind(file.name, file.type) ?? undefined;
        const image = file.type.startsWith("image/") && !media;
        // A phone sends the file itself, not a base64 copy of it, so a
        // video off the camera roll does not sit in memory twice.
        const data = isWeb() ? null : await readFileData(file);
        const path =
          data === null ? await webUpload(file, file.name) : await api.saveUpload(file.name, data);
        const shown = image || media === "video";
        next.push({
          id: `${Date.now()}-${next.length}-${file.name}`,
          name: file.name,
          path,
          image,
          media,
          preview: !shown ? undefined : thumbSrc(file, image && data !== null ? path : null),
        });
      } catch (err) {
        failed.push(uploadMessage(file.name, err));
      }
    }
    setUploadErrors(failed);
    if (next.length) setAttaches((prev) => [...prev, ...next]);
    refreshEmpty();
    fit();
  }

  /** A long paste as an attachment. It shows at once and is saved behind that. */
  async function attachPaste(text: string) {
    const a: Attach = {
      id: `${Date.now()}-paste-${Math.random().toString(36).slice(2)}`,
      name: pasteName(t("composer.pasted"), text),
      path: "",
      image: false,
      pasted: text,
    };
    setUploadErrors([]);
    attachRef.current = [...attachRef.current, a];
    setAttaches((prev) => [...prev, a]);
    try {
      const path = await api.savePaste(text);
      swapAttach(a.id, { ...a, path });
    } catch (err) {
      const from = swapAttach(a.id, null);
      // Taken off, or already put in the box as words.
      if (!from) return;
      if (from !== "here") {
        // In a chat left since: its draft gets the words.
        const box = document.createElement("div");
        box.innerHTML = from.html;
        appendEditorText(box, text.replace(/\r\n?/g, "\n"));
        from.html = box.innerHTML;
        return;
      }
      appendPasted(text);
      const secret = secretInPaste(err);
      const why = uploadFailure(err);
      setUploadErrors([
        secret
          ? t("composer.pastedSecret", { name: secret })
          : t("composer.pastedFailed", { error: typeof why === "object" ? why.error : "" }).trim(),
      ]);
    }
  }

  /**
   * Changes an attachment, or takes it off (null), in the draft that holds it
   * by now: the box, a chat left since, or what an edit put aside.
   */
  function swapAttach(id: string, next: Attach | null): Draft | "here" | null {
    const swap = (list: Attach[]) => list.flatMap((a) => (a.id !== id ? [a] : next ? [next] : []));
    const holds = (list: Attach[]) => list.some((a) => a.id === id);
    if (holds(attachRef.current)) {
      attachRef.current = swap(attachRef.current);
      setAttaches(swap);
      return "here";
    }
    const aside = [...drafts.current.values(), ...(editingRef.current ? [editingRef.current.was] : [])];
    const draft = aside.find((d) => holds(d.attaches));
    if (!draft) return null;
    draft.attaches = swap(draft.attaches);
    return draft;
  }

  /** An attachment by its id, in whichever draft holds it by now. */
  function heldAttach(id: string): Attach | undefined {
    const aside = [...drafts.current.values(), ...(editingRef.current ? [editingRef.current.was] : [])];
    return [attachRef.current, ...aside.map((d) => d.attaches)].flat().find((a) => a.id === id);
  }

  function appendPasted(text: string) {
    const el = inputRef.current;
    if (!el) return;
    appendEditorText(el, text.replace(/\r\n?/g, "\n"));
    refreshEmpty();
    fit();
  }

  /** A picked skill's chip, put back into the box as the words it stands for. */
  function expandSkill(chip: HTMLElement) {
    setOpenSkill(null);
    if (!inputRef.current?.contains(chip)) return;
    const nodes = piecesNodes(linkPieces(chip.dataset.skillBody ?? ""));
    chip.replaceWith(...nodes);
    refreshEmpty();
    fit();
    focusEditor();
  }

  function expandPaste(a: Attach) {
    removeAttach(a.id);
    appendPasted(a.pasted ?? "");
    focusEditor();
  }

  function removeAttach(id: string) {
    setAttaches((prev) => {
      revokePreview(prev.find((a) => a.id === id));
      return prev.filter((a) => a.id !== id);
    });
    // The field may have been left with a `<br>` and the row's height; set
    // both again once the attachment is gone from the screen.
    requestAnimationFrame(() => {
      refreshEmpty();
      fit();
    });
  }

  // One editor serves every chat, so its text has to move aside when the chat does.
  // ponytail: in memory only — a draft dies with the window.
  const drafts = useRef(new Map<string, Draft>());
  const attachRef = useRef(attaches);
  attachRef.current = attaches;
  const repliesRef = useRef(replies);
  repliesRef.current = replies;
  const forwardsRef = useRef(forwards);
  forwardsRef.current = forwards;
  const editingRef = useRef(editing);
  editingRef.current = editing;

  /** The daemon refused the send. Put the draft back in the chat it left. */
  function restoreDraft(key: string, snapshot: Draft) {
    if (prevKey.current !== key) {
      // A switch already stored what was typed after this send.
      if (!drafts.current.has(key)) drafts.current.set(key, snapshot);
      return;
    }
    const el = inputRef.current;
    if (
      (el && !isEditorEmpty(el)) ||
      attachRef.current.length ||
      repliesRef.current.length ||
      forwardsRef.current.length
    )
      return;
    if (el) el.innerHTML = snapshot.html;
    forwardsRef.current = snapshot.forwards;
    setForwards(snapshot.forwards);
    attachRef.current = snapshot.attaches;
    repliesRef.current = snapshot.replies;
    drafts.current.set(key, snapshot);
    setAttaches(snapshot.attaches);
    setReplies(snapshot.replies);
    setMention(null);
    setSlash(null);
    refreshEmpty();
    fit();
  }

  /** Back to what was typed before the edit. */
  function putBack(was: Draft) {
    const el = inputRef.current;
    if (el) el.innerHTML = was.html;
    // Read before the next render by a chat switch.
    attachRef.current = was.attaches;
    repliesRef.current = was.replies;
    forwardsRef.current = was.forwards;
    setForwards(was.forwards);
    editingRef.current = null;
    setAttaches(was.attaches);
    setReplies(was.replies);
    setEditing(null);
    setMention(null);
    setSlash(null);
    refreshEmpty();
    fit();
  }

  /** Leave the edit; the message stays as it was. */
  function dropEdit() {
    const ed = editingRef.current;
    if (!ed) return;
    for (const a of attachRef.current) revokePreview(a);
    putBack(ed.was);
  }
  const onCaretRef = useRef(onCaret);
  onCaretRef.current = onCaret;
  const chatKey = selected ? `${selectedKind}:${selected}` : "";

  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    const publish = () => {
      const node = inputRef.current;
      if (!node || document.activeElement !== node || isEditorEmpty(node)) {
        onCaretRef.current?.(null);
        return;
      }
      const point = caretClientPoint(node);
      if (point) onCaretRef.current?.(point);
    };
    const blur = () => onCaretRef.current?.(null);
    const box = new ResizeObserver(publish);
    el.addEventListener("focus", publish);
    el.addEventListener("input", publish);
    el.addEventListener("keyup", publish);
    el.addEventListener("pointerup", publish);
    el.addEventListener("scroll", publish);
    el.addEventListener("blur", blur);
    document.addEventListener("selectionchange", publish);
    window.addEventListener("resize", publish);
    box.observe(el);
    return () => {
      el.removeEventListener("focus", publish);
      el.removeEventListener("input", publish);
      el.removeEventListener("keyup", publish);
      el.removeEventListener("pointerup", publish);
      el.removeEventListener("scroll", publish);
      el.removeEventListener("blur", blur);
      document.removeEventListener("selectionchange", publish);
      window.removeEventListener("resize", publish);
      box.disconnect();
      onCaretRef.current?.(null);
    };
  }, [chatKey]);
  const prevKey = useRef(chatKey);

  useEffect(() => {
    if (prevKey.current === chatKey) return;
    const from = prevKey.current;
    prevKey.current = chatKey;
    const el = inputRef.current;
    // Leaving the chat drops the edit, and the message stays as it was.
    dropEdit();
    if (from && el) {
      const held = attachRef.current;
      const heldReplies = repliesRef.current;
      const heldForwards = forwardsRef.current;
      if (isEditorEmpty(el) && !held.length && !heldReplies.length && !heldForwards.length) drafts.current.delete(from);
      else drafts.current.set(from, { html: el.innerHTML, attaches: held, replies: heldReplies, forwards: heldForwards });
    }
    const next = chatKey ? drafts.current.get(chatKey) : undefined;
    const nextAttaches = next?.attaches ?? [];
    const nextReplies = next?.replies ?? [];
    const nextForwards = next?.forwards ?? [];
    forwardsRef.current = nextForwards;
    setForwards(nextForwards);
    // The draft report below reads these before the next render.
    attachRef.current = nextAttaches;
    repliesRef.current = nextReplies;
    if (el) {
      el.innerHTML = next?.html ?? "";
      if (document.activeElement === el && !isEditorEmpty(el)) {
        const range = document.createRange();
        range.selectNodeContents(el);
        range.collapse(false);
        const sel = window.getSelection();
        sel?.removeAllRanges();
        sel?.addRange(range);
        onCaretRef.current?.(caretClientPoint(el));
      } else {
        onCaretRef.current?.(null);
      }
    }
    setAttaches(nextAttaches);
    setReplies(nextReplies);
    setQuoteFull(false);
    setMention(null);
    setSlash(null);
    setOpenSkill(null);
    closePlus();
    // The card the user was answering is this chat's. The next draft shows whole.
    if (restingRef.current) {
      restingRef.current = false;
      el?.classList.remove("is-resting");
      setResting(false);
    }
    refreshEmpty();
    fit();
  }, [chatKey]);

  /** Boxes drawn on, or taken off, a picture still in the box. */
  function markAttach(id: string, marks: PictureMarks) {
    const a = attachRef.current.find((x) => x.id === id);
    if (a) swapAttach(id, { ...a, marks: marks.regions.length ? marks : undefined });
  }

  /**
   * Saves the copy with an attachment's boxes on, for the send that waits for
   * it. A failure sends nothing and leaves the words, files and boxes.
   */
  const savingMarks = useRef(new Set<Attach["marks"]>());
  async function saveAttachMarks(a: Attach) {
    const marks = a.marks;
    if (!marks || savingMarks.current.has(marks)) return;
    savingMarks.current.add(marks);
    setUploadErrors([]);
    try {
      const note = await saveMarks(marks);
      // Boxes changed since: that send was for the ones before.
      if (heldAttach(a.id)?.marks === marks) swapAttach(a.id, { ...a, marks: { ...marks, note } });
      else {
        setSendAfter(null);
        pendingSteer.current = false;
      }
    } catch (err) {
      const why = err instanceof Error ? err.message : "save";
      void api.noteUiError(`picture region: ${why}`).catch(() => {});
      setSendAfter(null);
      pendingSteer.current = false;
      if (attachRef.current.some((x) => x.id === a.id)) setUploadErrors([t("composer.regionFailed", { name: a.name })]);
    } finally {
      savingMarks.current.delete(marks);
    }
  }

  // Send pressed while a paste is being saved: the pastes it waits for. It goes
  // once they are all saved, and not at all if one is gone from this box (it
  // failed, was taken off, or the chat changed: the swap above ran first).
  const [sendAfter, setSendAfter] = useState<string[] | null>(null);
  const formRef = useRef<HTMLFormElement>(null);
  useEffect(() => {
    if (!sendAfter) return;
    const waits = attachRef.current.filter((a) => sendAfter.includes(a.id));
    const gone = waits.length < sendAfter.length;
    if (!gone && !waits.every(attachReady)) return;
    setSendAfter(null);
    if (gone) pendingSteer.current = false;
    else formRef.current?.requestSubmit();
  }, [sendAfter, attaches, chatKey]);

  // The draft swap above runs first. The value from mount is the restored
  // chat, which must not take the caret until someone opens one.
  const focusSeen = useRef<number | null>(null);
  useEffect(() => {
    if (focusSeen.current === null) {
      focusSeen.current = focusNonce;
      return;
    }
    if (focusSeen.current === focusNonce) return;
    focusSeen.current = focusNonce;
    focusEditor();
  }, [focusNonce]);

  useEffect(() => {
    const ids = new Set<string>();
    for (const key of drafts.current.keys()) {
      if (!key.startsWith("agent:")) continue;
      const id = key.slice("agent:".length);
      if (id) ids.add(id);
    }
    if (selectedKind === "agent" && selected) {
      const el = inputRef.current;
      const live =
        (!!el && !isEditorEmpty(el)) ||
        attachRef.current.length > 0 ||
        repliesRef.current.length > 0 ||
        forwardsRef.current.length > 0;
      if (live) ids.add(selected);
      else ids.delete(selected);
    }
    onDraftsRef.current?.([...ids].sort());
  }, [attaches, replies, forwards, empty, editing, chatKey, selected, selectedKind]);

  useEffect(() => {
    fit();
  }, [placeholder]);

  // A dialog over the chat keeps its focus. A drop is not for the field under it.
  const dialogOpen = () => !!document.querySelector(".modal.open, [aria-modal='true']");
  const [dropHover, setDropHover] = useState(false);
  const [uploadErrors, setUploadErrors] = useState<string[]>([]);
  const dropRef = useRef<(paths: string[]) => void>(() => {});
  dropRef.current = (paths) => {
    if (dialogOpen() || !paths.length) return;
    void attachAt(paths);
  };

  /** Attaches what is at `paths` where it sits. */
  async function attachAt(paths: string[]) {
    const kinds: PathKind[] = await api.pathKinds(paths).catch(() => []);
    const have = attachRef.current.map((a) => a.path);
    const stamp = Date.now();
    const next: Attach[] = droppedAttaches(paths, kinds, have).map((d, i) => ({
      ...d,
      id: `${stamp}-drop-${i}-${d.name}`,
      // `d.path` is where the file sits. `%20` in that name is not a space.
      preview: d.image || d.media === "video" ? knownFileSrc(d.path) : undefined,
    }));
    if (!next.length) return;
    setAttaches((prev) => [...prev, ...next]);
    refreshEmpty();
    fit();
    inputRef.current?.focus();
  }

  // The window takes a file dropped from Finder before the page sees it, and
  // hands over where it is. It is attached at that path, not copied, so the
  // bot reads it where it sits. While one is dragged over the window the
  // field shows it takes it.
  useEffect(() => {
    // A phone has no Finder to drop from; it attaches with the file picker.
    if (isWeb()) return;
    let off: (() => void) | undefined;
    let gone = false;
    void (async () => {
      try {
        const { getCurrentWebview } = await import("@tauri-apps/api/webview");
        const unlisten = await getCurrentWebview().onDragDropEvent((e) => {
          const p = e.payload;
          if (p.type === "enter") setDropHover(p.paths.length > 0 && !dialogOpen());
          else if (p.type === "leave") setDropHover(false);
          else if (p.type === "drop") {
            setDropHover(false);
            // Over a question card that takes files, they go there.
            const ratio = window.devicePixelRatio || 1;
            const over = document
              .elementFromPoint(p.position.x / ratio, p.position.y / ratio)
              ?.closest("[data-file-drop]");
            if (over) {
              over.dispatchEvent(new CustomEvent(FILE_DROP, { detail: p.paths, bubbles: true }));
              return;
            }
            dropRef.current(p.paths);
          }
        });
        if (gone) unlisten();
        else off = unlisten;
      } catch {
        /* browser preview */
      }
    })();
    return () => {
      gone = true;
      off?.();
    };
  }, []);

  useEffect(() => {
    setMentionIdx(0);
  }, [mention?.start, mention?.query, mention?.sigil]);

  useEffect(() => {
    if (mentionIdx >= menuCount) setMentionIdx(0);
  }, [mentionIdx, menuCount]);

  // The bot working again is the answer the sent suggestion was waiting for.
  useEffect(() => {
    if (busy || watching) setSpent((was) => (was?.chat === chatKey ? null : was));
  }, [busy, watching, chatKey]);
  // A newer reply's is not the one that was sent. A frequent line of the
  // user's has no reply to tell it by, so it waits for the bot.
  const justSent = !!suggest && spent?.chat === chatKey && (suggest.reply === null || suggest.reply === spent.reply);

  // Offered on an empty box only: the first typed letter takes it away.
  const offered =
    suggest && empty && !isPutAway(chatKey, suggest) && !justSent && !previewNote && !previewRegions && !editing && !replies.length && !forwards.length && attaches.length === 0 && !busy && !watching && !drawing
      ? suggest.text
      : null;

  const mentionOpen = !!mention && menuCount > 0;
  const slashOpen = !!slash && skillMatches.length > 0;
  const photos = attaches.filter((a) => a.preview && (a.image || a.media === "video"));
  const files = attaches.filter((a) => !a.preview || (!a.image && a.media !== "video"));

  const chips = replies.length > 0 || forwards.length > 0 || files.length > 0;
  const named = namedQuotes(replies.map((quote) => quote.from));

  const submit = async () => {
    const el = inputRef.current;
    if (!el) return;
    const shortcut = pendingSteer.current;
    const steer = steerFor(
      shortcut,
      sendSteers(shortcut, delivery, canSteer, watching, replyFlowing?.(), compacting, delegating),
    );
    pendingSteer.current = false;
    const text = mentionIds(serializeEditor(el).trim(), agents, groups);
    const files = attaches.map(attachMarkdown).filter(Boolean);
    let raw = [text, files.join("\n")].filter(Boolean).join("\n\n");
    // An empty box with a suggestion sends the suggestion. Boxes on the open
    // picture go instead, even when the whole-picture note was left empty.
    if (!raw.trim() && !forwards.length && !(previewMark()?.regions.length)) {
      if (!offered) return;
      raw = offered;
    }
    // A note typed under an open picture is about that picture. An image
    // file or a web picture goes with the note, the same way a file the user
    // attached does. A video, a sound, or a name with no path stays a quote.
    const looking = openPreview();
    const chips = Array.from(el.querySelectorAll<HTMLElement>("[data-skill]"), (chip) => chip.dataset.skillBody);
    const bodyOf: SkillBodyOf = (_, nth) => chips[nth];
    // A line the bot runs as a command takes no picture quote or note.
    const command = heardSkills(raw, bodyOf).startsWith("/");
    if (editing) {
      raw = withReply(raw, replies, looking, true, "", markedQuotes(attaches), forwards);
      const { id, was } = editing;
      const sent = sendLine(raw, bodyOf);
      const result = await onEdit?.(id, sent.text, ...sent.picks);
      // Dropped, or another edit opened, while this one saved.
      if (editingRef.current !== editing) return;
      if (result === "saved") {
        for (const a of attachRef.current) revokePreview(a);
        putBack(was);
      } else if (result === "gone") {
        // It went out first. The edit stays to send as a new message, with
        // what was typed before it after it.
        if (was.html) el.insertAdjacentHTML("beforeend", `<div>${was.html}</div>`);
        setAttaches([...attachRef.current, ...was.attaches]);
        const now = repliesRef.current;
        const before = was.replies.filter((quote) => !now.some((q) => sameReply(q, quote)));
        // The message's own quotes all stay: boxes on its pictures can take it past the limit.
        setReplies([...now, ...before.slice(0, Math.max(0, MAX_REPLIES - now.length))]);
        const sending = forwardsRef.current;
        setForwards([...sending, ...was.forwards.filter((f) => !sending.some((q) => sameForward(q, f)))]);
        setEditing(null);
        refreshEmpty();
        fit();
      }
      return;
    }
    // Boxes drawn on the open picture go with the note: their pixels, and
    // a copy that has them drawn on. Saving that copy is part of sending.
    // A failure leaves the note in the bar and the picture open.
    let note = "";
    if (looking && !command) {
      const mark = previewMark();
      if (mark && mark.regions.length) {
        // Boxes on a picture there is no room to quote: keep the draft.
        const picked = replies.some((q) => q.from === PICTURE_FROM && (q.refs ?? [q.text]).includes(looking.ref));
        if (!picked && replies.length >= MAX_REPLIES) {
          setQuoteFull(true);
          return;
        }
        try {
          note = regionNote(mark.width, mark.height, mark.regions, await mark.save());
        } catch (err) {
          const why = err instanceof Error ? err.message : "save";
          void api.noteUiError(`picture region: ${why}`).catch(() => {});
          return;
        }
      }
      // Not a draft chip. A refused send puts the typed draft back without
      // this picture, and editing a sent note does not add it a second time.
      const extra = previewAttach(looking, attaches.map((a) => a.path));
      if (extra) raw = [raw, attachMarkdown({ name: extra.name, path: extra.path, image: true })].filter(Boolean).join("\n\n");
    }
    raw = withReply(raw, replies, command ? null : looking, false, note, markedQuotes(attaches), forwards);
    const sent = sendLine(raw, bodyOf);
    const key = chatKey;
    const snapshot: Draft = {
      html: el.innerHTML,
      attaches: attachRef.current,
      replies: repliesRef.current,
      forwards: forwardsRef.current,
    };
    el.innerHTML = "";
    drafts.current.delete(key);
    if (!busy && !watching) setSpent({ chat: key, reply: suggest?.reply ?? null });
    setMention(null);
    setAttaches([]);
    setUploadErrors([]);
    setReplies([]);
    setForwards([]);
    setEmpty(true);
    fit();
    let accepted = false;
    try {
      accepted = await onSend(sent.text, steer, ...sent.picks);
    } catch {
      accepted = false;
    }
    // Cleared before the daemon answered. Failure puts that draft back,
    // and the picture stays open. A taken send closes that picture.
    if (composerAfterSend(accepted, snapshot.html) === null) {
      if (previewClosesOnSend(accepted, looking)) closePreview();
      for (const a of snapshot.attaches) revokePreview(a);
      return;
    }
    setSpent(null);
    restoreDraft(key, snapshot);
  };

  return (
    <form
      ref={formRef}
      className="composer"
      onSubmit={async (e) => {
        e.preventDefault();
        // Enter held down or a second tap on send: one send at a time, so the
        // same words (a suggestion offered again on the emptied box, a note
        // being saved) never go out twice.
        if (sendingRef.current) return;
        const saving = attaches.filter((a) => !attachReady(a));
        if (saving.length) {
          setSendAfter(saving.map((a) => a.id));
          for (const a of saving) if (a.path) void saveAttachMarks(a);
          return;
        }
        sendingRef.current = true;
        try {
          await submit();
        } finally {
          sendingRef.current = false;
        }
      }}
    >
      <div
        className={
          "composer-box" +
          (attaches.length ? " has-attach" : "") +
          (replies.length || forwards.length || editing ? " has-reply" : "") +
          (chips ? " has-chips" : "") +
          (dropHover ? " is-drop" : "")
        }
      >
        {slashOpen ? (
          <div className="mention-menu" role="listbox">
            {skillMatches.map((s, i) => (
              <button
                key={s.name}
                type="button"
                role="option"
                aria-selected={i === slashIdx}
                className={"mention-item" + (i === slashIdx ? " active" : "")}
                onMouseDown={(e) => {
                  e.preventDefault();
                  pickSkill(s);
                }}
              >
                <span className="mention-name">/{s.name}</span>
                {s.about ? <span className="skill-about">{s.about}</span> : null}
              </button>
            ))}
          </div>
        ) : null}
        {linkTip}
        {mentionOpen ? (
          <MentionMenu
            bots={matches}
            groups={groupMatches}
            near={mentionNear}
            nests={mentionNests}
            active={mentionIdx}
            onPick={pickMention}
            onPickGroup={pickGroup}
          />
        ) : null}
        {editing ? (
          <div className="reply-bar is-editing">
            <button
              type="button"
              className="reply-bar-main"
              onClick={() => onJump?.(editing.id)}
            >
              <span className="reply-bar-who">{t("composer.editing")}</span>
              <span className="reply-bar-snippet">{oneLine(editing.text)}</span>
            </button>
            <button
              type="button"
              className="reply-bar-close"
              title={t("composer.editCancel")}
              aria-label={t("composer.editCancel")}
              onClick={dropEdit}
            >
              <X size={14} />
            </button>
          </div>
        ) : null}
        {quoteFull && replies.length >= MAX_REPLIES ? (
          <div className="attach-error" role="alert">
            <div className="attach-error-lines">
              <p>{t("composer.replyFull", { max: MAX_REPLIES })}</p>
            </div>
            <button
              type="button"
              className="reply-bar-close"
              title={t("common.close")}
              aria-label={t("common.close")}
              onClick={() => setQuoteFull(false)}
            >
              <X size={14} />
            </button>
          </div>
        ) : null}
        {uploadErrors.length ? (
          <div className="attach-error" role="alert">
            <div className="attach-error-lines">
              {uploadErrors.map((line, i) => (
                <p key={i}>{line}</p>
              ))}
            </div>
            <button
              type="button"
              className="attach-remove attach-error-close"
              title={t("composer.uploadDismiss")}
              aria-label={t("composer.uploadDismiss")}
              onClick={() => setUploadErrors([])}
            >
              <X size={12} />
            </button>
          </div>
        ) : null}
        {chips ? (
          <ChipRow
            draft={`${chatKey} ${editing?.id ?? ""}`}
            ids={[...replies.map(quoteKey), ...forwards.map((f) => `${f.chat}:${f.id}`), ...files.map((a) => a.id), ...photos.map((a) => a.id)]}
          >
            {replies.map((quote, i) => {
              const picture =
                quote.from === PICTURE_FROM
                  ? pictureQuote({ from: quote.from, snippet: quote.text, regions: quote.regions })
                  : null;
              // The bot the quoted message was with, for its face. The user's own has none.
              const from = quoteFrom(quote.from);
              return (
                // Drawn as the quote at the top of the reply's balloon, so what is
                // written here reads the same once it is sent.
                <div className="reply-draft" data-chip key={quoteKey(quote)}>
                  {picture ? (
                    <PictureQuote quote={picture} refs={quote.refs} />
                  ) : (
                    <ReplyQuote
                      agent={from ? agents.find((a) => a.id === from) ?? null : null}
                      who={quote.who}
                      snippet={quote.text}
                      raw={quote.partial}
                      named={named[i]}
                      onClick={() => onJump?.(quote.id)}
                    />
                  )}
                  <button
                    type="button"
                    className="reply-bar-close"
                    title={t("composer.replyCancel")}
                    aria-label={t("composer.replyCancel")}
                    onClick={() => setReplies(replies.filter((_, j) => j !== i))}
                  >
                    <X size={12} />
                  </button>
                </div>
              );
            })}
            {forwards.map((forward, i) => (
              <div className="reply-draft forward-draft" data-chip key={`${forward.chat}:${forward.id}`}>
                <ForwardLabel forward={forward} agents={agents} />
                <button
                  type="button"
                  className="reply-bar-close"
                  title={t("forward.remove")}
                  aria-label={t("forward.remove")}
                  onClick={() => setForwards(forwards.filter((_, j) => j !== i))}
                >
                  <X size={12} />
                </button>
              </div>
            ))}
            {(replies.length || forwards.length) && attaches.length ? <span className="chip-row-sep" aria-hidden="true" /> : null}
            {files.map((a) => a.pasted !== undefined ? (
              <PasteChip
                key={a.id}
                text={a.pasted}
                path={a.path}
                onExpand={() => expandPaste(a)}
                onRemove={() => removeAttach(a.id)}
              />
            ) : (
              <div key={a.id} className="attach-chip" data-chip title={a.name} {...fileAttrs({ path: a.path })}>
                <span className="attach-file">
                  {a.dir ? <Folder size={14} /> : fileExt(a.name)}
                </span>
                <span className="attach-name">{a.dir ? a.name : chipName(a.name)}</span>
                <button
                  type="button"
                  className="attach-remove"
                  title={t("composer.detach")}
                  aria-label={t("composer.detachNamed", { name: a.name })}
                  onClick={() => removeAttach(a.id)}
                >
                  <X size={12} />
                </button>
              </div>
            ))}
            {photos.length ? <AttachPhotos inRow photos={photos.map(asPhoto)} onRemove={removeAttach} onMarks={markAttach} /> : null}
          </ChipRow>
        ) : photos.length ? (
          // Pictures with nothing beside them keep their size.
          <AttachPhotos photos={photos.map(asPhoto)} onRemove={removeAttach} onMarks={markAttach} />
        ) : null}
        {previewChip ? (
          <div className="composer-region">
            <img src={previewChip.src} alt="" draggable={false} />
            <span>{t("thread.pictureRegions", { n: previewChip.count })}</span>
          </div>
        ) : previewSlot ? (
          <div className="composer-region-slot" aria-hidden="true" />
        ) : null}
        <div className="composer-row">
        <input
          ref={fileRef}
          type="file"
          multiple
          hidden
          onChange={(e) => {
            if (e.target.files?.length) void attachFiles(e.target.files);
            e.target.value = "";
          }}
        />
        <div className="plus-wrap" ref={plusRef}>
          {plusOpen ? (
            <div className="plus-menu" role="menu">
              {plusSkills ? (
                <>
                  {!skills.length ? (
                    <div className="plus-menu-empty">{t("skills.empty")}</div>
                  ) : (
                    skills.map((s) => (
                      <button
                        key={s.name}
                        type="button"
                        role="menuitem"
                        onClick={() => {
                          pickSkill(s);
                          closePlus();
                        }}
                      >
                        <span className="mention-name">/{s.name}</span>
                      </button>
                    ))
                  )}
                  {onOpenSkills ? (
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        closePlus();
                        onOpenSkills();
                      }}
                    >
                      <span className="plus-menu-icon" aria-hidden="true">
                        <Plus />
                      </span>
                      {t("skills.new")}
                    </button>
                  ) : null}
                </>
              ) : (
                <>
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      closePlus();
                      fileRef.current?.click();
                    }}
                  >
                    <span className="plus-menu-icon" aria-hidden="true">
                      <Paperclip />
                    </span>
                    {t("composer.attach")}
                  </button>
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      closePlus();
                      setDrawing(true);
                    }}
                  >
                    <span className="plus-menu-icon" aria-hidden="true">
                      <PenLine />
                    </span>
                    {t("composer.draw")}
                  </button>
                  <div className="plus-menu-sep" role="separator" />
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => setPlusSkills(true)}
                  >
                    <span className="plus-menu-icon is-teach" aria-hidden="true">
                      <CircleDot />
                    </span>
                    {t("composer.teach")}
                  </button>
                </>
              )}
            </div>
          ) : null}
          <button
            type="button"
            className={"attach-btn" + (plusOpen ? " is-open" : "")}
            title={t("composer.plus")}
            aria-label={t("composer.plus")}
            aria-expanded={plusOpen}
            aria-haspopup="menu"
            onClick={() => {
              setPlusOpen((open) => {
                if (open) setPlusSkills(false);
                return !open;
              });
            }}
          >
            <Plus />
          </button>
        </div>
        {drawing ? (
          <DrawPad
            onCancel={() => {
              setDrawing(false);
              requestAnimationFrame(() => inputRef.current?.focus());
            }}
            onAttach={async (file) => {
              setDrawing(false);
              await attachFiles([file]);
              requestAnimationFrame(() => inputRef.current?.focus());
            }}
          />
        ) : null}
        <div
          ref={inputRef}
          className={
            "composer-input" +
            (empty ? " is-empty" : "") +
            (resting ? " is-resting" : "")
          }
          contentEditable
          role="textbox"
          aria-multiline="true"
          enterKeyHint={enterHint(phoneEnter)}
          data-placeholder={
            offered
              ? offered
              : watching
              ? t("composer.watching")
              : busy
                ? t("composer.busy")
                : previewRegions
                  ? t("composer.placeholder.regions")
                  : previewNote
                    ? t("composer.placeholder.preview", { name: previewNote })
                    : placeholder
          }
          onInput={() => {
            refreshEmpty();
            fit();
            scanMention();
            if (queuePick) onQueuePick?.(null);
          }}
          onClick={(e) => {
            const chip = (e.target as Element).closest<HTMLElement>("[data-skill]");
            if (chip) setOpenSkill(chip);
            else scanMention();
          }}
          onKeyUp={(e) => {
            // The Escape that shut a list must not scan it open again.
            if (e.key !== "Escape") scanMention();
          }}
          onBlur={() => setSlash(null)}
          onCompositionStart={() => {
            composing.current = true;
            // The placeholder goes as the first letter starts, not a frame
            // after it shows, so the two never sit on top of each other.
            setEmpty(false);
          }}
          onCompositionEnd={() => {
            composing.current = false;
            refreshEmpty();
            scanMention();
          }}
          onPaste={(e) => {
            const files = e.clipboardData?.files;
            if (files && files.length) {
              e.preventDefault();
              void attachFiles(files);
              return;
            }
            e.preventDefault();
            const asWords = plainPaste.current;
            plainPaste.current = false;
            const long = pastedText(e.clipboardData);
            // A message being changed keeps its words as words.
            if (!asWords && !editing && pasteAttaches(long, serializeEditor(e.currentTarget))) {
              // A paste takes the place of what is selected.
              if (!window.getSelection()?.isCollapsed) document.execCommand("delete");
              void attachPaste(long);
              return;
            }
            if (pasteLinks(e.currentTarget, e.clipboardData)) return;
            const text = e.clipboardData?.getData("text/plain") ?? "";
            document.execCommand("insertText", false, text);
          }}
          onKeyDown={(e) => {
            plainPaste.current = false;
            // ⌘⇧V: the words as they are, however long. The desktop's web view
            // has no paste on these keys, so the app reads the clipboard; a
            // browser pastes by itself and only needs to be told apart.
            if (e.code === "KeyV" && e.shiftKey && !e.altKey && (e.metaKey || e.ctrlKey)) {
              if (isWeb()) {
                plainPaste.current = true;
                return;
              }
              e.preventDefault();
              const key = prevKey.current;
              void readClipboard()
                .then((text) => {
                  if (prevKey.current === key) document.execCommand("insertText", false, text);
                })
                .catch(() => {});
              return;
            }
            if (slashOpen) {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setSlashIdx((i) => (i + 1) % skillMatches.length);
                return;
              }
              if (e.key === "ArrowUp") {
                e.preventDefault();
                setSlashIdx((i) => (i - 1 + skillMatches.length) % skillMatches.length);
                return;
              }
              if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
                e.preventDefault();
                const skill = skillMatches[slashIdx] ?? skillMatches[0];
                if (skill) pickSkill(skill);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                setSlash(null);
                return;
              }
            }
            if (mentionOpen) {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setMentionIdx((i) => (i + 1) % menuCount);
                return;
              }
              if (e.key === "ArrowUp") {
                e.preventDefault();
                setMentionIdx((i) => (i - 1 + menuCount) % menuCount);
                return;
              }
              if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
                e.preventDefault();
                pickActive(mentionIdx);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                setMention(null);
                return;
              }
            }
            if (offered && !phoneEnter && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
              // Tab takes the line into the box and sends nothing. A menu above
              // has already taken its own Tab.
              if (e.key === "Tab" && !composing.current) {
                e.preventDefault();
                takeSuggestion(offered);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                if (suggest) putAway(chatKey, suggest);
                redraw();
                return;
              }
            }
            if (
              !editing &&
              !replies.length &&
              !forwards.length &&
              attaches.length === 0 &&
              !e.metaKey &&
              !e.ctrlKey &&
              !e.altKey &&
              !e.shiftKey &&
              isEditorEmpty(e.currentTarget) &&
              waitingIds.length > 0
            ) {
              if (e.key === "ArrowUp" || e.key === "ArrowDown") {
                e.preventDefault();
                onQueuePick?.(
                  stepQueuePick(
                    waitingIds,
                    queuePick,
                    e.key === "ArrowUp" ? "prev" : "next",
                  ),
                );
                return;
              }
              // A phone's return breaks the line, so it keeps that.
              if (e.key === "Enter" && !e.nativeEvent.isComposing && (queuePick || !enterBreaksLine())) {
                if (onWaitingEnter?.(queuePick) || queuePick) {
                  e.preventDefault();
                  return;
                }
              }
            }
            if (e.key === "Escape" && editing) {
              e.preventDefault();
              dropEdit();
              return;
            }
            if (e.key === "Escape" && (forwards.length || replies.length)) {
              e.preventDefault();
              // The last chip first: forwards sit after the quotes.
              if (forwards.length) setForwards(forwards.slice(0, -1));
              else setReplies(replies.slice(0, -1));
              return;
            }
            const enter = enterAction(e, enterBreaksLine());
            // A phone's return: the editor breaks the line, after the keyboard
            // finishes any syllable it is composing. The send button sends.
            if (enter === "native") return;
            if (enter === "steer") {
              e.preventDefault();
              if (canSteer) pendingSteer.current = true;
              (e.currentTarget.closest("form") as HTMLFormElement | null)?.requestSubmit();
              return;
            }
            if (enter === "line") {
              e.preventDefault();
              document.execCommand("insertLineBreak");
              refreshEmpty();
              fit();
              return;
            }
            if (enter === "send") {
              e.preventDefault();
              (e.currentTarget.closest("form") as HTMLFormElement | null)?.requestSubmit();
            }
            if (e.key === " " && !composing.current) {
              const ctx = caretTextContext(inputRef.current);
              const before = ctx?.node.textContent?.slice(0, ctx.offset) ?? "";
              const hit = typedHandle(before, agents, groups);
              const make = !hit
                ? null
                : "agent" in hit
                  ? () => renderChip(<MentionChip agent={hit.agent} label={labelOf(hit.agent)} />)
                  : () => renderChip(<GroupChip id={hit.group.id} name={hit.group.name} />);
              if (make && placeChip(make)) e.preventDefault();
            }
          }}
        />
        {offered && !phoneEnter ? (
          <span className="suggest-key" aria-hidden="true">
            Tab
          </span>
        ) : null}
        {busy && onStop ? (
          <button
            type="button"
            className="stop-btn"
            title={t("composer.stopTitle")}
            aria-label={t("composer.stop")}
            onClick={onStop}
          >
            <StopSquare size={12} />
          </button>
        ) : null}
        <button
          type="submit"
          title={offered ? t("composer.suggest.send", { text: offered }) : undefined}
          aria-label={
            offered ? t("composer.suggest.send", { text: offered }) : t(editing ? "composer.editSave" : "composer.send")
          }
          disabled={!selected || (empty && !attaches.length && !forwards.length && !offered && !previewRegions)}
        >
          <ArrowUp size={16} />
        </button>
        </div>
      </div>
      {openSkill ? (
        <SkillBody
          name={openSkill.dataset.skill ?? ""}
          body={openSkill.dataset.skillBody ?? ""}
          onExpand={() => expandSkill(openSkill)}
          onClose={() => setOpenSkill(null)}
        />
      ) : null}
    </form>
  );
});

/** Whether an attachment can go: its file is saved, and so is the copy with its boxes. */
function attachReady(a: Attach): boolean {
  return !!a.path && (!a.marks || !!a.marks.note);
}

/**
 * The boxes on the attached pictures, each as a quote of its own picture: the
 * same lines a note about an open picture sends. They come after the picked
 * quotes.
 */
function markedQuotes(attaches: Attach[]): ReplyTarget[] {
  return attaches.flatMap((a) => {
    const note = a.marks?.note;
    const regions = note ? splitRegionNote(note).note : null;
    return regions ? [{ id: "", from: PICTURE_FROM, who: "", text: a.path, regions }] : [];
  });
}

/** Tells one quote of a draft from another. */
function quoteKey(quote: ReplyTarget): string {
  return `${quote.id}:${quote.partial ? "part" : ""}:${quote.refs?.join("\n") ?? quote.text}`;
}

/** The name without the extension the tile beside it shows in full. */
function chipName(name: string): string {
  const ext = name.slice(name.lastIndexOf(".") + 1);
  return fileExt(name) === ext.toUpperCase() ? name.slice(0, -ext.length - 1) : name;
}

function asPhoto(a: Attach): AttachPhoto {
  return {
    id: a.id,
    name: a.name,
    path: a.path,
    preview: a.preview || "",
    ...(a.media === "video" ? { media: "video" as const } : null),
    regions: a.marks?.regions,
  };
}

export function attachMarkdown(a: {
  name: string;
  path: string;
  image: boolean;
  media?: "video" | "audio";
}): string {
  const alt = a.name.replace(/[\[\]\\]/g, " ");
  // Spaces and parentheses end a bare destination.
  const dest = /[\s()]/.test(a.path) ? `<${a.path.replaceAll("<", "%3C").replaceAll(">", "%3E")}>` : a.path;
  if (a.image) return `![${alt}](${dest})`;
  // The saved file has no extension, so the title is what the bubble plays.
  if (a.media) return `[${alt}](${dest} "${a.media}")`;
  return `[${alt}](${dest})`;
}

function revokePreview(a: Attach | undefined) {
  if (a?.preview?.startsWith("blob:")) URL.revokeObjectURL(a.preview);
}


/** A marked line as it goes out: a line with no pick goes as it always did. */
function sendLine(marked: string, bodyOf: SkillBodyOf): { text: string; picks: [SkillUse[]?] } {
  const { text, skills } = unmarkSkills(marked, bodyOf);
  return { text, picks: skills.length ? [skills] : [] };
}

/** The picked skill as a chip where its `/query` was typed, or else at the caret. */
function insertSkillChip(editor: HTMLElement, chip: HTMLElement): void {
  const range = slashRange(editor) ?? caretRange(editor);
  range.deleteContents();
  const space = document.createTextNode("\u00a0");
  range.insertNode(chip);
  chip.after(space);
  const sel = window.getSelection();
  if (!sel) return;
  const after = document.createRange();
  after.setStart(space, 1);
  after.collapse(true);
  sel.removeAllRanges();
  sel.addRange(after);
}

/** The `/query` that ends at the caret. */
function slashRange(editor: HTMLElement): Range | null {
  const ctx = caretTextContext(editor);
  if (!ctx) return null;
  const prefix = ctx.node.textContent?.slice(0, ctx.offset) ?? "";
  const m = prefix.match(/(^|[\s])\/(\S*)$/);
  if (!m) return null;
  const range = document.createRange();
  range.setStart(ctx.node, prefix.length - m[2].length - 1);
  range.setEnd(ctx.node, ctx.offset);
  return range;
}

/** Where the caret is in the box, or its end when the caret is elsewhere. */
function caretRange(editor: HTMLElement): Range {
  editor.focus();
  const sel = window.getSelection();
  if (sel?.rangeCount) {
    const range = sel.getRangeAt(0);
    if (editor.contains(range.startContainer)) return range;
  }
  const range = document.createRange();
  range.selectNodeContents(editor);
  range.collapse(false);
  return range;
}

/** Fills the box with a marked line: its links as links, its picks as chips. */
function fillEditor(el: HTMLElement, marked: string, skills: readonly SkillUse[] = []): void {
  const left = [...skills];
  el.replaceChildren();
  marked.split(SKILL_MARK).forEach((part, i) => {
    if (i % 2) {
      const at = left.findIndex((s) => s.name === part);
      const body = at < 0 ? "" : (left.splice(at, 1)[0].body ?? "");
      el.append(renderChip(<SkillChip name={part} body={body} />));
      return;
    }
    for (const p of linkPieces(part)) {
      if ("link" in p) el.append(linkEl(p.link.text, p.link.href));
      else if (p.text) el.append(p.text);
    }
  });
}
