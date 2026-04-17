import { useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { completeBreak, getAppState, getHistory, getInsights, pauseTimer, resetTimer, setLaunchAtLogin, startTimer, switchPreset } from "./lib/api";
import { ecoTips, memes } from "./data/content";
import type { AppStateSnapshot, CumulativeInsightPoint, InsightsSnapshot, Preset, SessionRecord, ViewName, WeeklyInsightPoint } from "./types";

const emptyInsights: InsightsSnapshot = {
  currentStreakDays: 0,
  weeklyVerifiedMinutes: 0,
  cumulativeVerifiedMinutes: 0,
  cumulativeCo2SavedGrams: 0,
  weeklyBreakMinutes: [],
  cumulativePoints: []
};

function formatCountdown(totalSeconds: number) {
  const minutes = Math.floor(totalSeconds / 60)
    .toString()
    .padStart(2, "0");
  const seconds = Math.floor(totalSeconds % 60)
    .toString()
    .padStart(2, "0");
  return `${minutes}:${seconds}`;
}

function formatClock(timestamp: string) {
  return new Intl.DateTimeFormat(undefined, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit"
  }).format(new Date(timestamp));
}

function formatMinutes(seconds: number) {
  return `${Math.max(1, Math.round(seconds / 60))} min`;
}

function phaseCopy(state: AppStateSnapshot) {
  if (state.phase === "break") {
    return "Grass break in progress";
  }
  if (state.timerStatus === "paused") {
    return "Paused at the edge of greatness";
  }
  if (state.timerStatus === "running") {
    return "Focus sprint underway";
  }
  return "Ready for your next clean break";
}

function presetLabel(preset: Preset) {
  return preset === "focus25" ? "Focus 25 / Grass 5" : "Deep Work 50 / Grass 15";
}

function WeeklyBarChart({ points }: { points: WeeklyInsightPoint[] }) {
  const maxValue = Math.max(1, ...points.map((point) => point.verifiedMinutes));

  return (
    <div className="chart-card">
      <div className="section-heading">
        <span>Weekly grass time</span>
        <strong>{points.reduce((sum, point) => sum + point.verifiedMinutes, 0)} min</strong>
      </div>
      <div className="bar-chart">
        {points.map((point) => (
          <div className="bar-column" key={point.label}>
            <div
              className="bar-value"
              style={{ height: `${Math.max(12, (point.verifiedMinutes / maxValue) * 100)}%` }}
              title={`${point.label}: ${point.verifiedMinutes} min`}
            />
            <span>{point.label}</span>
          </div>
        ))}
      </div>
    </div>
  );
}

function CumulativeLineChart({ points }: { points: CumulativeInsightPoint[] }) {
  const width = 280;
  const height = 120;
  const maxMinutes = Math.max(1, ...points.map((point) => point.cumulativeVerifiedMinutes));
  const path = points
    .map((point, index) => {
      const x = points.length === 1 ? width / 2 : (index / (points.length - 1)) * width;
      const y = height - (point.cumulativeVerifiedMinutes / maxMinutes) * (height - 12) - 6;
      return `${index === 0 ? "M" : "L"} ${x} ${y}`;
    })
    .join(" ");

  return (
    <div className="chart-card">
      <div className="section-heading">
        <span>Cumulative verified time</span>
        <strong>{points.length > 0 ? points[points.length - 1].cumulativeVerifiedMinutes : 0} min</strong>
      </div>
      <svg className="line-chart" viewBox={`0 0 ${width} ${height}`} role="img" aria-label="Cumulative verified minutes trend">
        <defs>
          <linearGradient id="grassLine" x1="0%" y1="0%" x2="100%" y2="0%">
            <stop offset="0%" stopColor="#8ccf52" />
            <stop offset="100%" stopColor="#d7f985" />
          </linearGradient>
        </defs>
        <path d={`M 0 ${height - 4} L ${width} ${height - 4}`} className="axis-line" />
        {points.length > 1 ? <path d={path} className="trend-line" /> : null}
        {points.map((point, index) => {
          const x = points.length === 1 ? width / 2 : (index / (points.length - 1)) * width;
          const y = height - (point.cumulativeVerifiedMinutes / maxMinutes) * (height - 12) - 6;
          return <circle key={point.label} cx={x} cy={y} r={4} fill="url(#grassLine)" />;
        })}
      </svg>
      <div className="chart-footer">
        {points.map((point) => (
          <span key={point.label}>{point.label}</span>
        ))}
      </div>
    </div>
  );
}

export default function App() {
  const [view, setView] = useState<ViewName>("timer");
  const [state, setState] = useState<AppStateSnapshot | null>(null);
  const [history, setHistory] = useState<SessionRecord[]>([]);
  const [insights, setInsights] = useState<InsightsSnapshot>(emptyInsights);
  const [error, setError] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);

  const currentMeme = useMemo(() => {
    if (!state) {
      return memes[0];
    }
    const index = (state.remainingSeconds + state.currentStreakDays) % memes.length;
    return memes[index];
  }, [state]);

  const currentEcoTip = useMemo(() => {
    const index = new Date().getDate() % ecoTips.length;
    return ecoTips[index];
  }, []);

  async function refreshAll() {
    const [appState, appHistory, appInsights] = await Promise.all([getAppState(), getHistory(), getInsights()]);
    setState(appState);
    setHistory(appHistory);
    setInsights(appInsights);
  }

  useEffect(() => {
    refreshAll().catch((refreshError) => {
      setError(refreshError instanceof Error ? refreshError.message : String(refreshError));
    });

    let unlistenTick = () => {};
    let unlistenPhase = () => {};
    let unlistenSaved = () => {};

    listen<AppStateSnapshot>("timer-tick", (event) => {
      setState(event.payload);
    })
      .then((dispose) => {
        unlistenTick = dispose;
      })
      .catch((listenError) => {
        setError(listenError instanceof Error ? listenError.message : String(listenError));
      });

    listen<AppStateSnapshot>("phase-changed", (event) => {
      setState(event.payload);
      getInsights().then(setInsights).catch(() => undefined);
    })
      .then((dispose) => {
        unlistenPhase = dispose;
      })
      .catch((listenError) => {
        setError(listenError instanceof Error ? listenError.message : String(listenError));
      });

    listen<SessionRecord>("session-saved", (event) => {
      setHistory((current) => [event.payload, ...current].slice(0, 30));
      getInsights().then(setInsights).catch(() => undefined);
      getAppState().then(setState).catch(() => undefined);
    })
      .then((dispose) => {
        unlistenSaved = dispose;
      })
      .catch((listenError) => {
        setError(listenError instanceof Error ? listenError.message : String(listenError));
      });

    return () => {
      unlistenTick();
      unlistenPhase();
      unlistenSaved();
    };
  }, []);

  async function runAction<T>(label: string, action: () => Promise<T>, onSuccess?: (value: T) => void) {
    try {
      setBusyAction(label);
      setError(null);
      const value = await action();
      onSuccess?.(value);
    } catch (actionError) {
      setError(actionError instanceof Error ? actionError.message : String(actionError));
    } finally {
      setBusyAction(null);
    }
  }

  if (!state) {
    return (
      <main className="shell">
        <div className="loading-card">Planting the timer...</div>
      </main>
    );
  }

  return (
    <main className="shell">
      <div className="grass-aura grass-aura-left" />
      <div className="grass-aura grass-aura-right" />

      <section className="window">
        <header className="hero">
          <div>
            <p className="eyebrow">TouchGrass Timer</p>
            <h1>{phaseCopy(state)}</h1>
            <p className="hero-copy">
              Tiny macOS breaks for developers who want less screen fog and slightly smugger plants.
            </p>
          </div>
          <div className={`phase-pill phase-${state.phase}`}>{state.phase}</div>
        </header>

        <nav className="tabs" aria-label="Main navigation">
          {(["timer", "history", "insights"] as ViewName[]).map((tab) => (
            <button
              key={tab}
              className={view === tab ? "tab active" : "tab"}
              onClick={() => setView(tab)}
              type="button"
            >
              {tab}
            </button>
          ))}
        </nav>

        {view === "timer" ? (
          <section className="panel-stack">
            <article className="timer-panel">
              <div className="countdown-ring">
                <div className="countdown-inner">
                  <span className="countdown-label">{presetLabel(state.preset)}</span>
                  <strong className="countdown-value">{formatCountdown(state.remainingSeconds)}</strong>
                  <span className="countdown-footnote">
                    {state.phase === "break" ? "Idle verification running quietly in the background." : "Pick a preset and let the tray keep score."}
                  </span>
                </div>
              </div>

              <div className="preset-grid">
                {(["focus25", "deep50"] as Preset[]).map((preset) => (
                  <button
                    key={preset}
                    type="button"
                    className={state.preset === preset ? "preset-card active" : "preset-card"}
                    onClick={() => runAction("switch-preset", () => switchPreset(preset), setState)}
                    disabled={busyAction !== null}
                  >
                    <span>{preset === "focus25" ? "Focus 25 / Break 5" : "Deep 50 / Break 15"}</span>
                    <small>{preset === "focus25" ? "Classic sprint" : "Longer focus blocks"}</small>
                  </button>
                ))}
              </div>

              <div className="button-row">
                <button
                  className="primary-button"
                  type="button"
                  disabled={busyAction !== null}
                  onClick={() => runAction("start", startTimer, setState)}
                >
                  {state.timerStatus === "paused" ? "Resume" : state.timerStatus === "running" ? "Keep going" : "Start"}
                </button>
                <button
                  className="secondary-button"
                  type="button"
                  disabled={busyAction !== null || state.timerStatus === "stopped"}
                  onClick={() => runAction("pause", pauseTimer, setState)}
                >
                  Pause
                </button>
                <button
                  className="secondary-button"
                  type="button"
                  disabled={busyAction !== null}
                  onClick={() => runAction("reset", resetTimer, setState)}
                >
                  Reset
                </button>
                <button
                  className="ghost-button"
                  type="button"
                  disabled={busyAction !== null || state.phase !== "break"}
                  onClick={() => runAction("complete-break", completeBreak, setState)}
                >
                  End break now
                </button>
              </div>
            </article>

            <section className="stats-grid">
              <article className="stat-card">
                <span>Today’s verified time</span>
                <strong>{state.todayVerifiedMinutes} min</strong>
              </article>
              <article className="stat-card">
                <span>Current streak</span>
                <strong>{state.currentStreakDays} days</strong>
              </article>
              <article className="stat-card">
                <span>Total estimated CO2 saved</span>
                <strong>{state.cumulativeCo2SavedGrams.toFixed(1)} g</strong>
              </article>
            </section>

            <section className="insight-strip">
              <article className="meme-card">
                <p className="meme-label">Current meme</p>
                <strong>{currentMeme}</strong>
              </article>
              <article className="tip-card">
                <p className="meme-label">Today’s eco tip</p>
                <strong>{currentEcoTip}</strong>
              </article>
            </section>

            <label className="toggle-row">
              <span>Launch at login</span>
              <button
                className={state.launchAtLogin ? "toggle active" : "toggle"}
                type="button"
                disabled={busyAction !== null}
                onClick={() =>
                  runAction("launch-at-login", () => setLaunchAtLogin(!state.launchAtLogin), setState)
                }
              >
                <span />
              </button>
            </label>
          </section>
        ) : null}

        {view === "history" ? (
          <section className="panel-stack">
            <article className="list-card">
              <div className="section-heading">
                <span>Recent sessions</span>
                <strong>{history.length}</strong>
              </div>
              <div className="history-list">
                {history.length === 0 ? (
                  <div className="empty-state">No grass touched yet. Your first verified break will land here.</div>
                ) : (
                  history.map((session) => (
                    <article className="history-item" key={session.id}>
                      <div>
                        <strong>{formatClock(session.endedAt)}</strong>
                        <span>{presetLabel(session.presetType)}</span>
                      </div>
                      <div>
                        <strong>{formatMinutes(session.actualBreakSeconds)}</strong>
                        <span className={session.verified ? "verified-badge" : "unverified-badge"}>
                          {session.verified ? "verified" : "short break"}
                        </span>
                      </div>
                      <div>
                        <strong>{session.co2SavedGrams.toFixed(1)} g</strong>
                        <span>estimated CO2 saved</span>
                      </div>
                    </article>
                  ))
                )}
              </div>
            </article>
          </section>
        ) : null}

        {view === "insights" ? (
          <section className="panel-stack">
            <section className="stats-grid">
              <article className="stat-card">
                <span>Weekly verified time</span>
                <strong>{insights.weeklyVerifiedMinutes} min</strong>
              </article>
              <article className="stat-card">
                <span>Cumulative verified time</span>
                <strong>{insights.cumulativeVerifiedMinutes} min</strong>
              </article>
              <article className="stat-card">
                <span>Streak strength</span>
                <strong>{insights.currentStreakDays} days</strong>
              </article>
            </section>

            <WeeklyBarChart points={insights.weeklyBreakMinutes} />
            <CumulativeLineChart points={insights.cumulativePoints} />

            <article className="legend-card">
              <p>
                CO2 impact is a playful estimate based on verified break minutes. It’s motivation, not climate science.
              </p>
            </article>
          </section>
        ) : null}

        {error ? <footer className="error-banner">{error}</footer> : null}
      </section>
    </main>
  );
}
