// Node 25 and later have their own `localStorage` and `sessionStorage`, which
// are undefined unless Node starts with `--localstorage-file`. Vitest puts a
// happy-dom window's names on the global only where the global has none (or
// the name is on its own short list), so Node's empty ones stayed and a DOM
// test found no storage: it failed on a newer Node and passed on CI's 22.
// A happy-dom test gets the storage a browser has, on every Node.
if ("happyDOM" in globalThis) {
  const { Storage } = await import("happy-dom");
  for (const name of ["localStorage", "sessionStorage"] as const) {
    if (typeof globalThis[name]?.getItem !== "function") {
      Object.defineProperty(globalThis, name, { value: new Storage(), configurable: true, writable: true });
    }
  }
}
