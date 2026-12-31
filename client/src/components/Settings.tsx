import { useEffect, useState } from "react";
import { version } from "../../package.json";
import { serverLine } from "../logic/disk";
import { LANGS, type LanguageChoice, t } from "../lang";
import { getPlanPrices, getUpdate, health, isDesktop, savePlanPrice, startUpdate } from "../api/client";
import type { PlanPrice, UpdateStatus, UsageView } from "../api/types";
import { PROVIDERS, engineName } from "../logic/pool";
import { type Glass, NOTIFY_AFTER, type TextSize } from "../logic/prefs";
import { setModal, setPref, setTheme, showRules, showSort } from "../store/actions";
import { useStore } from "../store/store";
import { Phones } from "./Phones";
import { SetRow as Row } from "./Primitives";

function Seg<T extends string>({ id, value, options, onPick }: { id: string; value: T; options: [T, string][]; onPick: (v: T) => void }) {
  return (
    <div className="seg" id={id} role="group">
      {options.map(([v, label]) => (
        <button key={v} data-v={v} aria-pressed={value === v} onClick={() => onPick(v)}>
          {label}
        </button>
      ))}
    </div>
  );
}

const CURRENCIES = ["$", "€", "£"];

/** The engines read from their own sign-in that are paid by a plan: with a usage service or an API key there is no price to type. */
export function planEngines(usage: UsageView): string[] {
  return usage.engines.filter((e) => e.from === "sign_in" && e.key in PROVIDERS && !e.accounts.some((a) => a.state.kind === "api_key")).map((e) => e.key);
}

function PlanPriceRow({ engine, saved }: { engine: string; saved: PlanPrice | undefined }) {
  const [price, setPrice] = useState(saved ? String(saved.price) : "");
  const [currency, setCurrency] = useState(saved?.currency ?? CURRENCIES[0]);
  const [error, setError] = useState<string | null>(null);
  const save = (typed: string, unit: string) =>
    savePlanPrice(engine, { price: typed === "" ? null : Number(typed), currency: unit }).then(
      () => setError(null),
      (e: Error) => setError(e.message),
    );
  const named = { engine: engineName(engine) };
  const name = t("{engine} plan price", named);
  return (
    <Row title={name} hint={error ?? t("Per month. {name} does not give it. Empty: no money is shown.", { name: PROVIDERS[engine].name })}>
      <div className="price" data-engine={engine}>
        <input type="number" inputMode="decimal" min="0" aria-label={name} value={price} onChange={(e) => setPrice(e.target.value)} onBlur={() => save(price, currency)} />
        <select
          aria-label={t("{engine} plan price currency", named)}
          value={currency}
          onChange={(e) => {
            setCurrency(e.target.value);
            save(price, e.target.value);
          }}
        >
          {CURRENCIES.map((c) => (
            <option key={c}>{c}</option>
          ))}
        </select>
      </div>
    </Row>
  );
}

function PlanPrices() {
  const usage = useStore((s) => s.usage);
  const [saved, setSaved] = useState<PlanPrice[] | null>(null);
  const engines = planEngines(usage);
  useEffect(() => {
    getPlanPrices()
      .then(setSaved)
      .catch(() => {});
  }, []);
  if (!saved) return null;
  return engines.map((engine) => <PlanPriceRow key={engine} engine={engine} saved={saved.find((p) => p.engine === engine)} />);
}

export function updateLine(st: UpdateStatus): string | null {
  const s = st.state;
  if (!s || (s.state !== "failed" && s.state !== "rolled_back")) return null;
  const values = { error: s.error ?? s.step };
  return s.state === "rolled_back" ? t("Update rolled back: {error}", values) : t("Update failed: {error}", values);
}

export function checkLine(st: UpdateStatus): string | null {
  return st.check_error ? t("Could not check for updates: {error}", { error: st.check_error }) : null;
}

export function claudeLine(st: UpdateStatus): string | null {
  if (!st.claude_newer || !st.claude_version) return null;
  return t("Claude Code {version} is newer than the version this Nier was checked with ({checked}). Forms may look different until Nier updates.", { version: st.claude_version, checked: st.checked_with ?? "" });
}

function UpdateRow() {
  const [st, setSt] = useState<UpdateStatus | null>(null);
  const [starting, setStarting] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const running = starting || st?.state?.state === "running";
  const load = () =>
    getUpdate()
      .then(setSt)
      .catch(() => {});
  useEffect(() => {
    load();
  }, []);
  useEffect(() => {
    if (!running) return;
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  }, [running]);
  if (!st?.enabled) return null;
  const go = async () => {
    setStarting(true);
    setErr(null);
    try {
      await startUpdate();
      await load();
    } catch (e) {
      setErr(e instanceof Error ? e.message : t("could not start the update"));
    } finally {
      setStarting(false);
    }
  };
  const line = [err ?? updateLine(st), checkLine(st), claudeLine(st)].filter(Boolean).join(" ") || null;
  return (
    <Row title={t("Version {version}", { version: st.current })} hint={line ?? undefined}>
      {(st.available || running) && (
        <button className="btn" id="updateBtn" disabled={running} onClick={go}>
          {running ? t("Updating...") : t("Update to {version}", { version: st.latest ?? "" })}
        </button>
      )}
    </Row>
  );
}

export function Settings() {
  const theme = useStore((s) => s.theme);
  const prefs = useStore((s) => s.prefs);
  const readOnly = useStore((s) => s.readOnly);
  const phone = useStore((s) => s.phone);
  const [server, setServer] = useState<string>(() => t("checking"));
  useEffect(() => {
    health()
      .then((h) => setServer(serverLine(h)))
      .catch(() => setServer(t("not reachable")));
  }, []);
  const desktop = isDesktop();

  return (
    <section className="view page" id="v-settings">
      <div className="pin">
        <div className="phead">
          <h2>{t("Settings")}</h2>
        </div>

        <h3 className="seth">{t("Appearance")}</h3>
        <Row title={t("Language")} hint={t("Auto follows your computer")}>
          <Seg<LanguageChoice> id="setLanguage" value={prefs.language} options={[["auto", t("Auto")], ...LANGS]} onPick={(v) => setPref("language", v)} />
        </Row>
        <Row title={t("Theme")} hint={t("Auto follows your system")}>
          <Seg
            id="setTheme"
            value={theme}
            options={[
              ["light", t("Light##theme")],
              ["auto", t("Auto")],
              ["dark", t("Dark")],
            ]}
            onPick={setTheme}
          />
        </Row>
        <Row title={t("Transparency")} hint={desktop ? t("Lets your desktop show through the window") : t("Only in the desktop app")}>
          <Seg<Glass>
            id="setGlass"
            value={prefs.glass}
            options={[
              ["off", t("Off##glass")],
              ["light", t("Light##glass")],
              ["medium", t("Medium")],
              ["strong", t("Strong")],
            ]}
            onPick={(v) => setPref("glass", v)}
          />
        </Row>
        {desktop && prefs.glass !== "off" && (
          <Row title={t("Blur behind")} hint={t("Frosted or clear view of what is behind the window, on Hyprland only")}>
            <Seg
              id="setBlur"
              value={prefs.blur ? "on" : "off"}
              options={[
                ["on", t("Frosted")],
                ["off", t("Clear##blur")],
              ]}
              onPick={(v) => setPref("blur", v === "on")}
            />
          </Row>
        )}
        <Row title={t("Text size")}>
          <Seg<TextSize>
            id="setText"
            value={prefs.textSize}
            options={[
              ["small", t("Small")],
              ["default", t("Default")],
              ["large", t("Large")],
            ]}
            onPick={(v) => setPref("textSize", v)}
          />
        </Row>

        <h3 className="seth">{t("Conversation")}</h3>
        <Row title={t("Command details")} hint={t("Open the list of commands an agent ran, with their output")}>
          <Seg
            id="setDetail"
            value={prefs.detailOpen ? "open" : "folded"}
            options={[
              ["folded", t("Folded")],
              ["open", t("Open##details")],
            ]}
            onPick={(v) => setPref("detailOpen", v === "open")}
          />
        </Row>

        {desktop && !readOnly && (
          <>
            <h3 className="seth">{t("Notifications")}</h3>
            <Row title={t("Desktop notifications")} hint={t("When a topic needs you or a reply stays unread; a click opens the topic. Never for the topic you are looking at")}>
              <Seg
                id="setNotify"
                value={prefs.notify ? "on" : "off"}
                options={[
                  ["on", t("On")],
                  ["off", t("Off")],
                ]}
                onPick={(v) => setPref("notify", v === "on")}
              />
            </Row>
            {prefs.notify && (
              <Row title={t("Unread reply")} hint={t("Tell me when a reply has waited this long")}>
                <Seg
                  id="setNotifyAfter"
                  value={String(prefs.notifyAfter)}
                  options={NOTIFY_AFTER.map((m) => [String(m), t("{n} min", { n: m })])}
                  onPick={(v) => setPref("notifyAfter", Number(v) as (typeof NOTIFY_AFTER)[number])}
                />
              </Row>
            )}
          </>
        )}

        {!readOnly && !phone && <Phones />}

        <h3 className="seth">{t("Tools")}</h3>
        {!readOnly && !phone && <PlanPrices />}
        {!readOnly && !phone && (
          <Row title={t("Options")} hint={t("The optional parts of Nier")}>
            <button className="btn" id="optionsBtn" onClick={() => setModal("options")}>
              {t("Choose")}
            </button>
          </Row>
        )}
        <Row title={t("Rules")} hint={t("What your agents are told")}>
          <button className="btn" id="rulesBtn" onClick={showRules}>
            {t("Open")}
          </button>
        </Row>
        <Row title={t("Keyboard shortcuts")}>
          <button className="btn" id="helpBtn" onClick={() => setModal("help")}>
            {t("Show")}
          </button>
        </Row>
        {!readOnly && (
        <Row title={t("Sort folders")} hint={t("Review proposals to file old folders and sessions into topics")}>
          <button className="btn" id="sortBtn" onClick={showSort}>
            {t("Open")}
          </button>
        </Row>
        )}

        <h3 className="seth">{t("About")}</h3>
        <Row title="Nier" hint={desktop ? t("Desktop app {version}", { version }) : t("Web {version}", { version })}>
          <span className="setv" id="setServer">
            {t("Server {status}", { status: server })}
          </span>
        </Row>
        {!readOnly && <UpdateRow />}
      </div>
    </section>
  );
}
