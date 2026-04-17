export type Phase = "work" | "break" | "idle";
export type TimerStatus = "running" | "paused" | "stopped";
export type Preset = "focus25" | "deep50";
export type ViewName = "timer" | "history" | "insights";

export interface AppStateSnapshot {
  phase: Phase;
  preset: Preset;
  timerStatus: TimerStatus;
  remainingSeconds: number;
  currentPhaseTotalSeconds: number;
  todayVerifiedMinutes: number;
  currentStreakDays: number;
  cumulativeVerifiedMinutes: number;
  cumulativeCo2SavedGrams: number;
  launchAtLogin: boolean;
  memeModeEnabled: boolean;
}

export interface SessionRecord {
  id: number;
  startedAt: string;
  endedAt: string;
  phaseType: Phase;
  presetType: Preset;
  plannedWorkMinutes: number;
  plannedBreakMinutes: number;
  actualBreakSeconds: number;
  verified: boolean;
  co2SavedGrams: number;
}

export interface WeeklyInsightPoint {
  label: string;
  verifiedMinutes: number;
}

export interface CumulativeInsightPoint {
  label: string;
  cumulativeVerifiedMinutes: number;
  cumulativeCo2SavedGrams: number;
}

export interface InsightsSnapshot {
  currentStreakDays: number;
  weeklyVerifiedMinutes: number;
  cumulativeVerifiedMinutes: number;
  cumulativeCo2SavedGrams: number;
  weeklyBreakMinutes: WeeklyInsightPoint[];
  cumulativePoints: CumulativeInsightPoint[];
}

