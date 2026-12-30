import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, posix } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { RUST_READS, UI, changedPaths, isUiOrDoc, needsRust } from "./ci-rust-needed.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const script = join(root, "scripts/ci-rust-needed.mjs");

test("only the UI or the docs: no Rust check", () => {
  assert.equal(needsRust(["crates/crew/ui/src/styles.css", "crates/crew/ui/public/push-sw.js"]), false);
  assert.equal(needsRust(["docs/design.md", "docs/readme/window.png", "README.md", "release-notes/0.22.2.md"]), false);
  assert.equal(needsRust(["crates/crew/ui/src/App.tsx", "docs/design.md"]), false);
});

test("one file outside them, or one Rust reads, runs it", () => {
  const ui = "crates/crew/ui/src/App.tsx";
  for (const path of [
    "crates/crew/src/config.rs",
    "crates/crew/build.rs",
    "crates/crew/tauri.conf.json",
    "crates/crew/uix/a.ts",
    "crates/tiny_http/src/lib.rs",
    "Cargo.lock",
    "agents.example.json",
    "scripts/install-macos.sh",
    ".github/workflows/ci.yml",
    "docsx/a.txt",
    ...RUST_READS,
  ]) {
    assert.equal(needsRust([path]), true, path);
    assert.equal(needsRust([ui, path]), true, path);
  }
});

test("nothing found is not known, so it runs", () => assert.equal(needsRust([]), true));

test("what only Windows runs or builds from runs it", () => {
  for (const path of [
    "scripts/windows-smoke.ps1",
    "scripts/windows-check.sh",
    "scripts/e2e/windows-e2e.mjs",
    "crates/crew/tauri.windows.conf.json",
    "crates/crew/icons/icon.ico",
    ".github/workflows/e2e-windows.yml",
  ]) {
    assert.ok(tracked.has(path), `${path} is gone: name what took its place`);
    assert.equal(needsRust([path]), true, path);
  }
});

// ---- what changed, from a real merge ---------------------------------------

/** A repository at the merge GitHub checks out for a pull request. */
function merged(t, change, { onMain = () => {} } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "ci-rust-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const git = (...args) =>
    execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...args], {
      cwd: dir,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  const write = (path, text) => {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), text);
  };
  const commit = () => {
    git("add", "-A");
    git("commit", "-q", "--allow-empty", "-m", "c");
  };
  git("init", "-q", "-b", "main");
  write("crates/crew/src/a.rs", "fn a() {}\n// a line to know the file by\n");
  write("crates/crew/ui/src/b.ts", "export {};\n// a line to know the file by\n");
  commit();
  git("checkout", "-q", "-b", "pr");
  change({ dir, write });
  commit();
  const head = git("rev-parse", "HEAD");
  git("checkout", "-q", "main");
  onMain({ dir, write });
  commit();
  git("merge", "-q", "--no-ff", "-m", "merge", "pr");
  return { dir, head, git };
}

/** What the job hands the next one. */
function output(dir, head) {
  const file = join(dir, ".git/ci-output");
  writeFileSync(file, "");
  const ran = spawnSync(process.execPath, [script], {
    cwd: dir,
    encoding: "utf8",
    env: { ...process.env, PR_HEAD: head, GITHUB_OUTPUT: file },
  });
  assert.equal(ran.status, 0, ran.stderr);
  return readFileSync(file, "utf8").trim();
}

test("reads the pull request's own files, not what main got since", (t) => {
  const { dir, head } = merged(t, ({ write }) => write("crates/crew/ui/src/한글 이름.ts", "x"), {
    onMain: ({ write }) => write("crates/crew/src/new.rs", "x"),
  });
  assert.deepEqual(changedPaths(head, dir), ["crates/crew/ui/src/한글 이름.ts"]);
  assert.equal(output(dir, head), "rust=false");
});

test("a Rust file moved into the UI counts at its old path", (t) => {
  const { dir, head } = merged(t, ({ dir }) => {
    renameSync(join(dir, "crates/crew/src/a.rs"), join(dir, "crates/crew/ui/src/a.rs"));
  });
  assert.deepEqual(changedPaths(head, dir), ["crates/crew/src/a.rs", "crates/crew/ui/src/a.rs"]);
  assert.equal(output(dir, head), "rust=true");
});

test("a deleted file counts", (t) => {
  const rust = merged(t, ({ dir }) => rmSync(join(dir, "crates/crew/src/a.rs")));
  assert.equal(output(rust.dir, rust.head), "rust=true");
  const ui = merged(t, ({ dir }) => rmSync(join(dir, "crates/crew/ui/src/b.ts")));
  assert.equal(output(ui.dir, ui.head), "rust=false");
});

test("a change that cannot be read runs the check", (t) => {
  const ui = merged(t, ({ write }) => write("crates/crew/ui/src/c.ts", "x"));
  // Not the pull request's commit, none, no merge, and no repository.
  assert.equal(output(ui.dir, "0".repeat(40)), "rust=true");
  assert.equal(output(ui.dir, ""), "rust=true");
  ui.git("checkout", "-q", "pr");
  assert.equal(output(ui.dir, ui.head), "rust=true");
  rmSync(join(ui.dir, ".git/HEAD"));
  assert.equal(output(ui.dir, ui.head), "rust=true");
  // A pull request that changes nothing.
  const none = merged(t, () => {});
  assert.equal(output(none.dir, none.head), "rust=true");
});

// ---- the list against the Rust code ----------------------------------------

const TOKEN =
  /\/\/[^\n]*|\/\*[\s\S]*?\*\/|(?<![A-Za-z0-9_])b?r(#*)"([\s\S]*?)"\1|"((?:[^"\\]|\\[\s\S])*)"|'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])'/gu;

/** The strings of a Rust file, its comments left out. */
const strings = (source) => [...source.matchAll(TOKEN)].map((m) => m[2] ?? m[3]).filter((s) => s !== undefined);

/**
 * The UI files and docs a Rust or Cargo file names, and the folders of them:
 * what `include_str!` takes, what a test opens, what build.rs watches. A path
 * is looked for from the file, from its crate (where tests run, and what
 * `CARGO_MANIFEST_DIR` is), and from the root.
 */
function named(file, source, tracked, folders) {
  const crate = file.split("/").slice(0, 2).join("/");
  const found = { files: new Set(), folders: new Set() };
  for (const literal of strings(source)) {
    // `cargo:rerun-if-changed=…`, and `format!("{}/…")` or `concat!(env!(…), "/…")`.
    const path = literal.replace(/^cargo::?rerun-if-changed=/, "").replace(/^\{[^}]*\}/, "").replace(/^\/+/, "");
    if (!path || path.includes("\n")) continue;
    const from = [posix.dirname(file), crate, ...(path.includes("/") ? ["."] : [])];
    for (const base of from) {
      const at = posix.join(base, path).replace(/\/$/, "");
      if (tracked.has(at) && isUiOrDoc(at)) found.files.add(at);
      if (folders.has(at) && isUiOrDoc(`${at}/`)) found.folders.add(at);
    }
  }
  return found;
}

const tracked = new Set(
  execFileSync("git", ["ls-files", "-z"], { cwd: root, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 })
    .split("\0")
    .filter(Boolean),
);
const folders = new Set();
for (const file of tracked) {
  for (let dir = posix.dirname(file); dir !== "."; dir = posix.dirname(dir)) folders.add(dir);
}

/** A folder named without reading files the list does not have. */
const FOLDERS = {
  // Built into the app. The UI check builds the same bundle.
  "crates/crew/build.rs": ["crates/crew/ui", "crates/crew/ui/src"],
  // Starts Vite there in a development build. No test does.
  "crates/crew/src/ui_dev.rs": ["crates/crew/ui"],
  // A folder of the same name in a test's own temporary folder.
  "crates/crew/src/files.rs": ["crates/crew/ui"],
  // A part of a link's address.
  "crates/crew/src/archive_index.rs": ["docs"],
};

test("the list has every UI file and doc the Rust side reads, and no other", () => {
  const reads = new Set();
  for (const file of tracked) {
    if (!/^crates\/[^/]+\/(.*\.rs|Cargo\.toml|tauri[^/]*\.json)$/.test(file) || file.startsWith(UI)) continue;
    const found = named(file, readFileSync(join(root, file), "utf8"), tracked, folders);
    for (const path of found.files) {
      reads.add(path);
      assert.ok(needsRust([path]), `${file} names ${path}: add it to RUST_READS in scripts/ci-rust-needed.mjs`);
    }
    for (const folder of found.folders) {
      assert.ok(
        FOLDERS[file]?.includes(folder),
        `${file} names the folder ${folder}: add the files it reads to RUST_READS, then the folder to FOLDERS here`,
      );
    }
  }
  assert.deepEqual([...reads].sort(), [...RUST_READS].sort());
});

test("finds a file however the Rust code names it", () => {
  const css = "crates/crew/ui/src/styles.css";
  const at = "crates/crew/src/deep/mod.rs";
  for (const source of [
    'include_str!("../../ui/src/styles.css")',
    'include_bytes!(\n    "../../ui/src/styles.css"\n)',
    'include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/src/styles.css"))',
    'fs::read_to_string("ui/src/styles.css")',
    'fs::read(r#"ui/src/styles.css"#)',
    'format!("{}/ui/src/styles.css", env!("CARGO_MANIFEST_DIR"))',
    'root.join("crates/crew/ui/src/styles.css")',
    `let quote = '"'; let life: &'static str = "ui/src/styles.css";`,
    'println!("cargo:rerun-if-changed=ui/src/styles.css")',
  ]) {
    assert.deepEqual([...named(at, source, tracked, folders).files], [css], source);
  }
  assert.deepEqual([...named(at, '.join("ui").join("src").join(name)', tracked, folders).folders], ["crates/crew/ui"]);
  assert.deepEqual([...named(at, 'include_str!("../../../../docs/cli.md")', tracked, folders).files], ["docs/cli.md"]);
  const said = named(at, "// \"ui/src/styles.css\"\n/* include_str!(\"../../ui/src/styles.css\") */", tracked, folders);
  assert.equal(said.files.size, 0);
});

// ---- the workflow ----------------------------------------------------------

const workflow = readFileSync(join(root, ".github/workflows/ci.yml"), "utf8");

/** A job's lines, from its key to the next job. */
function job(key) {
  const [, body] = workflow.match(new RegExp(`\\n  ${key}:\\n((?:(?:    .*)?\\n)+)`)) ?? [];
  assert.ok(body, `no job ${key}`);
  return body;
}

/** A job skipped on a clear "false" only, not on a failed or missing answer. */
const SKIPPABLE =
  /^    if: \$\{\{ !cancelled\(\) && \(needs\.changes\.result != 'success' \|\| needs\.changes\.outputs\.rust != 'false'\) \}\}$/m;

test("the Windows checks are skipped as the macOS one is", () => {
  for (const key of ["rust-macos", "windows"]) {
    assert.match(job(key), /^    needs: changes$/m, key);
    assert.match(job(key), SKIPPABLE, key);
  }
});

test("the required check always runs, and waits for the macOS one", () => {
  const gate = job("rust");
  assert.match(gate, /^    name: Rust$/m);
  assert.match(gate, /^    if: always\(\)$/m);
  assert.match(gate, /^    needs: \[changes, rust-macos\]$/m);
  assert.match(job("changes"), /^    if: github\.event_name == 'pull_request'$/m);
});

test("the required check passes on a passed macOS check, or one skipped for a UI change", () => {
  const [, block] = job("rust").match(/\n        run: \|\n((?:          .*\n)+)/) ?? [];
  const passes = (CHANGES, NEEDED, MACOS) =>
    spawnSync("bash", ["-e", "-c", block.replace(/^ {10}/gm, "")], { env: { PATH: process.env.PATH, CHANGES, NEEDED, MACOS } })
      .status === 0;
  const results = ["success", "failure", "cancelled", "skipped", ""];
  for (const changes of results) {
    for (const needed of ["true", "false", ""]) {
      for (const macos of results) {
        const want = macos === "success" || (macos === "skipped" && changes === "success" && needed === "false");
        assert.equal(passes(changes, needed, macos), want, JSON.stringify({ changes, needed, macos }));
      }
    }
  }
});
