import { defineConfig } from '@playwright/test';

/**
 * Layout-Prüfungen gegen eine laufende Instanz.
 *   OPSPULSE_E2E_URL       Basisadresse, z. B. http://127.0.0.1:7481
 *   OPSPULSE_E2E_USER      Benutzer mit Rolle Admin
 *   OPSPULSE_E2E_PASSWORD  dessen Passwort
 * Die Tests lösen nichts auf dem Host aus. Sie legen Testdaten über die API an und räumen sie wieder ab.
 */
export default defineConfig({
  testDir: './e2e',
  timeout: 120_000,
  fullyParallel: true,
  workers: Number(process.env.OPSPULSE_E2E_WORKERS ?? 5),
  retries: 0,
  reporter: [['list'], ['json', { outputFile: 'e2e/.state/report.json' }]],
  globalSetup: './e2e/global-setup.ts',
  globalTeardown: './e2e/global-teardown.ts',
  use: {
    baseURL: process.env.OPSPULSE_E2E_URL ?? 'http://127.0.0.1:7481',
    storageState: 'e2e/.state/storage.json',
    locale: 'de-DE',
    timezoneId: 'Europe/Berlin',
    reducedMotion: 'reduce',
    trace: 'off',
    screenshot: 'only-on-failure',
  },
  outputDir: 'e2e/.state/results',
  // Baselines je Plattform: Schriften werden unter Linux und macOS verschieden gezeichnet.
  // Maßgeblich sind die Linux-Bilder aus dem Playwright-Container (tools/e2e/run.sh).
  snapshotPathTemplate: '{testDir}/__screenshots__/{platform}/{arg}{ext}',
  // Fehlt eine Baseline, wird sie angelegt statt zu scheitern; in CI nie.
  updateSnapshots: process.env.CI ? 'none' : 'missing',
  expect: { toHaveScreenshot: { maxDiffPixelRatio: 0.01 } },
});
