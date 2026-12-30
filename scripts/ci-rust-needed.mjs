#!/usr/bin/env node

// Whether a pull request needs the macOS Rust check and the Windows checks
// (.github/workflows/ci.yml). One that changes only the UI or the docs does
// not. Whatever is not known to be safe to skip runs them.

import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export const UI = "crates/crew/ui/";

/**
 * UI files the Rust side reads: a change to one runs the checks. The test next
 * to this file finds them in the Rust code, and fails when this list differs.
 */
export const RUST_READS = [
  // include_str! in a Rust test
  "crates/crew/ui/src/avatar.ts",
  "crates/crew/ui/src/koParticle.cases.json",
  // build.rs, which builds the UI into the app
  "crates/crew/ui/index.html",
  "crates/crew/ui/package-lock.json",
  "crates/crew/ui/package.json",
  "crates/crew/ui/tsconfig.json",
  "crates/crew/ui/vite.config.ts",
];

/** The UI and the docs, whether or not Rust reads the file. */
export function isUiOrDoc(path) {
  return path.startsWith(UI) || path.startsWith("docs/") || path.endsWith(".md");
}

/** No paths means the change is not known, so the checks run. */
export function needsRust(paths) {
  return paths.length === 0 || paths.some((path) => !isUiOrDoc(path) || RUST_READS.includes(path));
}

/**
 * What the pull request changes. GitHub checks out its merge into the base:
 * the first parent is the base, the second the pull request's own commit.
 * Without renames, a moved file is its old path and its new one.
 */
export function changedPaths(prHead, cwd = process.cwd()) {
  const git = (...args) => execFileSync("git", args, { cwd, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  const [, ...parents] = git("rev-list", "--parents", "-n", "1", "HEAD").trim().split(" ");
  if (parents.length !== 2 || parents[1] !== prHead) {
    throw new Error(`HEAD is not the merge of ${prHead || "a pull request"}`);
  }
  return git("diff", "--name-only", "--no-renames", "-z", parents[0], "HEAD").split("\0").filter(Boolean);
}

function main() {
  let rust = true;
  try {
    const paths = changedPaths(process.env.PR_HEAD ?? "");
    rust = needsRust(paths);
    console.log(`${paths.length} changed:\n${paths.join("\n")}`);
  } catch (err) {
    console.log(`::warning::Could not tell what changed, so the macOS and Windows checks run: ${err.message.split("\n")[0]}`);
  }
  console.log(rust ? "The macOS and Windows checks run." : "Only the UI or the docs changed: no macOS or Windows check.");
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `rust=${rust}\n`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
