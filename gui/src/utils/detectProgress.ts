/**
 * DetectingScreen 向けの進捗集計・ログ整形・ETA 計算・run id 生成ヘルパー。
 */
import { fmtTime } from './time';

/**
 * #569 -- payload shape emitted by Rust `start_detect` on channel
 * `detect-progress`.
 */
export interface DetectProgressEvent {
  phase: string;
  completed?: number;
  total?: number;
  elapsed_s?: number;
  eta_s?: number;
  blackout_frames?: number;
  metadata_path?: string;
  matches?: number;
  message?: string;
  duration_s?: number;
  width?: number;
  height?: number;
  fps?: number;
  codec?: string;
  chunks?: number;
  boundaries?: number;
  run_id?: string;
}

export interface DetectResult {
  metadata_path: string;
  matches: number;
}

export const PHASE_WINDOWS: Record<string, [number, number]> = {
  start: [0, 1],
  probing: [1, 3],
  chunk_dispatch: [3, 5],
  chunk: [5, 30],
  scan: [3, 70],
  refine: [70, 88],
  scorebar: [88, 97],
  audio: [3, 60],
  indicators: [97, 99],
  cache_hit: [0, 99],
  writing_metadata: [99, 100],
  done: [100, 100],
  error: [0, 0],
};

export function computeOverallPercent(event: DetectProgressEvent): number {
  const window = PHASE_WINDOWS[event.phase];
  if (!window) return 0;
  const [start, end] = window;
  const range = end - start;
  if (event.total === undefined || event.completed === undefined || event.total <= 0) {
    return start;
  }
  const inner = Math.min(1, Math.max(0, event.completed / event.total));
  return start + range * inner;
}

export type LogKind = 'info' | 'done' | 'error' | 'warn';

export interface LogEntry {
  ts: number;
  text: string;
  kind: LogKind;
}

export interface BuildLogResult {
  text: string;
  kind: LogKind;
}

export function buildLogText(event: DetectProgressEvent): BuildLogResult | null {
  switch (event.phase) {
    case 'start':
      return { text: 'detect 開始', kind: 'info' };
    case 'probing':
      if (event.duration_s && event.codec) {
        return {
          text: `probe: duration=${event.duration_s.toFixed(1)}s codec=${event.codec} ${event.width ?? '?'}x${event.height ?? '?'}@${(event.fps ?? 0).toFixed(2)}fps`,
          kind: 'info',
        };
      }
      return { text: 'ffprobe 完了', kind: 'info' };
    case 'cache_hit':
      return {
        text: `キャッシュヒット (${event.boundaries ?? '?'} boundaries)`,
        kind: 'warn',
      };
    case 'chunk_dispatch':
      return {
        text: `チャンク分割: ${event.chunks ?? '?'} 個を並列デコード`,
        kind: 'info',
      };
    case 'chunk':
      if (event.completed !== undefined && event.total !== undefined) {
        return {
          text: `チャンク完了 ${event.completed}/${event.total}`,
          kind: 'info',
        };
      }
      return null;
    case 'scan':
      if (event.completed !== undefined && event.total !== undefined && event.total > 0) {
        const pct = (event.completed / event.total) * 100;
        if (pct % 10 < 0.5) {
          return {
            text: `Pass 1 scan: ${event.completed}/${event.total} (${pct.toFixed(0)}%)`,
            kind: 'info',
          };
        }
      }
      return null;
    case 'refine':
      if (event.completed !== undefined && event.total !== undefined) {
        return {
          text: `Pass 2 refine: ${event.completed}/${event.total}`,
          kind: 'info',
        };
      }
      return { text: 'Pass 2 refine 開始', kind: 'info' };
    case 'scorebar':
      if (event.completed !== undefined && event.total !== undefined) {
        return {
          text: `scorebar 分類: ${event.completed}/${event.total}`,
          kind: 'info',
        };
      }
      return { text: 'scorebar 分類', kind: 'info' };
    case 'audio':
      return { text: 'audio Fanfare scan', kind: 'info' };
    case 'indicators':
      if (event.completed !== undefined && event.total !== undefined && event.total > 0) {
        const pct = (event.completed / event.total) * 100;
        if (pct % 10 < 0.5) {
          const eta = event.eta_s !== undefined ? ` · 残り ~${fmtElapsed(event.eta_s)}` : '';
          return {
            text: `KO / ASSIST 走査: ${event.completed}/${event.total}s (${pct.toFixed(0)}%)${eta}`,
            kind: 'info',
          };
        }
      }
      return null;
    case 'writing_metadata':
      return { text: 'metadata.json 書き込み中…', kind: 'info' };
    case 'done':
      return { text: `完了: ${event.matches ?? '?'} matches`, kind: 'done' };
    case 'error':
      return {
        text: `エラー: ${event.message ?? 'unknown'}`,
        kind: 'error',
      };
    default:
      return null;
  }
}

export interface ProbeInfo {
  width?: number;
  height?: number;
  fps?: number;
  codec?: string;
  duration_s?: number;
}

export function formatProbeMeta(info: ProbeInfo): string {
  const parts: string[] = [];
  if (info.width !== undefined && info.height !== undefined) {
    parts.push(`${info.width}x${info.height}`);
  }
  if (info.fps !== undefined) {
    parts.push(`${info.fps.toFixed(2)}fps`);
  }
  if (info.codec) {
    parts.push(info.codec);
  }
  if (info.duration_s !== undefined) {
    parts.push(fmtTime(info.duration_s));
  }
  return parts.join(' · ');
}

export const MAX_LOG_LINES = 80;

export function fmtElapsed(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = Math.floor(seconds % 60);
  return `${m.toString().padStart(2, '0')}:${s.toString().padStart(2, '0')}`;
}

export function computeEta(percent: number, elapsed: number): number | null {
  if (percent <= 0) return null;
  const total = elapsed * (100 / percent);
  const remaining = total - elapsed;
  return remaining > 0 ? remaining : null;
}

export const NO_EXTRAPOLATED_ETA_PHASES: ReadonlySet<string> = new Set(['indicators']);

export interface ReportedEta {
  phase: string;
  seconds: number;
}

export function selectEta(args: {
  phaseLabel: string;
  reported: ReportedEta | null;
  progress: number;
  elapsed: number;
}): number | null {
  const { phaseLabel, reported, progress, elapsed } = args;
  if (reported !== null && reported.phase === phaseLabel) {
    return reported.seconds;
  }
  if (NO_EXTRAPOLATED_ETA_PHASES.has(phaseLabel)) {
    return null;
  }
  return computeEta(progress, elapsed);
}

export function generateRunId(): string {
  try {
    if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
      return crypto.randomUUID();
    }
  } catch {
    // fall through to the non-crypto fallback below
  }
  return `run-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}
