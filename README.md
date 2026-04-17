# TouchGrass Timer

TouchGrass Timer is a macOS-first Tauri v2 menu bar Pomodoro app with playful eco framing, idle-based break verification, and local-only storage. The UI lives in React + TypeScript, while Rust handles the tray, timer engine, notifications, idle checks, and SQLite persistence.

## Features

- Menu bar timer with live countdown text
- Tray-first mini dashboard with `Timer`, `History`, and `Insights` views
- Two built-in presets: `25/5` and `50/15`
- Idle-based "touch grass" verification for breaks
- Local notifications for break start and work resume
- SQLite-backed session history, streaks, weekly totals, and cumulative impact
- Launch-at-login toggle
- Lightweight charts with no external charting library

## Project structure

- `src/`: React app, view logic, local content, lightweight chart components
- `src-tauri/src/main.rs`: native timer engine, tray integration, persistence, commands, events
- `src-tauri/tauri.conf.json`: macOS app/bundle/DMG config
- `src-tauri/icons/`: app icon source and generated bundle assets

## Development

```bash
npm install
npm run tauri:dev
```

## Production build

```bash
npm install
npm run build
npm run tauri:build
```

## DMG packaging flow

1. Install dependencies with `npm install`.
2. Build the frontend with `npm run build`.
3. Build the macOS app and bundle with `npm run tauri:build`.
4. Find the generated artifacts in `src-tauri/target/release/bundle/dmg/`.
5. Open the `.dmg`, drag **TouchGrass Timer.app** into **Applications**, then launch it once from Applications to verify the tray icon, notifications, and local storage path.

## Notes

- The current packaging flow produces an unsigned DMG for weekend/demo distribution.
- Apple signing and notarization are intentionally left as a future enhancement.
- CO2 savings are clearly gamified estimates derived from verified break time.

