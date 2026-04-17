import { invoke } from "@tauri-apps/api/core";
import type { AppStateSnapshot, InsightsSnapshot, Preset, SessionRecord } from "../types";

export async function getAppState() {
  return invoke<AppStateSnapshot>("get_app_state");
}

export async function startTimer() {
  return invoke<AppStateSnapshot>("start_timer");
}

export async function pauseTimer() {
  return invoke<AppStateSnapshot>("pause_timer");
}

export async function resetTimer() {
  return invoke<AppStateSnapshot>("reset_timer");
}

export async function switchPreset(preset: Preset) {
  return invoke<AppStateSnapshot>("switch_preset", { preset });
}

export async function completeBreak() {
  return invoke<AppStateSnapshot>("complete_break");
}

export async function getHistory() {
  return invoke<SessionRecord[]>("get_history");
}

export async function getInsights() {
  return invoke<InsightsSnapshot>("get_insights");
}

export async function setLaunchAtLogin(enabled: boolean) {
  return invoke<AppStateSnapshot>("set_launch_at_login", { enabled });
}

