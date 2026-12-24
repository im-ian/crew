import { describe, expect, it } from "vitest";
import { dropShortcut, interpolate, makeT, translate } from "./i18n";
import { EN, KO } from "./locales";

describe("interpolate", () => {
  it("fills named slots and leaves unknown ones visible", () => {
    expect(interpolate("{name} 작업 중", { name: "봇" })).toBe("봇 작업 중");
    expect(interpolate("{a}-{b}", { a: 1, b: 2 })).toBe("1-2");
    expect(interpolate("{name} 작업 중")).toBe("{name} 작업 중");
    expect(interpolate("{missing}", { name: "봇" })).toBe("{missing}");
  });
});

describe("translate", () => {
  it("reads from the table for the chosen language", () => {
    expect(translate("ko", "settings.title")).toBe("설정");
    expect(translate("en", "settings.title")).toBe("Settings");
  });

  it("falls back to Korean for an unknown language", () => {
    // @ts-expect-error - a stored preference could be anything
    expect(translate("fr", "settings.title")).toBe("설정");
  });
});

describe("the user's name", () => {
  it("is 나 / You when unset", () => {
    expect(makeT("ko")("thread.you")).toBe("나");
    expect(makeT("en", "")("thread.you")).toBe("You");
  });

  it("replaces 나 / You in both languages and nothing else", () => {
    expect(makeT("ko", "민수")("thread.you")).toBe("민수");
    expect(makeT("en", "민수")("thread.you")).toBe("민수");
    expect(makeT("ko", "민수")("settings.title")).toBe("설정");
  });
});

describe("locale tables", () => {
  it("carry the same keys", () => {
    expect(Object.keys(EN).sort()).toEqual(Object.keys(KO).sort());
  });

  it("leave no entry empty", () => {
    for (const [key, value] of Object.entries({ ...KO })) {
      expect(value.trim(), `ko ${key}`).not.toBe("");
    }
    for (const [key, value] of Object.entries({ ...EN })) {
      expect(value.trim(), `en ${key}`).not.toBe("");
    }
  });

  it("use the same slots on both sides", () => {
    // A Korean slot may carry its particle ({name:이가}); the name is what matches.
    const slots = (s: string) => [...s.matchAll(/\{(\w+)(?::[^}]*)?\}/g)].map((m) => m[1]).sort();
    for (const key of Object.keys(KO) as (keyof typeof KO)[]) {
      expect(slots(EN[key]), key).toEqual(slots(KO[key]));
    }
  });

  it("let the slot pick the particle after a value", () => {
    // "{name}가" reads "민준가": write {name:이가}. After ")" a particle goes
    // with the word before the parentheses, so that one may stay fixed.
    const fixed = /\{\w+\}[’”"'」』\]]*(?:\((?:이|으)\)|(?:이에요|예요|이라|이랑|랑|으로|로|은|는|이|가|을|를|과|와)(?![가-힣]))/;
    for (const [key, value] of Object.entries(KO)) {
      expect(value, key).not.toMatch(fixed);
      for (const [, pair] of value.matchAll(/\{\w+:([^}]*)\}/g))
        expect(["은는", "이가", "을를", "과와", "으로"], key).toContain(pair);
    }
    for (const [key, value] of Object.entries(EN)) expect(value, key).not.toMatch(/\{\w+:/);
  });
});

describe("a particle slot", () => {
  it("adds the particle that follows the value", () => {
    expect(translate("ko", "header.waitingUser", { name: "민준" })).toBe("민준이 사용자 답을 기다리는 중");
    expect(translate("ko", "header.waitingUser", { name: "설계자" })).toBe("설계자가 사용자 답을 기다리는 중");
    expect(translate("ko", "picker.fileFailed", { name: "report.pdf" })).toBe("report.pdf를 올리지 못했어요.");
    expect(translate("ko", "picker.fileTooLarge", { name: "data.json" })).toBe("data.json은 100MB가 넘어요.");
    expect(translate("ko", "settings.update.available", { version: "v0.7.0" })).toBe("v0.7.0을 받을 수 있어요.");
    expect(translate("ko", "rest.tagCovered", { to: "claude" })).toBe("claude로 대체");
    expect(translate("en", "header.waitingUser", { name: "민준" })).not.toContain("민준이");
  });

  it("leaves a slot with no value as written", () => {
    expect(translate("ko", "header.waitingUser", {})).toContain("{name:이가}");
  });
});

describe("the phone calls the computer a PC", () => {
  const phone = [
    "settings.display.fromLaptop",
    "settings.font.note.web",
    "settings.codeFont.note.web",
    "settings.pushSkipWatching.note.on.web",
    "settings.pushSkipWatching.note.off.web",
    "webPush.hint",
    "webPush.insecure",
    "webPush.macOff",
    "webPush.deviceOff",
    "group.folderPhWeb",
    "composer.uploadOffline",
    "pair.expired",
    "pair.note",
    "pair.wrong",
    "pair.unreachable",
    "pair.passwordNote",
    "conn.laptopDown",
  ] as const satisfies readonly (keyof typeof KO)[];

  it("says PC, and not laptop, Mac, or 맥", () => {
    for (const key of phone) {
      expect(KO[key], `ko ${key}`).not.toMatch(/노트북|Mac|맥/);
      expect(EN[key], `en ${key}`).not.toMatch(/laptop|Mac/);
      expect(KO[key], `ko ${key}`).toMatch(/PC/);
      expect(EN[key], `en ${key}`).toMatch(/PC/);
    }
  });

  it("leaves the desktop app's own Mac wording", () => {
    expect(KO["settings.font.note"]).toContain("이 Mac");
    expect(KO["settings.font.missing"]).toContain("이 Mac");
    expect(KO["settings.codeFont.note"]).toContain("이 Mac");
    expect(KO["settings.theme.note.system"]).toBe("맥 외관 설정을 따라요.");
    expect(KO["settings.pushSkipWatching.note.on"]).toContain("Mac의 Crew 창");
    expect(EN["settings.theme.note.system"]).toContain("Mac");
    expect(KO["picker.localTime"]).toBe("이 Mac 시간");
  });

  it("says the phone follows its own appearance and clock", () => {
    expect(KO["settings.theme.note.system.web"]).toBe("이 휴대폰의 외관 설정을 따라요.");
    expect(EN["settings.theme.note.system.web"]).toBe("Follows this phone's appearance setting.");
    expect(KO["picker.localTime.web"]).toBe("이 휴대폰 시간");
    expect(EN["picker.localTime.web"]).toBe("This phone's time");
  });

  it("names Windows on the Windows app and keeps Mac on the Mac app", () => {
    expect(KO["settings.font.note.win"]).toContain("이 PC");
    expect(KO["settings.font.missing.win"]).toContain("이 PC");
    expect(KO["settings.codeFont.note.win"]).toContain("이 PC");
    expect(KO["settings.theme.note.system.win"]).toBe("Windows 외관 설정을 따라요.");
    expect(EN["settings.theme.note.system.win"]).toBe("Follow your Windows appearance setting.");
    expect(KO["settings.pushSkipWatching.note.on.win"]).toContain("PC의 Crew 창");
    expect(KO["picker.localTime.win"]).toBe("이 PC 시간");
    expect(EN["picker.localTime.win"]).toBe("This PC's time");
    for (const key of [
      "settings.font.note.win",
      "settings.font.missing.win",
      "settings.codeFont.note.win",
      "settings.theme.note.system.win",
      "settings.pushSkipWatching.note.on.win",
      "settings.pushSkipWatching.note.off.win",
      "picker.localTime.win",
    ] as const) {
      expect(KO[key], key).not.toMatch(/Mac|맥/);
      expect(EN[key], key).not.toMatch(/\bMac\b/);
    }
  });
});

describe("dropShortcut", () => {
  it("drops a shortcut at the end of a label, for touch", () => {
    expect(dropShortcut("검색 ⌘F")).toBe("검색");
    expect(dropShortcut("멈추고 바로 보내기 ⌘⇧↩")).toBe("멈추고 바로 보내기");
    expect(dropShortcut("중지 ⌘.")).toBe("중지");
    expect(dropShortcut("Bot info ⌘I")).toBe("Bot info");
  });

  it("leaves text that only mentions a shortcut", () => {
    const note = "창 전체를 키우거나 줄이려면 ⌘+ / ⌘−를 누르세요.";
    expect(dropShortcut(note)).toBe(note);
    expect(dropShortcut("메시지")).toBe("메시지");
  });

  it("is what a touch t() gives", () => {
    expect(makeT("ko", "", true)("header.botInfo")).toBe("봇 정보");
    expect(makeT("ko")("header.botInfo")).toBe("봇 정보 ⌘I");
  });
});

describe("Korean copy style", () => {
  // What is pressed or names a setting, not a sentence said to the user.
  const noPeriod: (keyof typeof KO)[] = [
    "feedback.up",
    "feedback.down",
    "feedback.reason.wrong",
    "feedback.reason.long",
    "feedback.reason.offTask",
    "feedback.reason.noAsk",
    "subCleanup.idle",
  ];

  it("ends every sentence with a period", () => {
    const bare = Object.entries(KO)
      .filter(([key, value]) => /[요다죠]$/.test(value) && !(noPeriod as string[]).includes(key))
      .map(([key]) => key);
    expect(bare).toEqual([]);
  });

  it("speaks in ~해요, not ~합니다", () => {
    const formal = Object.entries(KO)
      .filter(([, value]) => /니다|니까|십시오/.test(value))
      .map(([key]) => key);
    expect(formal).toEqual([]);
  });
});
