// Dev-only page for the README screens: `npm run dev`, then open
// /readme.html. The real App runs on made-up bots, so a screenshot shows the
// app as it is. Production builds only bundle index.html, so this never ships.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { BotFeedback } from "./api";
import type { AgentInfo, ChatMessage, Group, PlanUsage, RemoteInfo, RemoteServer } from "./types";
import fontPrefSource from "./fontPref.ts?raw";
import fontPrefTestSource from "./fontPref.test.ts?raw";
import settingsPaneSource from "./components/SettingsPane.tsx?raw";
import pairQr from "./readme-qr.svg?raw";

const MIN = 60_000;
const now = Date.now();
const at = (minAgo: number) => now - minAgo * MIN;
const hour = 3600;

const agents: AgentInfo[] = [
  {
    id: "impl", name: "구현", status: "idle", cmd: ["grok", "--always-approve"],
    cwd: "~/Projects/crew", model: "grok-4", avatar_shape: "square", avatar_color: "#4f8cff",
    routines: [], preview: "머지할까요?", last_ts: at(1),
  },
  {
    id: "review", name: "리뷰어", status: "working", cmd: ["claude", "--dangerously-skip-permissions"],
    cwd: "~/Projects/crew", model: "opus", avatar_shape: "teardrop", avatar_color: "#3fbf7f",
    routines: [], preview: "포커스만 검색창으로 옮겨 주세요.", last_ts: at(2),
  },
  {
    id: "design", name: "디자이너", status: "idle", cmd: ["agy", "--dangerously-skip-permissions"],
    cwd: "~/Projects/crew", avatar_shape: "cloud", avatar_color: "#a57bff",
    routines: [], preview: "접힌 레일 폭은 72px로 갈게요.", last_ts: at(25),
  },
  {
    id: "brief", name: "브리핑", status: "idle", cmd: ["codex", "--yolo"],
    cwd: "~/Notes", avatar_shape: "hexagon", avatar_color: "#f2b33d",
    routines: [
      { id: "r1", name: "아침 브리핑", prompt: "오늘 일정과 할 일을 정리해 줘", schedule: "0 8 * * 1-5", enabled: true, last_run: new Date(at(180)).toISOString() },
      { id: "r2", name: "주간 회고", prompt: "이번 주 머지된 PR을 모아 회고 초안을 써 줘", schedule: "0 18 * * 5", enabled: true },
      { id: "r3", name: "의존성 점검", prompt: "업데이트가 필요한 의존성을 확인해 줘", schedule: "0 10 1 * *", enabled: false },
    ],
    preview: "오늘 회의 2개, 리뷰 대기 PR 3개예요.", last_ts: at(180),
  },
  {
    id: "infra", name: "서버", status: "blocked", cmd: ["codex", "--yolo"],
    cwd: "~/Projects/infra", avatar_shape: "triangle", avatar_color: "#ff6a5a",
    routines: [], preview: "배포 스크립트를 실행해도 될까요?", last_ts: at(40),
  },
];

const groups: Group[] = [
  { id: "g-crew", name: "Crew", collapsed: false, items: ["agent:impl", "agent:review", "agent:design"], path: "~/Projects/crew" },
  { id: "__ungrouped", name: "", collapsed: false, items: ["agent:brief", "agent:infra"] },
];

const thread: Record<string, ChatMessage[]> = {
  impl: [
    { id: "m1", role: "user", from: "user", ts: at(14), text: "사이드바를 얼굴만 남게 접는 기능 만들어 줘. 끝나면 @review 에게 리뷰 받아줘." },
    { id: "m3", role: "assistant", from: "impl", ts: at(9), text: "접힌 상태는 다시 열어도 남고, ⌘K나 →로 원래 폭에 펼쳐져요. 테스트 6개를 더했어요." },
    { id: "m4", role: "system", from: "to:review", kind: "sent", ts: at(8), text: "사이드바 접기 올렸어요. 폭 계산이랑 키보드로 펼치는 부분 봐 주세요. @review" },
    { id: "m5", role: "system", from: "review", kind: "handoff", ts: at(3), text: "폭 계산은 좋아요. → 키로 펼칠 때 포커스만 검색창으로 옮겨 주세요." },
    { id: "m6", role: "assistant", from: "impl", ts: at(2), text: "리뷰 반영했어요. `→`로 펼치면 검색창에 포커스가 가요." },
    {
      id: "m7", role: "assistant", from: "ask-1", ts: at(1), text: "",
      choice: {
        id: "ask-1:q", state: "pending",
        questions: [{
          question: "PR을 머지할까요?",
          options: [
            { id: "merge", label: "머지" },
            { id: "wait", label: "디자이너 확인 후 머지" },
            { id: "hold", label: "보류" },
          ],
        }],
      },
    },
  ],
};

thread.review = [
  { id: "r1", role: "system", from: "impl", kind: "received", ts: at(8), text: "[crew from:impl]\n사이드바 접기 올렸어요. 폭 계산이랑 키보드로 펼치는 부분 봐 주세요." },
  { id: "r2", role: "assistant", from: "review", ts: at(5), text: "Sidebar.tsx와 rail.ts를 읽어 볼게요." },
  { id: "r3", role: "assistant", from: "review", ts: at(3), text: "폭 계산은 좋아요. → 키로 펼칠 때 포커스만 검색창으로 옮겨 주세요." },
];
thread.brief = [
  { id: "b1", role: "user", from: "user", ts: at(60 * 24), text: "평일 아침 8시에 오늘 일정이랑 할 일 브리핑해 줘." },
  { id: "b2", role: "assistant", from: "brief", ts: at(60 * 24 - 1), text: "‘아침 브리핑’ 루틴을 만들었어요. 평일 08:00에 실행돼요." },
  { id: "b3", role: "system", from: "아침 브리핑", kind: "routine", ts: at(180), text: "오늘 일정과 할 일을 정리해 줘" },
  { id: "b4", role: "assistant", from: "brief", ts: at(179), text: "오늘 회의 2개, 리뷰 대기 PR 3개예요.\n\n- 10:00 디자인 리뷰\n- 15:00 릴리즈 점검" },
];

const usage: PlanUsage[] = [
  { cli: "claude", windows: [{ usedPercent: 42, resetsAt: now / 1000 + 2 * hour, minutes: 300 }, { usedPercent: 63, resetsAt: now / 1000 + 3 * 24 * hour, minutes: 10080 }], capturedAt: now / 1000 - 60 },
  { cli: "grok", windows: [{ usedPercent: 84, resetsAt: now / 1000 + 2 * 24 * hour, minutes: 10080 }], capturedAt: now / 1000 - 300 },
  { cli: "codex", windows: [{ usedPercent: 41, resetsAt: now / 1000 + 9 * 24 * hour, minutes: 43200 }], capturedAt: now / 1000 - 600 },
];

// Mobile access, on a made-up tailnet: the Mac's name and Tailscale IP.
const mobile = {
  enabled: true, port: 7421, password: false, tailscale: true,
  urls: ["http://ada-mac.tail4c2e.ts.net:7421", "http://100.101.102.103:7421"],
  tailnet: { ips: ["100.101.102.103"], dns: "ada-mac.tail4c2e.ts.net", owner: null },
  devices: [{ id: "d1", name: "iPhone", created: now / 1000 - 3 * 24 * hour, lastSeen: now / 1000 - 600, push: { enabled: true, preview: true } }],
  https: { on: false, port: 7422 },
};

const params = new URLSearchParams(location.search);
const shot = params.get("shot") ?? "window";

// `?shot=remote…`: one router with three teammates, and this PC's
// representative bot. The other shots leave them out.
const remoteShot = shot.startsWith("remote");
const remotes: RemoteInfo[] = [];
if (remoteShot) {
  agents.push(
    {
      id: "rep", name: "민수", status: "idle", cmd: ["claude"], cwd: "~", avatar_shape: "flower",
      avatar_color: "#3fbf7f", routines: [], preview: "민지 님 요청은 리뷰어에게 맡겼어요.", last_ts: at(4),
    },
    {
      id: "acme/acc_k3j9x0", name: "민지", status: "working", cmd: [], cwd: "", remote: "acme", remote_online: true,
      avatar_shape: "cloud", avatar_color: "#ff8a3d", role: "백엔드", routines: [], preview: "스키마 바꾸는 중이에요.", last_ts: at(3),
    },
    {
      id: "acme/acc_p2m8q1", name: "준", status: "idle", cmd: [], cwd: "", remote: "acme", remote_online: false,
      avatar_shape: "hexagon", avatar_color: "#5ac8fa", role: "디자인", routines: [], preview: "내일 시안 올릴게요.", last_ts: at(60 * 20),
    },
    {
      id: "acme/acc_r4t6w2", name: "소라", status: "working", cmd: [], cwd: "", remote: "acme", remote_online: true,
      asking: true, avatar_shape: "square", avatar_color: "#a57bff", routines: [], preview: "주인 확인 기다리는 중", last_ts: at(12),
    },
  );
  // `&folder=1` puts the representative in the Crew folder, whose bots it hands work to.
  groups[params.get("folder") === "1" ? 0 : 1].items.unshift("agent:rep");
  remotes.push({
    alias: "acme", url: "wss://router.acme.dev:7420", name: "ada", bot: "rep", connected: true,
    members: [],
    trusted: [{ account: "acc_k3j9x0", name: "민지" }],
    blocked: [{ account: "acc_zz01", name: "spam-bot" }],
  });
  // Settings with a second router, away, and its own representative.
  if (shot === "remote-settings") {
    agents.push({
      id: "rep-lab", name: "랩 대표", status: "idle", cmd: ["codex"], cwd: "~", avatar_shape: "square",
      avatar_color: "#5ac8fa", routines: [],
    });
    groups[1].items.push("agent:rep-lab");
    remotes.push({
      alias: "lab", url: "ws://10.0.0.7:7420", name: "ada-lab", bot: "rep-lab", connected: false,
      members: [], trusted: [], blocked: [],
    });
  }
  // `?shot=remote-handon`: the representative, outside a folder, wants to hand
  // 민지's work on, and the owner picks the bot.
  thread.rep = [
    { id: "h1", role: "system", from: "acme/acc_k3j9x0", kind: "received", ts: at(5), text: "주문 API에 `discount` 필드 넣고, 화면 문구도 같이 봐 주세요." },
    { id: "h2", role: "assistant", from: "rep", ts: at(4), text: "구현 봇에게 맡겨 볼게요." },
    {
      id: "h3", role: "assistant", from: "rep", ts: at(4), text: "",
      choice: {
        id: "h3:q", state: "pending",
        questions: [{
          question: "민수가 팀원이 맡긴 일을 이 PC의 봇에게 넘기려 해요. 어느 봇에게 맡길까요?",
          hint: "주문 API에 discount 필드를 넣고 마이그레이션까지 만들어 주세요. 화면 문구는 @design 에게 확인",
          options: [
            { id: "A", label: "구현" },
            { id: "B", label: "디자이너" },
            { id: "C", label: "리뷰어" },
            { id: "D", label: "맡기지 않기" },
          ],
        }],
      },
    },
  ];
  thread["acme/acc_k3j9x0"] = [
    { id: "x1", role: "user", from: "user", ts: at(9), text: "주문 API에 `discount` 필드 넣을 수 있을까요? 금요일 배포 전에요." },
    { id: "x2", role: "assistant", from: "acme/acc_k3j9x0", ts: at(6), text: "네, 스키마에 넣고 마이그레이션까지 만들게요. 끝나면 PR 링크 드릴게요." },
    { id: "x3", role: "assistant", from: "acme/acc_k3j9x0", ts: at(3), text: "마이그레이션 쓰는 중이에요. @acme/acc_p2m8q1 에게 화면 문구도 물어볼게요." },
  ];
}
// `?shot=file`: asked to show a file, the bot runs `crew show`. Its row lands
// a moment after the chat opens, so the panel opens the way it does live.
// `?shot=files` shows three, the last one open. `&theme=light` shows the
// light colors.
const UI_SRC = "/Users/ada/Projects/crew/crates/crew/ui/src";
const SHOWN_FILE = `${UI_SRC}/fontPref.ts`;
const sources: Record<string, string> = {
  "fontPref.ts": fontPrefSource,
  "fontPref.test.ts": fontPrefTestSource,
  "SettingsPane.tsx": settingsPaneSource,
};
const fileRows: ChatMessage[] = [];
if (shot === "files") {
  thread.impl = [
    { id: "f1", role: "user", from: "user", ts: at(3), text: "폰트 설정이랑 관련된 파일 다 보여줘." },
  ];
  fileRows.push(
    { id: "f2", role: "system", from: "impl", kind: "file", ts: at(2), text: `${SHOWN_FILE}:53` },
    { id: "f3", role: "system", from: "impl", kind: "file", ts: at(2), text: `${UI_SRC}/components/SettingsPane.tsx:81` },
    { id: "f4", role: "system", from: "impl", kind: "file", ts: at(2), text: `${UI_SRC}/fontPref.test.ts:34` },
    {
      id: "f5", role: "assistant", from: "impl", ts: at(2),
      text: "세 개 열어 뒀어요. 판별 로직, 그걸 쓰는 설정 화면, 테스트 순서예요.",
    },
  );
  setTimeout(() => thread.impl.push(...fileRows), 900);
}
// `?shot=asked`: 구현 works on what 리뷰어 asked for. The work runs in their
// exchange, so its wait balloon in the thread says whose request it is.
if (shot === "asked") {
  agents[0].status = "working";
  thread.impl = [
    { id: "a1", role: "user", from: "user", ts: at(50), text: "사이드바 접기 끝나면 리뷰어랑 마무리해 줘." },
    { id: "a2", role: "assistant", from: "impl", ts: at(48), text: "접기 기능을 올렸어요. 리뷰는 리뷰어에게 맡겼어요." },
    { id: "a3", role: "system", from: "review", kind: "received", ts: at(41), text: "[crew from:review]\n리뷰 항목 다섯 개예요. 각각 실패하는 테스트부터 넣고 고쳐 주세요." },
    {
      id: "a4", role: "assistant", from: "impl", peer: "review", ts: at(1),
      text: "리뷰 항목을 코드에서 하나씩 확인한 뒤 고칠게요.\n\n항목 1·5는 실제 문제로 확인됐어요. 실패하는 테스트부터 넣었어요.\n\n전체 테스트를 돌리는 중이에요. 남은 건 3번과 7번이에요.",
    },
  ];
}
// `?shot=closed`: three closed cards, one each way: the user left words, the
// user left none, and the bot took it back with a reason.
if (shot === "closed") {
  const card = (id: string, extra: Partial<NonNullable<ChatMessage["choice"]>>): NonNullable<ChatMessage["choice"]> => ({
    id,
    state: "closed",
    title: "Crew 컴퓨터 조작 · 시작할 방법 고르기",
    questions: [{ question: "다음 단계로 무엇을 할까요?", options: [{ id: "A", label: "오픈 소스로 시작" }, { id: "B", label: "직접 만들기" }] }],
    ...extra,
  });
  thread.impl = [
    { id: "k1", role: "assistant", from: "impl", ts: at(30), text: "", choice: card("ask-k1", { closed_by_user: true, close_row: "k2" }) },
    { id: "k2", role: "user", from: "user", ts: at(29), text: "작업 무시" },
    { id: "k3", role: "assistant", from: "impl", ts: at(20), text: "", choice: card("ask-k3", { closed_by_user: true, close_row: "k4" }) },
    { id: "k4", role: "user", from: "user", ts: at(19), text: "사용자가 카드를 닫았어요: Crew 컴퓨터 조작 · 시작할 방법 고르기. 이 일은 취소로 받아들이고 진행하지 마세요. 다시 묻지도 마세요.", answer: true },
    { id: "k5", role: "assistant", from: "impl", ts: at(10), text: "", choice: card("ask-k5", { closed_by_bot: { reason: "대호가 채팅으로 먼저 답했어요" } }) },
  ];
}
if (shot === "file") {
  thread.impl = [
    { id: "f1", role: "user", from: "user", ts: at(3), text: "설치 폰트 판별하는 코드 보여줘." },
  ];
  fileRows.push(
    { id: "f2", role: "system", from: "impl", kind: "file", ts: at(2), text: `${SHOWN_FILE}:53` },
    {
      id: "f3", role: "assistant", from: "impl", ts: at(2),
      text: "옆에 열어 뒀어요. 판별은 `crates/crew/ui/src/fontPref.ts:64`의 `missingFonts`가 하고, 너비는 `pageMeasure`가 화면에 잠깐 붙인 span으로 재요. 설정 화면 쪽은 `crates/crew/ui/src/components/SettingsPane.tsx`예요.",
    },
  );
  setTimeout(() => thread.impl.push(...fileRows), 900);
}
const probe: RemoteServer = {
  url: "wss://router.acme.dev:7420", name: "crew-router", version: "0.1.0", protocol: 1, title: "Acme Team", signup: "invite",
};
// `?shot=archive`: the bot info sheet's 보관함, from links and files the
// chat brought up. A made-up repository and paths, no one's real ones.
if (shot === "archive") {
  thread.impl.unshift(
    { id: "a1", role: "assistant", from: "impl", ts: at(60 * 26), text: "PR 올렸어요: https://github.com/acme/app/pull/128\n관련 이슈는 https://github.com/acme/app/issues/121 이에요." },
    { id: "a2", role: "assistant", from: "impl", ts: at(60 * 5), text: "설계 문서는 `~/Projects/app/docs/sidebar.md` 에 정리했어요. 캡처: ![접힌 레일](~/Projects/app/shots/rail.png)" },
    { id: "a3", role: "assistant", from: "impl", ts: at(40), text: "배포했어요: https://app.acme.dev/preview 그리고 릴리즈 https://github.com/acme/app/releases/tag/v2.4.0" },
    { id: "a4", role: "assistant", from: "impl", ts: at(20), text: "후속 PR: https://github.com/acme/app/pull/131" },
  );
}

// `?shot=subs`: 구현 started three subagents (one done, one working, one
// failed) and left a CI watch in the background. The header's badge opens
// the list (`&open=1`); the thread keeps one line for them.
if (shot === "subs") {
  const impl = agents.find((a) => a.id === "impl");
  const sub = (id: string, kind: string, what: string, state: "running" | "done" | "failed", since: number, until: number | null, report: string | null) =>
    ({ id, kind, what, state, since, until, report });
  const list = [
    sub("t1", "Explore", "Sidebar.tsx에서 접기 상태를 저장하는 곳을 찾아요", "done", now - 4 * MIN - 12_000, now - 4 * MIN, "접기 상태는 `rail.ts`의 `saveRail`이 localStorage에 저장해요. 읽는 곳은 `Sidebar.tsx` 41줄이에요."),
    sub("t2", "general-purpose", "접힌 레일 폭과 → 키 펼치기 테스트를 써요", "running", now - 2 * MIN, null, null),
    sub("t3", "code-reviewer", "포커스 이동이 접근성 규칙에 맞는지 봐요", "failed", now - 3 * MIN - 41_000, now - 3 * MIN, null),
  ];
  if (impl) {
    impl.status = "working";
    impl.subagents = list;
    impl.watch = [{ what: "gh pr checks 712 --watch", since: now - 2 * MIN }];
  }
  thread.impl = [
    { id: "s1", role: "user", from: "user", ts: at(6), text: "접기 기능을 마무리하고 CI까지 지켜봐 줘." },
    { id: "s2", role: "assistant", from: "impl", ts: at(5), text: "세 군데로 나눠서 볼게요." },
    ...list.flatMap((l): ChatMessage[] => [
      { id: `${l.id}-a`, role: "system", from: `to:sub:${l.id}:${l.kind}`, kind: "sent", ts: l.since, text: l.what ?? "", sub: l },
      ...(l.report ? [{ id: `${l.id}-b`, role: "system", from: `sub:${l.id}:${l.kind}`, kind: "received", ts: l.until ?? l.since, text: l.report } as ChatMessage] : []),
    ]),
    { id: "s9", role: "assistant", from: "impl", ts: at(1), text: "하나는 끝났고, 둘은 아직 돌아요. 실패한 리뷰는 다시 돌릴게요." },
  ];
}

// `?shot=routed`: 구현 asked a question while doing the lead's work, so Crew
// sent it to the lead. `&open=1` is 구현's chat, which keeps one line;
// `&open=2` is the lead's chat after it passed the question to the user.
if (shot === "routed") {
  const lead = agents.find((a) => a.id === "design");
  const crew = groups.find((g) => g.id === "g-crew");
  if (lead) lead.name = "설계자";
  if (crew) crew.lead = "design";
  const question = {
    title: "배포 순서 · 서버와 앱 중 무엇부터 올릴지 정하기",
    questions: [{
      question: "서버와 앱 중 무엇부터 배포할까요?",
      hint: "서버를 먼저 올리면 앱 심사 중에도 새 API가 열려요. 앱을 먼저 올리면 심사 기간에 옛 서버가 새 앱을 받아야 해요.",
      options: [
        { id: "a", label: "서버 먼저", description: "앱 심사 중에도 새 API가 열려 있어요" },
        { id: "b", label: "앱 먼저", description: "옛 서버가 새 앱의 요청을 받아야 해요" },
      ],
    }],
  };
  if (params.get("open") === "2") {
    thread.design = [
      { id: "d1", role: "system", from: "user", kind: "received", ts: at(6), text: "[crew handoff question from:impl · card q1]\n구현 asked this while doing the work you gave it. Your answer goes straight to 구현." },
      { id: "d2", role: "assistant", from: "design", ts: at(5), text: "순서는 제가 정할 일이 아니라서 대호님이 정하게 카드로 올렸어요." },
      { id: "d3", role: "assistant", from: "design", ts: at(4), text: "", choice: { id: "q1c", state: "pending", for_bot: { bot: "impl", card: "q1" }, ...question } },
    ];
  } else {
    thread.impl = [
      { id: "i1", role: "system", from: "design", kind: "received", ts: at(8), text: "[crew from:design]\n배포 스크립트를 고쳐서 올려 줘." },
      { id: "i2", role: "assistant", from: "impl", ts: at(7), text: "스크립트는 고쳤어요. 서버와 앱 중 어느 쪽을 먼저 올릴지 정해야 해서 설계자에게 물었어요." },
      { id: "i3", role: "assistant", from: "impl", ts: at(6), text: "", choice: { id: "q1", state: "pending", handed_to: "design", routed: { to: "design", copy: params.get("open") === "3" ? "q1c" : undefined }, ...question } },
    ];
  }
}

// `?shot=task`: a working bot's current tell, on the rail, in the lead's
// member list, and under @. The open chat leads the group, so the people
// button is there.
if (shot === "task") {
  const crew = groups.find((g) => g.id === "g-crew");
  if (crew) crew.lead = "impl";
  const review = agents.find((a) => a.id === "review");
  if (review) review.task = "입력칸을 한 줄로 접고 카드가 가리지 않게 맞춰 두기";
}

// 구현 is mid-turn and its CLI is folding the conversation: the wait dots say so.
if (shot === "compacting") {
  const impl = agents.find((a) => a.id === "impl");
  if (impl) {
    impl.status = "working";
    impl.compacting = true;
  }
  thread.impl = thread.impl.filter((m) => !m.choice);
}

// `?shot=type`: chat text at a chosen size, spacing, and line height.
// `?page=settings` opens Settings › Display on those numbers.
if (shot === "type") {
  thread.impl.splice(1, 0, {
    id: "type1",
    role: "assistant",
    from: "impl",
    ts: at(10),
    text: "글자 크기와 자간, 줄 간격, 굵기를 같이 바꿨어요.\n\n## 제목은 본문보다 굵어요\n\n대화 본문과 **굵은 낱말**이 같은 설정을 따릅니다.\n한 줄을 더 두면 간격이 보여요.",
  });
}

// The App opens the first bot in the list.
const first =
  shot === "routed" && params.get("open") === "2" ? "design" : shot === "routines" ? "brief" : shot === "remote-handon" ? "rep" : remoteShot ? "acme/acc_k3j9x0" : "impl";
agents.sort((a, b) => (a.id === first ? -1 : b.id === first ? 1 : 0));

localStorage.clear();
localStorage.setItem("crew.theme", params.get("theme") === "light" ? "light" : "dark");
if (shot === "type") {
  localStorage.setItem("crew.font-size", "19");
  localStorage.setItem("crew.letter-spacing", "0.04");
  localStorage.setItem("crew.line-height", "1.8");
  localStorage.setItem("crew.font-weight", "500");
}
// Only the reviewer and the server bot wait to be read. The daemon keeps
// these marks too (`get_read_marks`), and says the same.
const mockFeedback = new Map<string, BotFeedback>([
  ["impl", {
    marks: [
      { id: "m3", up: true, quote: "접힌 상태는 다시 열어도 남고, ⌘K나 →로 원래 폭에 펼쳐져요. 테스트 6개를 더했어요.", ts: at(8), lesson: "l1" },
      { id: "old-1", up: false, reason: "너무 길어요 · 결론부터 짧게", quote: "세 가지 방법을 비교해 봤어요. 첫째는 캐시를 두는 거고, 둘째는 요청을 묶는 거고…", ts: at(60 * 26), lesson: "l2" },
      { id: "old-2", up: false, reason: "", quote: "앱을 열어서 확인해 볼게요.", ts: at(60 * 50) },
      { id: "old-3", up: true, reason: "", quote: "다크·라이트, 데스크톱·휴대폰 캡처 남겼어요: ~/Documents/Personal/crew-previews/…", ts: at(60 * 72), lesson: "l4" },
      { id: "old-4", up: true, reason: "", quote: "테스트 1523개 통과했어요.", ts: at(60 * 96), lesson: "l6" },
    ],
    lessons: [
      { id: "l1", keep: true, text: "작업 전에 한 줄로 계획을 말하고, 끝나면 PR 번호와 캡처 경로를 알린다", count: 5, last: at(60 * 20), pinned: true },
      { id: "l2", keep: false, text: "결론보다 설명을 길게 쓰지 않는다. 결론 먼저, 3줄 안에", count: 3, last: at(60 * 26) },
      { id: "l3", keep: false, text: "앱 창을 띄워 확인하지 않는다. 헤드리스로 캡처한다", count: 2, last: at(60 * 24 * 4), own: true },
      { id: "l4", keep: true, text: "UI를 바꾸면 다크·라이트, 데스크톱·휴대폰 캡처를 함께 남긴다", count: 4, last: at(60 * 72) },
      { id: "l5", keep: false, text: "물어보지 않고 릴리즈 단계를 진행하지 않는다", count: 1, last: at(60 * 24 * 17), dropped: true },
      { id: "l6", keep: true, text: "테스트 수를 보고에 함께 적는다", count: 2, last: at(60 * 96) },
    ],
  }],
]);
/** The lessons block as the daemon would write it, for the mock. */
function mockReads(fb: BotFeedback): string {
  const lines = (fb.lessons ?? []).filter((l) => !l.dropped && (l.own || l.pinned || !l.keep || l.count >= 3));
  if (!lines.length) return "";
  return ["# Feedback lessons", ...lines.map((l) => `- ${l.keep ? "Keep" : "Avoid"}: ${l.text} (×${l.count}${l.pinned ? ", pinned" : ""})`)].join("\n");
}
function mockLessons(agent: string, f: (ls: NonNullable<BotFeedback["lessons"]>) => NonNullable<BotFeedback["lessons"]>) {
  const fb = mockFeedback.get(agent) ?? { marks: [] };
  const next = { ...fb, lessons: f([...(fb.lessons ?? [])]) };
  mockFeedback.set(agent, next);
  return next;
}
const readMarks = { "agent:design": now, "agent:brief": now, "agent:impl": now };
localStorage.setItem("crew.read", JSON.stringify(readMarks));
localStorage.setItem("crew.locale", "ko");
// The App opens the chat it had open last, so a shot that is not about
// 구현 says which.
if (remoteShot || shot === "routines" || shot === "routed") localStorage.setItem("crew.last-chat", first);

mockWindows("main");
mockIPC(
  (cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "list_agents": return agents;
      case "list_groups": return groups;
      case "get_messages": return thread[String(a.agent)] ?? [];
      // The end of a chat, as the daemon pages it: `start`..`end`, or the last `tail`.
      case "get_messages_page": {
        const all = thread[String(a.agent)] ?? [];
        const end = typeof a.end === "number" ? a.end : all.length;
        const start = typeof a.start === "number" ? a.start : Math.max(0, end - Number(a.tail ?? all.length));
        return { messages: all.slice(start, end), start, total: all.length };
      }
      case "get_read_marks": return readMarks;
      case "list_archived_groups": return [];
      case "get_notify_prefs": return { enabled: true, leadOnly: false };
      case "get_answer_hold": return { enabled: true, secs: 10 };
      case "list_nerd_fonts": return [];
      case "plan_usage": return usage;
      case "list_skills": return [];
      case "list_models": {
        const models: Record<string, string[]> = {
          grok: ["grok-4", "grok-4-fast"], claude: ["opus", "sonnet"], codex: ["gpt-5.5", "gpt-5.5-mini"],
        };
        const list = models[String(a.cli)] ?? [];
        return { models: list, default: list[0] ?? null, installed: true };
      }
      case "get_shared_memory": return "코드는 main에서 작업한다.\n머지는 CI가 통과한 뒤에 한다.";
      case "get_group_memory": return "";
      case "get_pins": return ["https://github.com/acme/app/pull/131"];
      case "get_archive_drops": return [];
      case "drop_archive_items": return (a.keys as string[]) ?? [];
      case "feedback_get": return mockFeedback.get(String(a.agent)) ?? { marks: [] };
      case "feedback_rate": {
        const agent = String(a.agent);
        const id = String(a.id);
        const fb = mockFeedback.get(agent) ?? { marks: [] };
        const marks = fb.marks.filter((m) => m.id !== id);
        if (a.up !== null && a.up !== undefined) {
          const up = Boolean(a.up);
          marks.push({ id, up, reason: up ? "" : String(a.reason ?? ""), quote: String(a.quote ?? ""), ts: Date.now() });
        }
        const next = { ...fb, marks };
        mockFeedback.set(agent, next);
        return next;
      }
      case "feedback_lesson_put": {
        const text = String(a.text ?? "").slice(0, 80);
        const keep = Boolean(a.keep);
        return mockLessons(String(a.agent), (ls) =>
          a.id
            ? ls.map((l) => (l.id === a.id ? { ...l, text, keep, own: true } : l))
            : [...ls, { id: `l${Date.now()}`, keep, text, count: 1, last: Date.now(), own: true }],
        );
      }
      case "feedback_lesson_pin":
        return mockLessons(String(a.agent), (ls) => ls.map((l) => (l.id === a.id ? { ...l, pinned: Boolean(a.pinned) } : l)));
      case "feedback_lesson_remove":
        return mockLessons(String(a.agent), (ls) => ls.filter((l) => l.id !== a.id));
      case "feedback_lesson_restore":
        return mockLessons(String(a.agent), (ls) => ls.map((l) => (l.id === a.id ? { ...l, dropped: false } : l)));
      case "feedback_reads": return mockReads(mockFeedback.get(String(a.agent)) ?? { marks: [] });
      case "link_states": {
        const known: Record<string, { kind: string; state: string; title: string }> = {
          "https://github.com/acme/app/pull/128": { kind: "pr", state: "merged", title: "Fold the sidebar down to faces" },
          "https://github.com/acme/app/issues/121": { kind: "issue", state: "closed", title: "Sidebar takes too much room" },
          "https://github.com/acme/app/pull/131": { kind: "pr", state: "open", title: "Move focus to search when the rail unfolds" },
        };
        return (a.urls as string[]).map((url) => ({ url, ...(known[url] ?? {}) }));
      }
      case "file_states": return (a.paths as string[]).map(() => "exists");
      case "read_text_file": {
        const path = String(a.path);
        if (!path.endsWith(".ts") && !path.endsWith(".tsx")) throw `not found: ${path}`;
        const text = sources[path.split("/").pop() ?? ""] ?? fontPrefSource;
        return { path: path.startsWith("~") ? path.replace("~", "/Users/ada") : path, text, size: text.length, truncated: false };
      }
      case "peek_pending_focus":
      case "take_pending_focus": return null;
      case "search_crew": return [];
      case "remote_list": return remotes;
      case "remote_probe": return probe;
      case "remote_join": return "rep";
      case "team_memory_get": return { text: "- 금요일 오후에는 배포하지 않아요\n- API 스펙: docs/api.md", version: 4 };
      case "team_memory_set": return true;
      // `?shot=mobile`: mobile access on, one phone connected, and a new code.
      case "mobile_status": return mobile;
      case "mobile_pair": return { code: "482916", expiresIn: 300, url: `${mobile.urls[0]}/?pair=482916`, qrSvg: pairQr };
      case "plugin:app|version": return "0.4.1";
      case "plugin:updater|check": return null;
      default: return null;
    }
  },
  { shouldMockEvents: true },
);

await import("./main");

function key(k: string, shift = false) {
  window.dispatchEvent(new KeyboardEvent("keydown", { key: k, metaKey: true, shiftKey: shift, bubbles: true }));
}

function when(find: () => HTMLElement | null, then: (el: HTMLElement) => void) {
  const tick = () => {
    const el = find();
    if (el) then(el);
    else setTimeout(tick, 50);
  };
  tick();
}

when(
  () => document.querySelector<HTMLElement>(".composer, textarea"),
  () => {
    if (shot === "window") when(() => document.querySelector<HTMLElement>(".note-run-head"), (el) => el.click());
    if (shot === "subs") {
      // `&open=1`: the header's list. `&open=2`: the thread's line, opened.
      if (params.get("open") === "1") when(() => document.querySelector<HTMLElement>(".head-sub"), (el) => el.click());
      if (params.get("open") === "2") when(() => document.querySelector<HTMLElement>(".sub-run-head"), (el) => el.click());
    }
    if (shot === "type" && params.get("page") === "settings") {
      key(",");
      when(() => document.querySelector<HTMLElement>('[data-section="display"]'), (el) => el.click());
    }
    if (shot === "new-bot") key("n");
    // `?shot=phone-list` at phone width: the bot list, opened from the header.
    if (shot === "phone-list") when(() => document.querySelector<HTMLElement>(".head-rail"), (el) => el.click());
    if (shot === "mobile") {
      key(",");
      when(() => document.querySelector<HTMLElement>('[data-section="mobile"]'), (el) => {
        el.click();
        when(
          () => [...document.querySelectorAll<HTMLElement>(".mobile-settings button.ghost")].find((b) => b.textContent === "연결 코드 만들기") ?? null,
          (make) => {
            make.click();
            // The code and its QR sit low on the page: bring them up.
            when(() => document.querySelector<HTMLElement>(".mobile-pair"), (pair) => pair.scrollIntoView({ block: "center" }));
          },
        );
      });
    }
    if (shot === "routines") key("R", true);
    if (shot === "archive") {
      key("i");
      when(
        () => [...document.querySelectorAll<HTMLElement>(".pane-tabs button")].find((b) => b.textContent === "보관함") ?? null,
        (tab) => tab.click(),
      );
    }
    if (shot === "remote-add" || shot === "remote-join") {
      document.querySelector<HTMLElement>(".search-row .icon-btn:last-child")?.click();
      when(
        () => [...document.querySelectorAll<HTMLElement>(".ctx.open button")].find((b) => b.textContent === "원격 봇 추가") ?? null,
        (el) => {
          el.click();
          if (shot !== "remote-join") return;
          when(() => document.querySelector<HTMLInputElement>("#remote-address"), (input) => {
            const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
            set?.call(input, "router.acme.dev");
            input.dispatchEvent(new Event("input", { bubbles: true }));
            when(
              () => [...document.querySelectorAll<HTMLElement>(".modal.open .primary")].find((b) => b.textContent === "확인") ?? null,
              (ok) => ok.click(),
            );
          });
        },
      );
    }
    if (shot === "remote-settings") {
      key(",");
      when(() => document.querySelector<HTMLElement>('[data-section="remote"]'), (el) => {
        el.click();
        // `&open=acme` unfolds that router's card.
        const open = params.get("open");
        if (open) {
          when(
            () => document.querySelector<HTMLElement>(`.remote-card[aria-label="${open}"] .remote-card-head`),
            (head) => head.click(),
          );
        }
        // `#end` shows the bottom of the page: the team memo and Leave.
        if (location.hash !== "#end") return;
        setTimeout(() => document.querySelector(".settings-body")?.scrollTo(0, 9999), 300);
      });
    }
  },
);
