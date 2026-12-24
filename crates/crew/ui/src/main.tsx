import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { PairGate } from "./components/PairGate";
import { LocaleProvider } from "./LocaleContext";
import { FeedbackToast } from "./components/Feedback";
import { installAppZoom } from "./appZoom";
import { api } from "./api";
import { watchAway } from "./away";
import { applyCodeFont, applyFont, installNerdFonts, loadCodeFont, loadFont } from "./fontPref";
import { applyFontSize, applyLeading, applyTracking, applyWeight, loadFontSize, loadLeading, loadTracking, loadWeight } from "./fontSize";
import { applyLocale, loadLocale } from "./i18n";
import { blockNativeMenu, installBubbleCopy } from "./nativeMenu";
import { applyTheme, loadThemePref } from "./theme";
import { isWeb } from "./web";
import { loadHomeDir } from "./homeDir";
import { watchViewport } from "./mobile";
import { watchPinchOpen } from "./pinchOpen";
import { applyDeviceText, followLaptopPrefs, mirrorDisplayPrefs } from "./displayPrefs";
import { followNotifyPrefs } from "./notifyPref";
import { saveLastChat } from "./lastChat";
import { takeChatFromUrl } from "./webPush";
import "./styles.css";

// Opened from a web notification: `/?chat=<bot>` is the chat to open first.
const notifiedChat = isWeb() ? takeChatFromUrl() : null;
if (notifiedChat) saveLastChat(notifiedChat);

applyTheme(loadThemePref());
applyFont(loadFont());
applyCodeFont(loadCodeFont());
void installNerdFonts(() => api.listNerdFonts());
// A phone's own settings show at once, before (or without) the laptop's answer.
if (isWeb()) {
  applyDeviceText();
} else {
  applyFontSize(loadFontSize());
  applyTracking(loadTracking());
  applyLeading(loadLeading());
  applyWeight(loadWeight());
}
applyLocale(loadLocale());
blockNativeMenu(document);
installBubbleCopy(document);
watchAway();
installAppZoom();
// Two fingers spreading over a small picture open it big, on a phone and a tablet.
watchPinchOpen();
// The laptop's window tells the daemon how it shows chat; a phone follows it.
mirrorDisplayPrefs();
followLaptopPrefs();
// The alert switches are the daemon's: read them, and again when the page returns.
followNotifyPrefs();
// A phone or tablet browser draws edge to edge (viewport-fit=cover) at any
// width: the safe-area rules in styles.css key off this class, and the
// viewport watch tells them when the keyboard is up.
if (isWeb()) {
  document.documentElement.classList.add("is-web");
  // Opened from the home screen: no browser bar, the page runs under the
  // status bar (styles.css darkens its strip in the light theme).
  const standalone =
    matchMedia("(display-mode: standalone)").matches ||
    (navigator as Navigator & { standalone?: boolean }).standalone === true;
  document.documentElement.classList.toggle("is-standalone", standalone);
  watchViewport();
}

// `~/…` in a bot's answer needs the home folder before the first chat draws.
void loadHomeDir().finally(() =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <LocaleProvider>
        {isWeb() ? (
          <PairGate>
            <App />
          </PairGate>
        ) : (
          <App />
        )}
        <FeedbackToast />
      </LocaleProvider>
    </StrictMode>,
  ),
);
