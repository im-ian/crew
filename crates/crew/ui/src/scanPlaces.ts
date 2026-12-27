// Turns a sweep's hits into what the screen lists: the secrets that can be
// masked, and the places that are only pointed at.
import type { ScanState, SweepHit } from "./secretScan";

/** What a file in the Crew home is, told from its path alone. */
export type CrewFile =
  | { what: "chat" | "archive" | "memory" | "routine" | "copy"; bot: string }
  | { what: "groupMemory"; group: string }
  | { what: "shared" | "team" | "feedback" | "bots" | "groups" | "templates" | "log" }
  | { what: "upload" | "skill" | "login" | "file"; name: string };

const stem = (s: string) => s.replace(/\.(jsonl|json|md)$/, "");

export function crewFile(path: string): CrewFile {
  const [top, second = "", ...rest] = path.split("/");
  const last = rest[rest.length - 1] ?? (second || top);
  if (top === "transcripts") return { what: "chat", bot: stem(second) };
  if (top === "archive") return { what: "archive", bot: second };
  if (top === "memory") return { what: "memory", bot: stem(second) };
  if (top === "routine_runs") return { what: "routine", bot: second };
  if (/^cli-(lessons|memory|prompts|recaps|shared|tell|sessions)$/.test(top) && second) {
    return { what: "copy", bot: stem(second) };
  }
  if (top === "group-memory") return { what: "groupMemory", group: stem(second) };
  if (top === "shared.md") return { what: "shared" };
  if (top === "team-memory") return { what: "team" };
  if (top === "feedback.json") return { what: "feedback" };
  if (top === "agents.json") return { what: "bots" };
  if (top === "groups.json" || top === "archived-groups.json") return { what: "groups" };
  if (top === "templates.json") return { what: "templates" };
  if (top.startsWith("crew.log")) return { what: "log" };
  if (top === "uploads") return { what: "upload", name: last };
  if (top === "skills") return { what: "skill", name: second || top };
  if (top === "secret-sessions") return { what: "login", name: stem(second) };
  return { what: "file", name: last };
}

export type Secret = {
  id: string;
  name: string;
  count: number;
  /** One per file; the screen merges those that read the same. */
  files: { path: string; count: number }[];
};

export type Place = {
  path: string;
  /** The AI whose own files these are, or what kind of Crew file. */
  group: string;
  ai: boolean;
  bot?: string;
  ids: string[];
  count: number;
};

const isTeam = (h: SweepHit) => h.path.startsWith("team-memory/");

/** Team notes live on a server, so their copy here is pointed at, never masked. */
export function maskable(hits: SweepHit[]): Secret[] {
  const out = new Map<string, Secret>();
  for (const h of hits) {
    if (h.kind !== "mask" || isTeam(h)) continue;
    let s = out.get(h.id);
    if (!s) out.set(h.id, (s = { id: h.id, name: h.name, count: 0, files: [] }));
    s.count += h.count;
    s.files.push({ path: h.path, count: h.count });
  }
  return [...out.values()];
}

/** The AI whose saved chats hold this path, as `SweepAi` named their folders. */
function cliOf(path: string, ai: ScanState["ai"]): string {
  const found = ai.find((a) => a.root?.split(", ").some((root) => path.startsWith(`${root}/`)));
  return found?.cli ?? "";
}

export function places(hits: SweepHit[], ai: ScanState["ai"]): Place[] {
  const out = new Map<string, Place>();
  for (const h of hits) {
    if (h.kind === "mask" && !isTeam(h)) continue;
    let p = out.get(h.path);
    if (!p) {
      const file = h.kind === "ai" ? null : crewFile(h.path);
      const group = !file
        ? cliOf(h.path, ai)
        : file.what === "upload" || file.what === "skill" || file.what === "login" || file.what === "team"
          ? file.what
          : "file";
      const bot = h.bot ?? (file && "bot" in file ? file.bot : undefined);
      out.set(h.path, (p = { path: h.path, group, ai: !file, bot, ids: [], count: 0 }));
    }
    p.count += h.count;
    if (!p.ids.includes(h.id)) p.ids.push(h.id);
  }
  return [...out.values()];
}

/** The AIs whose chats were not looked through. */
export function unchecked(state: ScanState): string[] {
  const named = state.ai.filter((a) => a.status === "unchecked").map((a) => a.cli);
  return [...new Set([...named, ...(state.found?.ai_unchecked ?? [])])];
}
