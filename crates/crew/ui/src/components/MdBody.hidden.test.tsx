/**
 * @vitest-environment happy-dom
 */
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../transport", async (real) => ({
  ...(await real<typeof import("../transport")>()),
  fileSrc: (path: string) => `asset://localhost${path}`,
}));
import { LocaleProvider } from "../LocaleContext";
import { primeShownMedia, resetShownMedia } from "../hiddenMedia";
import { MdBody } from "./MdBody";
import { FileView } from "./FileView";

function draw(text: string) {
  return renderToStaticMarkup(
    <LocaleProvider>
      <MdBody text={text} agents={[]} />
    </LocaleProvider>,
  );
}

const DIR = "/Users/me/proj/figma-size-layout/.claude/artifacts";
const COPY = "/Users/me/Library/Application Support/crew/uploads/hidden-media";

afterEach(() => resetShownMedia());

describe("a picture under a hidden folder", () => {
  it("shows an album from the copies the Mac made", () => {
    for (const n of ["a", "b", "c"]) primeShownMedia(`${DIR}/${n}.png`, { path: `${COPY}/${n}.png` });
    const html = draw(`![one](${DIR}/a.png)\n![two](${DIR}/b.png)\n![three](${DIR}/c.png)`);
    expect(html).toContain('<div class="md-gallery" data-count="3">');
    for (const n of ["a", "b", "c"]) expect(html).toContain(`src="asset://localhost${COPY}/${n}.png"`);
    expect(html).not.toContain(`src="asset://localhost${DIR}`);
    expect(html).not.toContain("md-missing");
  });

  it("holds the picture's place while the copy is on its way", () => {
    const html = draw(`![shot](${DIR}/wait.png)`);
    expect(html).toContain('class="md-img-wait"');
    expect(html).not.toContain("<img");
  });

  it("says why it cannot be shown, with the path, in place of an empty box", () => {
    const cases = [
      ["/Users/me/.ssh/x.png", "sensitive", "민감한 폴더 안이라 보여 줄 수 없어요: /Users/me/.ssh/x.png"],
      [`${DIR}/notes.png`, "notMedia", `그림·영상 파일이 아니에요: ${DIR}/notes.png`],
      [`${DIR}/huge.png`, "tooLarge", `50MB가 넘어 보여 줄 수 없어요: ${DIR}/huge.png`],
      [`${DIR}/gone.png`, "missing", `찾을 수 없어요: ${DIR}/gone.png`],
      ["/opt/.x/a.png", "hidden", "숨김 폴더 안이라 보여 줄 수 없어요: /opt/.x/a.png"],
    ] as const;
    for (const [path, reason, note] of cases) {
      primeShownMedia(path, { reason });
      const html = draw(`![shot](${path})`);
      expect(html).toContain('class="md-missing" role="note"');
      // A file that is not there has its mark before the words.
      expect(html).toContain(`${note}</span>`);
      expect(html).not.toContain("<img");
    }
  });

  it("says why in an album too, the other pictures still shown", () => {
    primeShownMedia(`${DIR}/a.png`, { path: `${COPY}/a.png` });
    primeShownMedia("/Users/me/.ssh/x.png", { reason: "sensitive" });
    const html = draw(`![a](${DIR}/a.png)\n![key](/Users/me/.ssh/x.png)`);
    expect(html).toContain(`src="asset://localhost${COPY}/a.png"`);
    expect(html).toContain("민감한 폴더 안이라 보여 줄 수 없어요");
  });

  it("plays a video from its copy", () => {
    primeShownMedia(`${DIR}/run.mp4`, { path: `${COPY}/run.mp4` });
    const html = draw(`![run](${DIR}/run.mp4)`);
    expect(html).toContain(`src="asset://localhost${COPY}/run.mp4#t=0.1"`);
  });

  it("leaves a picture outside any hidden folder as it was", () => {
    const html = draw("![shot](/Users/me/proj/shots/a.png)");
    expect(html).toContain('src="asset://localhost/Users/me/proj/shots/a.png"');
  });

  it("is shown from its copy beside the chat, or says why not", () => {
    const view = (path: string) =>
      renderToStaticMarkup(
        <LocaleProvider>
          <FileView files={[{ path }]} at={0} onPick={() => {}} onCloseTab={() => {}} onClose={() => {}} />
        </LocaleProvider>,
      );
    primeShownMedia(`${DIR}/a.png`, { path: `${COPY}/a.png` });
    expect(view(`${DIR}/a.png`)).toContain(`<img class="file-media" src="asset://localhost${COPY}/a.png" alt="a.png"/>`);
    primeShownMedia(`${DIR}/big.mp4`, { reason: "tooLarge" });
    expect(view(`${DIR}/big.mp4`)).toContain(`50MB가 넘어 보여 줄 수 없어요: ${DIR}/big.mp4`);
  });
});
