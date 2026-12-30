import { sendDiscordNotification } from './utils';

// Hours of history used to establish that a source was meaningfully active.
export const BASELINE_WINDOW_HOURS: number = 72;
// Consecutive fill-free hours before a formerly active source is declared
// silent. A source that filled essentially every hour for three days and then
// sends nothing for a full day has shut off; anything shorter is treated as a
// temporary dip and ignored.
export const SILENCE_WINDOW_HOURS: number = 24;
// Baseline quote volume (USD) below which a source is negligible and its
// disappearance is not worth an alert.
export const MIN_BASELINE_VOLUME_USDC: number = 10_000;
// Baseline hours that must contain at least one fill: hourly fills for three
// days, with a little slack (66 of 72) so a stray quiet hour does not
// disqualify an otherwise continuously active source.
export const MIN_ACTIVE_BASELINE_HOURS: number = 66;

const TRACKED_WINDOW_HOURS: number =
  BASELINE_WINDOW_HOURS + SILENCE_WINDOW_HOURS;

export type SourceKind = 'aggregator' | 'protocol';

export interface SourceAlertEvent {
  kind: SourceKind;
  name: string;
  event: 'silenced' | 'recovered';
  baselineVolumeUsdc: number;
  baselineActiveHours: number;
}

interface HourlyActivity {
  fills: number;
  volumeUsdc: number;
}

interface SourceState {
  // Oldest first, most recent last. Grows one entry per completed hour until
  // it holds TRACKED_WINDOW_HOURS entries.
  history: HourlyActivity[];
  silenceAlerted: boolean;
}

/**
 * Watches per-source (aggregator / originating protocol) fill activity and
 * alerts when a source that was sending non-negligible volume stops sending
 * it entirely.
 *
 * Silence is detected on fill COUNT, not USD value, so a missing SOL price at
 * startup cannot make a live source look dead. The USD baseline only decides
 * whether the source was big enough to care about.
 *
 * State is in-memory and tick-driven: after a restart a source needs
 * TRACKED_WINDOW_HOURS of history before it can alert again.
 */
export class SourceActivityMonitor {
  private readonly discordWebhookUrl: string | undefined;
  private currentHour: Map<string, HourlyActivity> = new Map();
  private sources: Map<string, SourceState> = new Map();

  constructor(discordWebhookUrl: string | undefined) {
    this.discordWebhookUrl = discordWebhookUrl;
  }

  private static key(kind: SourceKind, name: string): string {
    return `${kind}:${name}`;
  }

  private static displayName(key: string): string {
    const separatorIndex: number = key.indexOf(':');
    const kind: string = key.slice(0, separatorIndex);
    const name: string = key.slice(separatorIndex + 1);
    const label: string = name === 'none' ? 'unattributed (direct)' : name;
    return `${label} (${kind})`;
  }

  /**
   * Record one fill attributed to a source. valueUsdc may be 0 when the USD
   * value is unknown; the fill still counts as activity.
   */
  recordFill(kind: SourceKind, name: string, valueUsdc: number): void {
    const key: string = SourceActivityMonitor.key(kind, name);
    const activity: HourlyActivity | undefined = this.currentHour.get(key);
    if (activity) {
      activity.fills += 1;
      activity.volumeUsdc += valueUsdc;
    } else {
      this.currentHour.set(key, { fills: 1, volumeUsdc: valueUsdc });
    }
  }

  /**
   * Close out the current hour and evaluate every tracked source. Should be
   * called once per hour. Returns the alert events it raised (also sent to
   * Discord when a webhook is configured) so callers and tests can observe
   * decisions without network access.
   */
  async checkHourly(): Promise<SourceAlertEvent[]> {
    const events: SourceAlertEvent[] = [];
    const keys: Set<string> = new Set<string>([
      ...this.sources.keys(),
      ...this.currentHour.keys(),
    ]);

    for (const key of keys) {
      const state: SourceState = this.sources.get(key) ?? {
        history: [],
        silenceAlerted: false,
      };
      const hourActivity: HourlyActivity = this.currentHour.get(key) ?? {
        fills: 0,
        volumeUsdc: 0,
      };
      state.history.push(hourActivity);
      if (state.history.length > TRACKED_WINDOW_HOURS) {
        state.history.splice(0, state.history.length - TRACKED_WINDOW_HOURS);
      }

      const baseline: HourlyActivity[] = state.history.slice(
        0,
        BASELINE_WINDOW_HOURS,
      );
      const baselineVolumeUsdc: number = baseline.reduce(
        (sum: number, hour: HourlyActivity): number => sum + hour.volumeUsdc,
        0,
      );
      const baselineActiveHours: number = baseline.filter(
        (hour: HourlyActivity): boolean => hour.fills > 0,
      ).length;

      if (state.silenceAlerted) {
        // A silenced source recovers the first hour it fills again, however
        // long that takes; the baseline is irrelevant for recovery.
        if (hourActivity.fills > 0) {
          state.silenceAlerted = false;
          events.push({
            ...SourceActivityMonitor.parseKey(key),
            event: 'recovered',
            baselineVolumeUsdc,
            baselineActiveHours,
          });
        }
      } else if (state.history.length === TRACKED_WINDOW_HOURS) {
        const recent: HourlyActivity[] = state.history.slice(
          BASELINE_WINDOW_HOURS,
        );
        const recentFills: number = recent.reduce(
          (sum: number, hour: HourlyActivity): number => sum + hour.fills,
          0,
        );
        if (
          recentFills === 0 &&
          baselineVolumeUsdc >= MIN_BASELINE_VOLUME_USDC &&
          baselineActiveHours >= MIN_ACTIVE_BASELINE_HOURS
        ) {
          state.silenceAlerted = true;
          events.push({
            ...SourceActivityMonitor.parseKey(key),
            event: 'silenced',
            baselineVolumeUsdc,
            baselineActiveHours,
          });
        }
      }

      // Drop sources whose entire tracked window is empty and that owe no
      // recovery notice, so long-dead sources do not accumulate forever.
      const windowIsEmpty: boolean = state.history.every(
        (hour: HourlyActivity): boolean => hour.fills === 0,
      );
      if (windowIsEmpty && !state.silenceAlerted) {
        this.sources.delete(key);
      } else {
        this.sources.set(key, state);
      }
    }

    this.currentHour = new Map();

    for (const event of events) {
      await this.sendAlert(event);
    }
    return events;
  }

  private static parseKey(key: string): { kind: SourceKind; name: string } {
    const separatorIndex: number = key.indexOf(':');
    return {
      kind: key.slice(0, separatorIndex) as SourceKind,
      name: key.slice(separatorIndex + 1),
    };
  }

  private async sendAlert(event: SourceAlertEvent): Promise<void> {
    if (!this.discordWebhookUrl) {
      return;
    }

    const display: string = SourceActivityMonitor.displayName(
      SourceActivityMonitor.key(event.kind, event.name),
    );
    const baselineStr: string = `$${Math.round(event.baselineVolumeUsdc).toLocaleString()}`;

    const message: string =
      event.event === 'silenced'
        ? [
            `**${display} has gone silent**`,
            `No fills in the last ${SILENCE_WINDOW_HOURS} hours.`,
            `Prior ${BASELINE_WINDOW_HOURS}h: ${baselineStr} across ${event.baselineActiveHours} active hours.`,
          ].join('\n')
        : [
            `**${display} is sending volume again**`,
            `First fills seen after a reported silence.`,
          ].join('\n');

    try {
      await sendDiscordNotification(this.discordWebhookUrl, message, {
        title:
          event.event === 'silenced'
            ? '🔕 Source Silence Alert'
            : '🔔 Source Recovery',
        color: event.event === 'silenced' ? 0xff0000 : 0x00ff00,
        timestamp: true,
      });
    } catch (error: unknown) {
      // Alert delivery is best-effort; the silenced/recovered state has
      // already advanced and must not replay on the next tick.
      console.error(
        `Failed to send source ${event.event} alert for ${display}:`,
        error,
      );
    }
  }
}
