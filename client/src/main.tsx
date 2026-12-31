import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { snapAfterWheel } from "./logic/scrollSnap";
import { OptionsWindow } from "./components/OptionsWindow";
import { PairPhone } from "./components/PairPhone";
import { pairCodeOf } from "./logic/phones";
import { parsePrefs } from "./logic/prefs";
import { setLanguage } from "./store/actions";
import { loadLocal } from "./store/store";
import "@fontsource/source-sans-3/400.css";
import "@fontsource/source-sans-3/600.css";
import "./tokens.css";
import "./app.css";

const away = () => {
  if (document.hidden || !document.hasFocus()) document.documentElement.dataset.away = "";
  else delete document.documentElement.dataset.away;
};
window.addEventListener("focus", away);
window.addEventListener("blur", away);
document.addEventListener("visibilitychange", away);
away();
snapAfterWheel(document);

const pairing = pairCodeOf(location.hash);
if (pairing !== null) history.replaceState(null, "", location.pathname + location.search);
window.addEventListener("hashchange", () => {
  if (pairCodeOf(location.hash) !== null) location.reload();
});

void setLanguage(parsePrefs(loadLocal("nier-prefs")).language).then(() =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      {pairing === null ? (
        <>
          <App />
          <OptionsWindow />
        </>
      ) : (
        <PairPhone code={pairing} />
      )}
    </StrictMode>,
  ),
);
