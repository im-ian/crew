import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

function minor(version: string): string {
  return version.split(".").slice(0, 2).join(".");
}

describe("the Tauri packages", () => {
  // `tauri build` stops when the npm package and the Rust crate differ in
  // major or minor, and it does so on the release runner, after the tag. An
  // install that pulls @tauri-apps/api ahead of the crate must fail here.
  it("keep the npm api package on the minor of the Rust crate", () => {
    const cargo = readFileSync(new URL("../../../../Cargo.lock", import.meta.url), "utf8");
    const crate = /\[\[package\]\]\nname = "tauri"\nversion = "([^"]+)"/.exec(cargo)?.[1];
    const lock = JSON.parse(readFileSync(new URL("../package-lock.json", import.meta.url), "utf8"));
    const api = lock.packages["node_modules/@tauri-apps/api"].version as string;
    expect(crate, "tauri is in Cargo.lock").toBeTruthy();
    expect(minor(api), `@tauri-apps/api ${api} against tauri ${crate}`).toBe(minor(crate!));
  });
});
