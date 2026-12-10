/**
 * The splash `index.html` draws on the first paint, before this bundle loads:
 * the app icon's four faces coming together. Loading moves it along; it shows
 * nothing it does not know. Each call is a no-op once it is gone, and on a page
 * that has none (a test, a catalog page).
 */
type SplashHandle = { stage(step: number): void; done(): void };

function handle(): SplashHandle | undefined {
  return (window as Window & { __crewSplash?: SplashHandle }).__crewSplash;
}

/** 1: the daemon answered, the faces come together. 2: the bot list is in. */
export function splashStage(step: 1 | 2) {
  handle()?.stage(step);
}

/** Loading is over, or something else takes the screen: the splash goes. */
export function splashDone() {
  handle()?.done();
}

/**
 * What the splash is told now. `connected` is null until the first ping is
 * answered, and false when the connection banner shows: then it goes, and the
 * banner says why. It also goes once the open chat's rows are in, or with no
 * chat to open.
 */
export function splashStep(state: {
  connected: boolean | null;
  listed: boolean;
  selected: string | null;
  messagesFor: string | null;
}): 0 | 1 | 2 | "done" {
  if (state.connected === false) return "done";
  if (state.listed && (!state.selected || state.messagesFor === state.selected)) return "done";
  if (state.listed) return 2;
  if (state.connected) return 1;
  return 0;
}
