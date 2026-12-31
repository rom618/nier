import { isDesktop } from "../api/client";
import { withoutHeld } from "../logic/formHold";
import { type Note, dueNotes, emptyMemo } from "../logic/notify";
import { openTopic } from "./actions";
import { currentTopicId } from "./selectors";
import { getState, subscribe } from "./store";

const plugin = () => import("@tauri-apps/plugin-notification");

async function send(note: Note) {
  if (navigator.userAgent.includes("Windows")) {
    const { invoke } = await import("@tauri-apps/api/core");
    if (await invoke<boolean>("notify_topic", { topic: note.topic, title: note.title, body: note.body })) return;
  }
  const m = await plugin();
  m.sendNotification({ title: note.title, body: note.body, extra: { topic: note.topic } });
}

async function jump(topic: number) {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const w = getCurrentWindow();
  await w.unminimize();
  await w.show();
  await w.setFocus();
  openTopic(topic);
}

function showLinked(topic: number) {
  const found = getState().topics.find((t) => t.id === topic);
  if (found?.state === "active" || found?.state === "paused") void jump(topic);
}

function onceLoaded(run: () => void): () => void {
  const ready = () => getState().loaded && !getState().loadError;
  if (ready()) {
    run();
    return () => undefined;
  }
  const off = subscribe(() => {
    if (!ready()) return;
    off();
    run();
  });
  return off;
}

function installLinks(): () => void {
  let stopped = false;
  let unlisten: (() => void) | undefined;
  let offLoaded: (() => void) | undefined;
  // The desktop app keeps the number until it is asked for, which waits for the topics to be there.
  const take = () => {
    offLoaded?.();
    offLoaded = onceLoaded(() => {
      void import("@tauri-apps/api/core")
        .then((m) => m.invoke<number | null>("pending_topic"))
        .then((topic) => {
          if (topic !== null) showLinked(topic);
        });
    });
  };
  void import("@tauri-apps/api/event")
    .then((m) => m.listen("open-topic", take))
    .then((off) => {
      if (stopped) off();
      else {
        unlisten = off;
        take();
      }
    });
  return () => {
    stopped = true;
    offLoaded?.();
    unlisten?.();
  };
}

export function installNotifications(): () => void {
  if (!isDesktop()) return () => undefined;
  const memo = emptyMemo();
  let primed = false;
  let stopped = false;
  let unlisten: (() => void) | undefined;
  void plugin()
    .then((m) => m.onAction((a) => {
      const topic = Number(a.notification?.extra.topic);
      if (topic) void jump(topic);
    }))
    .then((l) => {
      if (stopped) void l.unregister();
      else unlisten = () => void l.unregister();
    });
  const tick = () => {
    const s = getState();
    if (!s.loaded) return;
    const focused = document.hasFocus() && document.visibilityState === "visible" && s.view === "chat" ? currentTopicId(s) : null;
    const notes = dueNotes(s.topics, withoutHeld(s.items, s.formHold), s.events, Date.now(), s.prefs.notifyAfter, focused, memo);
    if (!primed) {
      primed = true;
      return;
    }
    if (!s.prefs.notify || s.readOnly || !notes.length) return;
    for (const note of notes) void send(note);
  };
  const offLinks = installLinks();
  const timer = setInterval(tick, 5000);
  tick();
  return () => {
    stopped = true;
    clearInterval(timer);
    unlisten?.();
    offLinks();
  };
}
