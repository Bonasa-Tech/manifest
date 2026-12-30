/**
 * Unit tests for the source-silence monitor: when a formerly active
 * aggregator/protocol stopping counts as silence, when it does not, and how
 * recovery clears the state.
 *
 * Pure tick-driven logic: no RPC, no Discord (webhook left undefined; the
 * returned events are the observable output).
 *
 * Run with: yarn test:source-activity-monitor
 */
import * as assert from 'node:assert/strict';
import {
  BASELINE_WINDOW_HOURS as BASELINE_HOURS,
  SILENCE_WINDOW_HOURS as SILENCE_HOURS,
  MIN_ACTIVE_BASELINE_HOURS,
  SourceActivityMonitor,
  SourceAlertEvent,
} from './sourceActivityMonitor';

/** Record one active hour for a source and tick. */
async function activeHour(
  monitor: SourceActivityMonitor,
  name: string,
  volumeUsdc: number,
): Promise<SourceAlertEvent[]> {
  monitor.recordFill('aggregator', name, volumeUsdc);
  return monitor.checkHourly();
}

/** Tick with no activity. */
async function quietHour(
  monitor: SourceActivityMonitor,
): Promise<SourceAlertEvent[]> {
  return monitor.checkHourly();
}

async function testSilenceAfterActiveBaseline(): Promise<void> {
  const monitor = new SourceActivityMonitor(undefined);

  // A full baseline of active hours at $1k/hour, then quiet hours.
  for (let i = 0; i < BASELINE_HOURS; i++) {
    const events = await activeHour(monitor, 'Jupiter', 1_000);
    assert.deepEqual(events, [], `no alert during baseline hour ${i}`);
  }
  for (let i = 0; i < SILENCE_HOURS - 1; i++) {
    const events = await quietHour(monitor);
    assert.deepEqual(events, [], `no alert after only ${i + 1} quiet hours`);
  }
  const events = await quietHour(monitor);
  assert.equal(events.length, 1, 'one alert at the full silence window');
  assert.equal(events[0].event, 'silenced');
  assert.equal(events[0].kind, 'aggregator');
  assert.equal(events[0].name, 'Jupiter');
  assert.equal(events[0].baselineVolumeUsdc, BASELINE_HOURS * 1_000);
  assert.equal(events[0].baselineActiveHours, BASELINE_HOURS);

  // Staying silent must not re-alert.
  for (let i = 0; i < 10; i++) {
    assert.deepEqual(await quietHour(monitor), [], 'no repeat alert');
  }

  // Recovery fires once when fills resume, then everything stays quiet.
  const recovered = await activeHour(monitor, 'Jupiter', 500);
  assert.equal(recovered.length, 1);
  assert.equal(recovered[0].event, 'recovered');
  assert.deepEqual(await quietHour(monitor), [], 'one quiet hour tolerated');
}

async function testNegligibleVolumeNeverAlerts(): Promise<void> {
  const monitor = new SourceActivityMonitor(undefined);

  // Continuously active but only $10/hour: below the USD baseline.
  for (let i = 0; i < BASELINE_HOURS; i++) {
    await activeHour(monitor, 'TinyBot', 10);
  }
  for (let i = 0; i < SILENCE_HOURS + 5; i++) {
    const events = await quietHour(monitor);
    assert.deepEqual(events, [], 'negligible source never alerts');
  }
}

async function testSingleBurstNeverAlerts(): Promise<void> {
  const monitor = new SourceActivityMonitor(undefined);

  // One huge hour, then nothing: volume threshold met, active-hours not.
  await activeHour(monitor, 'OneShot', 5_000_000);
  for (let i = 0; i < BASELINE_HOURS + SILENCE_HOURS + 5; i++) {
    const events = await quietHour(monitor);
    assert.deepEqual(events, [], 'single-burst source never alerts');
  }
}

async function testZeroUsdFillsStillCountAsActivity(): Promise<void> {
  const monitor = new SourceActivityMonitor(undefined);

  // Active baseline, then hours where fills arrive but SOL price is unknown
  // (USD value 0). Those hours are activity, not silence.
  for (let i = 0; i < BASELINE_HOURS; i++) {
    await activeHour(monitor, 'Titan', 2_000);
  }
  for (let i = 0; i < SILENCE_HOURS + 5; i++) {
    const events = await activeHour(monitor, 'Titan', 0);
    assert.deepEqual(events, [], 'zero-USD fills are not silence');
  }
}

async function testSeparateSourcesTrackedIndependently(): Promise<void> {
  const monitor = new SourceActivityMonitor(undefined);

  for (let i = 0; i < BASELINE_HOURS; i++) {
    monitor.recordFill('aggregator', 'OKX', 3_000);
    monitor.recordFill('protocol', 'kamino', 3_000);
    await monitor.checkHourly();
  }
  // OKX keeps trading; kamino stops.
  let silenced: SourceAlertEvent[] = [];
  for (let i = 0; i < SILENCE_HOURS; i++) {
    monitor.recordFill('aggregator', 'OKX', 3_000);
    silenced = await monitor.checkHourly();
  }
  assert.equal(silenced.length, 1);
  assert.equal(silenced[0].kind, 'protocol');
  assert.equal(silenced[0].name, 'kamino');
  assert.equal(silenced[0].event, 'silenced');
}

async function testStrayQuietHoursInBaselineStillQualify(): Promise<void> {
  const monitor = new SourceActivityMonitor(undefined);

  // Active except for a stray quiet hour mid-day, staying within the slack
  // (active hours >= MIN_ACTIVE_BASELINE_HOURS). Still counts as "fills
  // essentially every hour", so a day of silence alerts. (Tracking only
  // starts at the source's first fill, so the first hour must be active.)
  const quietBudget = BASELINE_HOURS - MIN_ACTIVE_BASELINE_HOURS;
  for (let i = 0; i < BASELINE_HOURS; i++) {
    if (i % 24 === 12 && Math.floor(i / 24) < quietBudget) {
      await quietHour(monitor);
    } else {
      await activeHour(monitor, 'Jupiter', 1_000);
    }
  }
  let events: SourceAlertEvent[] = [];
  for (let i = 0; i < SILENCE_HOURS; i++) {
    assert.deepEqual(events, [], 'no alert before the full silence window');
    events = await quietHour(monitor);
  }
  assert.equal(events.length, 1, 'slack baseline still arms the alert');
  assert.equal(events[0].event, 'silenced');
}

async function testTemporaryDipNeverAlerts(): Promise<void> {
  const monitor = new SourceActivityMonitor(undefined);

  // Full active baseline, a dip one hour short of the silence window, then
  // activity resumes: never alerts in either direction.
  for (let i = 0; i < BASELINE_HOURS; i++) {
    await activeHour(monitor, 'OKX', 1_000);
  }
  for (let i = 0; i < SILENCE_HOURS - 1; i++) {
    const events = await quietHour(monitor);
    assert.deepEqual(events, [], 'no alert during a sub-day dip');
  }
  for (let i = 0; i < BASELINE_HOURS; i++) {
    const events = await activeHour(monitor, 'OKX', 1_000);
    assert.deepEqual(events, [], 'no alert after the dip ends');
  }
}

async function testNewSourceNeedsFullWindowBeforeAlerting(): Promise<void> {
  const monitor = new SourceActivityMonitor(undefined);

  // A source first seen for a few hours and then silent: it never accumulated
  // a full tracked window, so it cannot alert (and is eventually pruned).
  for (let i = 0; i < 5; i++) {
    await activeHour(monitor, 'Newcomer', 50_000);
  }
  for (let i = 0; i < BASELINE_HOURS + SILENCE_HOURS; i++) {
    const events = await quietHour(monitor);
    assert.deepEqual(events, [], 'partial-history source never alerts');
  }
}

async function run(): Promise<void> {
  await testSilenceAfterActiveBaseline();
  await testNegligibleVolumeNeverAlerts();
  await testSingleBurstNeverAlerts();
  await testZeroUsdFillsStillCountAsActivity();
  await testStrayQuietHoursInBaselineStillQualify();
  await testTemporaryDipNeverAlerts();
  await testSeparateSourcesTrackedIndependently();
  await testNewSourceNeedsFullWindowBeforeAlerting();
  console.log('sourceActivityMonitor tests passed');
}

run().catch((error: unknown) => {
  console.error(error);
  process.exit(1);
});
