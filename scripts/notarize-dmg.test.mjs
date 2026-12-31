import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./notarize-dmg.sh", import.meta.url));

// Stands in for xcrun: notarytool prints a status, stapler fails `fails` times.
const XCRUN = `#!/bin/sh
echo "$1 $2" >> "$FAKE_CALLS"
case "$1" in
notarytool)
  echo "Current status: Accepted......Processing complete"
  echo "  status: $FAKE_STATUS"
  exit "$FAKE_SUBMIT_EXIT" ;;
stapler)
  [ "$(grep -c '^stapler' "$FAKE_CALLS")" -gt "$FAKE_STAPLE_FAILS" ] && exit 0
  exit "$FAKE_STAPLE_CODE" ;;
esac
`;

function run({ status = "Accepted", submitExit = 0, fails = 0, code = 65 } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "crew-notarize-"));
  try {
    writeFileSync(join(dir, "xcrun"), XCRUN);
    chmodSync(join(dir, "xcrun"), 0o755);
    const calls = join(dir, "calls");
    const result = spawnSync("bash", [script, "Crew.dmg"], {
      encoding: "utf8",
      env: {
        PATH: `${dir}:${process.env.PATH}`,
        APPLE_API_KEY_PATH: "key.p8",
        APPLE_API_KEY: "id",
        APPLE_API_ISSUER: "issuer",
        STAPLE_WAIT_SECS: "0",
        FAKE_CALLS: calls,
        FAKE_STATUS: status,
        FAKE_SUBMIT_EXIT: String(submitExit),
        FAKE_STAPLE_FAILS: String(fails),
        FAKE_STAPLE_CODE: String(code),
      },
    });
    const staples = readFileSync(calls, "utf8").split("\n").filter((line) => line === "stapler staple").length;
    return { code: result.status, staples };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

describe("notarize-dmg.sh", { skip: process.platform === "win32" }, () => {
  it("staples once when the ticket is there", () => {
    assert.deepEqual(run(), { code: 0, staples: 1 });
  });

  it("staples again while the ticket is late", () => {
    assert.deepEqual(run({ fails: 3 }), { code: 0, staples: 4 });
  });

  it("fails after six tries without a ticket", () => {
    assert.deepEqual(run({ fails: 99 }), { code: 65, staples: 6 });
  });

  it("does not try another stapler failure again", () => {
    assert.deepEqual(run({ fails: 99, code: 66 }), { code: 66, staples: 1 });
  });

  it("does not staple an image that was turned down", () => {
    assert.deepEqual(run({ status: "Invalid" }), { code: 1, staples: 0 });
  });

  it("does not staple when the submission failed", () => {
    assert.deepEqual(run({ submitExit: 70 }), { code: 70, staples: 0 });
  });
});
