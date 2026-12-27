import { invoke } from '@tauri-apps/api/core';
import { create } from 'zustand';

import {
  appErrorCodeIs,
  toErrorState,
  type ErrorState,
} from '../lib/appError';
import { sampleMetadata } from '../data/sampleMetadata';
import type { Match, Metadata, TypeOverride } from '../types/metadata';
import { MetadataSchema } from '../types/metadata.schema';
import { fmtTime, fmtMatchDuration } from '../utils/time';
import { isBoundaryValid } from '../utils/boundary';

export type MatchEditPatch = Partial<
  Pick<Match, 'name' | 'type_override' | 'edited'>
>;

/**
 * Normalize a filesystem path for source-equality comparison (#517, review).
 *
 * The current platform is Windows-only (see AGENTS.md), so two paths that
 * differ only in separator (`\` vs `/`) or letter case should be treated as
 * pointing at the same file. Without normalization a draft whose source was
 * captured with one convention is dropped as stale even though it's the same
 * video — the draft the user was editing would be silently discarded.
 */
function normalizeSourcePath(p: string): string {
  return p.replace(/\\/g, '/').toLowerCase();
}

export interface MetadataState {
  metadata: Metadata | null;
  filePath: string | null;
  dirty: boolean;
  /** #694 (Phase 2): load 失敗時の error 構造。`AppError.code` も保持される。 */
  loadErrorState: ErrorState | null;
  applying: boolean;
  /** #694: apply 失敗時の error 構造。`state.mtime_conflict` は別 slot (conflictErrorState) に分岐。 */
  applyErrorState: ErrorState | null;

  /** #516: flips true after a successful `apply()` that created metadata.original.json. */
  hasBackup: boolean;
  /** #516: in-flight restore flag. */
  restoring: boolean;
  /** #694: restore 失敗時の error 構造。 */
  restoreErrorState: ErrorState | null;

  /**
   * #514: mtime (ms since epoch) of metadata.json recorded at load time.
   * Passed to `apply_changes` so Rust can refuse to overwrite a file that
   * was modified externally between load and apply. `null` when no file is
   * loaded (sample mode or after `clear()`).
   */
  loadedMtimeMs: number | null;
  /**
   * #514: external mtime conflict の error 構造 (#694 でフィールド名 + 型を変更)。
   * Non-null means the UI must surface the "overwrite / reload / cancel" modal.
   */
  conflictErrorState: ErrorState | null;
  /**
   * #517: a draft snapshot loaded from metadata.draft.json that differs from
   * the live metadata on disk. Non-null means the UI should ask the user
   * whether to restore or discard. Resolved via `restoreDraft()` /
   * `discardDraft()`.
   */
  pendingDraft: Metadata | null;
  /** #694: draft 読み込み失敗時の error 構造。 */
  draftLoadErrorState: ErrorState | null;
  /** #517: true while an auto-save (debounced saveDraft) is in flight. */
  draftSaving: boolean;
  /**
   * #694: draft 保存失敗時の error 構造。
   * Surfacing this in state lets the UI notify the user — otherwise save
   * failures are silent unhandled rejections and the "restore after crash"
   * contract is weakened (a save that never landed cannot be restored).
   */
  draftSaveErrorState: ErrorState | null;

  load: (path: string) => Promise<void>;
  updateMatch: (index: number, patch: MatchEditPatch) => void;
  /**
   * #1139 -- プレビューで決めたイベント単位の切り抜き範囲を metadata に書く。
   * `position` は `metadata.events` の **1 始まり位置**。`range === null` は
   * 上書きを消して自動区間 (`--pre` / `--post`) に戻す。
   */
  setEventClipRange: (
    position: number,
    range: { start: number; end: number } | null,
  ) => void;
  apply: () => Promise<void>;
  reset: () => void;
  clear: () => void;
  /** Roll back in-memory metadata/dirty after a failed apply and cancel pending draft auto-save. */
  restoreSnapshot: (snapshot: { metadata: Metadata | null; dirty: boolean }) => void;

  /** #516: atomically copy metadata.original.json back over metadata.json, then reload. */
  restore: () => Promise<void>;
  /** #516: re-probe the filesystem to update hasBackup. Called after load / apply / restore. */
  refreshBackupStatus: () => Promise<void>;

  /** #514: re-apply with the mtime check bypassed (overwrite external edits). */
  applyOverwrite: () => Promise<void>;
  /** #514: discard in-memory edits and re-load metadata.json from disk. */
  reloadAfterConflict: () => Promise<void>;
  /** #514: close the conflict modal without side effects (edits stay in store). */
  dismissConflict: () => void;

  /** #517: write the current in-memory metadata to metadata.draft.json. */
  saveDraft: () => Promise<void>;
  /** #517: probe the filesystem for a draft; populates `pendingDraft` if the
   *  draft is valid and references the same source. Call after `load()`. */
  loadDraft: () => Promise<void>;
  /** #517: delete metadata.draft.json (post-apply cleanup). */
  clearDraft: () => Promise<void>;
  /** #517: apply `pendingDraft` to `metadata` and mark the store dirty so the
   *  user can re-apply. Does NOT touch disk — user still needs to press 適用. */
  restoreDraft: () => void;
  /** #517: drop `pendingDraft` and delete the on-disk draft file. */
  discardDraft: () => Promise<void>;

  /**
   * #589: drop in-memory edits and reset the store to the last persisted state.
   * Used by preview screen `[◀ 一覧へ]` / `[書き出し →]` confirm-OK paths
   * (silent loss prevention per ui-interaction-spec.md §1.3).
   *
   * Real mode (`filePath` あり): cancel any pending draft auto-save, drop the
   * on-disk draft so the next `load()` does not re-surface it as
   * `pendingDraft`, then re-load metadata.json. `dirty` becomes false.
   *
   * Sample mode (`filePath === null`): no disk to reload from — reset to the
   * sample fixture so the next preview re-entry sees pristine values.
   */
  discardEdits: () => Promise<void>;

  /** Phase 2 only: load the in-memory sample metadata (no filePath set). */
  loadSample: () => void;

  /** #893: re-read metadata.json from disk (mtime + minimap_regions) after a
   *  minimap crop subprocess wrote to it. Idempotent; no-op in sample mode. */
  reloadFromDisk: () => Promise<void>;

  /**
   * #1106 Phase 2 (review R1): subprocess (`allaganeye indicators`) が
   * metadata.json を atomic write-back した直後に、disk の内容
   * (mtime / `indicator_layout`) を in-memory へ取り込む。
   *
   * [`reloadFromDisk`] との違いは **未適用の編集を捨てない** こと:
   * disk に存在し得ない GUI-only フィールド (`name` / `type_override` /
   * `edited`) は index 一致で in-memory 側から引き継ぎ、`dirty` も触らない。
   * 逆に disk 側が持つフィールドは disk が正になる (この用途では
   * `indicator_layout` と mtime だけが変わる)。
   *
   * mtime を refresh しないまま再実行すると、CLI が**自分の write を外部変更と
   * みなして** exit 6 で拒否し、preview の [適用] も偽の競合になる。
   * 読み出しに失敗した場合は in-memory をそのまま残す (stale な mtime は次の
   * 実行で CAS 衝突として表面化する — silent に上書きするより安全)。
   */
  refreshFromDiskPreservingEdits: () => Promise<void>;
}

const PERSISTABLE_TYPES = new Set<TypeOverride>(['fl_match', 'unknown']);

/** #517: draft auto-save debounce interval. Module-scoped so tests can
 *  override by importing `setDraftSaveDelay`. */
let draftSaveDelayMs = 500;
export function setDraftSaveDelay(ms: number): void {
  draftSaveDelayMs = ms;
}
let draftSaveTimer: ReturnType<typeof setTimeout> | null = null;
function scheduleDraftSave(trigger: () => void): void {
  if (draftSaveTimer !== null) {
    clearTimeout(draftSaveTimer);
  }
  draftSaveTimer = setTimeout(() => {
    draftSaveTimer = null;
    trigger();
  }, draftSaveDelayMs);
}
function cancelDraftSave(): void {
  if (draftSaveTimer !== null) {
    clearTimeout(draftSaveTimer);
    draftSaveTimer = null;
  }
}

function normalizeForPersistence(metadata: Metadata): Metadata {
  return {
    ...metadata,
    matches: metadata.matches.map((m) => {
      const start_time = m.edited?.start_time ?? m.start_time;
      const end_time = m.edited?.end_time ?? m.end_time;
      const duration = Math.max(0, end_time - start_time);
      const nextType =
        m.type_override && PERSISTABLE_TYPES.has(m.type_override)
          ? (m.type_override as 'fl_match' | 'unknown')
          : m.type;
      return {
        index: m.index,
        start_time,
        end_time,
        start_display: fmtTime(start_time),
        end_display: fmtTime(end_time),
        duration,
        duration_display: fmtMatchDuration(duration),
        type: nextType,
        // #805 Phase 1 -- a post_match trailing segment never gets an MP4, so
        // it has no output_file (metadata-spec §Match: NotRequired). Emit the
        // key only when defined so the persisted shape omits it for post_match
        // matches instead of writing `output_file: undefined`.
        ...(m.output_file !== undefined ? { output_file: m.output_file } : {}),
        // #805 Phase 1 (Codex HIGH 1) -- passthrough the non-destructive
        // post_match flag so [適用] never strips it. Truthy-only: normal
        // matches stay flag-free (never emit post_match: false/undefined),
        // matching the detector / split / from-metadata payload convention.
        // Dropping it here would let the next split/export re-encode a
        // post_match trailing segment into an MP4, reversing the exclusion
        // invariant the CLI establishes.
        ...(m.post_match ? { post_match: true } : {}),
      };
    }),
  };
}

export const useMetadataStore = create<MetadataState>((set, get) => {
  /**
   * #514 shared implementation for `apply` / `applyOverwrite`. When
   * `overwrite` is true the stored `loadedMtimeMs` is discarded so the Rust
   * side skips the conflict check.
   */
  async function runApply(overwrite: boolean): Promise<void> {
    const { metadata, filePath, loadedMtimeMs } = get();
    if (!metadata || !filePath) return;
    set({
      applying: true,
      applyErrorState: null,
      conflictErrorState: null,
    });
    // #814 -- never persist a boundary the GUI can't read back. zod rejects
    // end_time < start_time on reload, so writing one would brick metadata.json
    // (audit P1-2). Enforce strict end > start here (the authoritative
    // apply-time guard); Rust apply_changes re-checks as defense in depth.
    // Read stays lenient (zod allows end >= start) so anything we write
    // always reloads.
    const normalized = normalizeForPersistence(metadata);
    const invalid = normalized.matches.filter(
      (m) => !isBoundaryValid(m.start_time, m.end_time),
    );
    if (invalid.length > 0) {
      const idxs = invalid.map((m) => m.index).join(', ');
      set({
        applying: false,
        applyErrorState: {
          message: `境界が不正です (試合 ${idxs}): 終了 (OUT) は開始 (IN) より後である必要があります`,
          hint: 'IN / OUT を調整してから再度適用してください',
          code: 'validation.boundary_invalid',
        },
      });
      return;
    }
    try {
      const newMtime = await invoke<number>('apply_changes', {
        path: filePath,
        metadata: normalized,
        expectedMtimeMs: overwrite ? null : loadedMtimeMs,
      });
      // #834 (P2-18) -- disk へ書く normalized は GUI-local field を strip 済
      // (metadata-spec §GUI 編集契約)。in-memory には name/type_override を復元し
      // apply 後も UI 表示が消えないようにする (disk と in-memory を分離)。
      const editedById = new Map(metadata.matches.map((m) => [m.index, m]));
      const retained: Metadata = {
        ...normalized,
        matches: normalized.matches.map((m) => {
          const orig = editedById.get(m.index);
          return {
            ...m,
            ...(orig?.name !== undefined ? { name: orig.name } : {}),
            ...(orig?.type_override !== undefined
              ? { type_override: orig.type_override }
              : {}),
          };
        }),
      };
      set({
        metadata: retained,
        dirty: false,
        applying: false,
        applyErrorState: null,
        loadedMtimeMs: newMtime,
        conflictErrorState: null,
      });
      await get().refreshBackupStatus();
      // #517: successful apply means the on-disk state caught up with our
      // edits, so drop the draft.
      cancelDraftSave();
      await get().clearDraft();
    } catch (e) {
      const errorState = toErrorState(e);
      // #663: PR #665 で全 23 commands が AppError 化済のため、legacy raw String
      // fallback (msg.startsWith('conflict:')) は廃止する。code === 'state.mtime_conflict'
      // のみで分岐する。
      if (appErrorCodeIs(e, 'state.mtime_conflict')) {
        set({ applying: false, conflictErrorState: errorState });
      } else {
        set({ applying: false, applyErrorState: errorState });
      }
    }
  }

  return {
  metadata: null,
  filePath: null,
  dirty: false,
  loadErrorState: null,
  applying: false,
  applyErrorState: null,

  hasBackup: false,
  restoring: false,
  restoreErrorState: null,

  loadedMtimeMs: null,
  conflictErrorState: null,
  pendingDraft: null,
  draftLoadErrorState: null,
  draftSaving: false,
  draftSaveErrorState: null,

  load: async (path) => {
    try {
      // #834 -- capture mtime BEFORE reading contents so the recorded mtime is
      // never newer than the parsed bytes. If the file is modified between the
      // two calls, the stored mtime stays <= the content's, so a later apply
      // detects the conflict (conservative) instead of silently overwriting.
      // A missing mtime (file vanished between the two calls) is recorded as
      // null; apply will then skip the check (#514).
      const mtime = await invoke<number | null>('get_metadata_mtime', { path });
      const raw = await invoke<unknown>('load_metadata', { path });
      const parsed = MetadataSchema.parse(raw);
      set({
        metadata: parsed as unknown as Metadata,
        filePath: path,
        dirty: false,
        loadErrorState: null,
        applyErrorState: null,
        restoreErrorState: null,
        loadedMtimeMs: mtime ?? null,
        conflictErrorState: null,
        pendingDraft: null,
        draftLoadErrorState: null,
        draftSaveErrorState: null,
      });
      await get().refreshBackupStatus();
      // #517: automatically probe for a draft after a successful load. If one
      // exists and references the same source, the UI will surface a restore
      // modal via `pendingDraft`.
      await get().loadDraft();
    } catch (e) {
      // #691 案 X 継承: catch path は self-only (loadErrorState のみ set)。
      // apply / restore / draft 系の旧 errorState は別経路の文脈なので保持する
      // (load 失敗時に user に見せる context を消さない設計、lifecycle 終端
      // clear() / loadSample() でのみ全 *ErrorState を null reset する規約)。
      // #695 file-state 例外: conflictErrorState は file-state リセットの一部として touch。
      set({
        metadata: null,
        filePath: null,
        dirty: false,
        loadErrorState: toErrorState(e),
        hasBackup: false,
        loadedMtimeMs: null,
        conflictErrorState: null,
        pendingDraft: null,
      });
    }
  },

  updateMatch: (index, patch) => {
    const state = get();
    if (!state.metadata) return;
    const matches = state.metadata.matches.map((m) =>
      m.index === index ? { ...m, ...patch } : m,
    );
    set({
      metadata: { ...state.metadata, matches },
      dirty: true,
    });
    // #517: auto-save the edit buffer. Only makes sense when a real file is
    // loaded (sample mode has no backing path).
    if (get().filePath) {
      scheduleDraftSave(() => {
        void get().saveDraft();
      });
    }
  },

  setEventClipRange: (position, range) => {
    const state = get();
    const metadata = state.metadata;
    const events = metadata?.events;
    if (!metadata || !events) return;
    if (!Number.isInteger(position) || position < 1 || position > events.length) {
      return;
    }
    const next = events.map((event, index) => {
      if (index !== position - 1) return event;
      if (range === null) {
        // 上書きを消す (自動区間 `--pre` / `--post` に戻す)。
        const next: Record<string, unknown> = { ...event };
        delete next.clip_start;
        delete next.clip_end;
        return next as (typeof events)[number];
      }
      return { ...event, clip_start: range.start, clip_end: range.end };
    });
    set({ metadata: { ...metadata, events: next }, dirty: true });
    if (get().filePath) {
      scheduleDraftSave(() => {
        void get().saveDraft();
      });
    }
  },

  apply: async () => {
    await runApply(false);
  },

  reset: () => {
    set({ dirty: false });
  },

  restoreSnapshot: (snapshot) => {
    cancelDraftSave();
    set({ metadata: snapshot.metadata, dirty: snapshot.dirty });
  },

  clear: () => {
    cancelDraftSave();
    set({
      metadata: null,
      filePath: null,
      dirty: false,
      loadErrorState: null,
      applying: false,
      applyErrorState: null,
      hasBackup: false,
      restoring: false,
      restoreErrorState: null,
      loadedMtimeMs: null,
      conflictErrorState: null,
      pendingDraft: null,
      draftLoadErrorState: null,
      draftSaving: false,
      draftSaveErrorState: null,
    });
  },

  restore: async () => {
    const { filePath } = get();
    if (!filePath) return;
    set({ restoring: true, restoreErrorState: null });
    try {
      await invoke('restore_from_original', { path: filePath });
      // Reload metadata from disk; load() also refreshes hasBackup.
      await get().load(filePath);
      // #814 -- load() swallows its own failures into loadErrorState and never
      // throws, so a restore whose reload failed would otherwise report success
      // (RestoreButton then fires onRestored -> navigates to an empty screen).
      // Treat the load failure as the restore's failure so the user sees it.
      set({ restoring: false, restoreErrorState: get().loadErrorState });
    } catch (e) {
      set({ restoring: false, restoreErrorState: toErrorState(e) });
    }
  },

  refreshBackupStatus: async () => {
    const { filePath } = get();
    if (!filePath) {
      set({ hasBackup: false });
      return;
    }
    try {
      const exists = await invoke<boolean>('check_backup_exists', {
        path: filePath,
      });
      set({ hasBackup: !!exists });
    } catch {
      // Fall back to hasBackup=false on any probing error; not fatal.
      set({ hasBackup: false });
    }
  },

  applyOverwrite: async () => {
    await runApply(true);
  },

  reloadAfterConflict: async () => {
    const { filePath } = get();
    if (!filePath) {
      // #695: conflictErrorState atomicity。filePath が無い場合
      // (sample mode 等) は load() を呼べないので、ここで null reset する
      // (plan §5.3 reloadAfterConflict() lifecycle 規約)。
      set({ conflictErrorState: null });
      return;
    }
    await get().load(filePath);
  },

  dismissConflict: () => {
    set({ conflictErrorState: null });
  },

  saveDraft: async () => {
    const { filePath, metadata } = get();
    if (!filePath || !metadata) return;
    // Clear any prior save error up-front so consumers see a fresh attempt.
    set({ draftSaving: true, draftSaveErrorState: null });
    try {
      await invoke('save_draft', { path: filePath, draft: metadata });
    } catch (e) {
      // Surface the failure via state — scheduleDraftSave's fire-and-forget
      // call would otherwise swallow the rejection silently (see F1 review).
      set({ draftSaveErrorState: toErrorState(e) });
    } finally {
      set({ draftSaving: false });
    }
  },

  loadDraft: async () => {
    const { filePath, metadata } = get();
    if (!filePath || !metadata) return;
    try {
      const raw = await invoke<unknown>('load_draft', { path: filePath });
      if (raw === null || raw === undefined) {
        set({ pendingDraft: null, draftLoadErrorState: null });
        return;
      }
      const parsed = MetadataSchema.parse(raw) as unknown as Metadata;
      // #517: if the draft was produced against a different source video,
      // it's stale — drop it rather than offering restore on the wrong file.
      // Normalize separator + case (Windows only) so the same file captured
      // with `C:\...` vs `C:/...` or `...MKV` vs `...mkv` round-trips as equal.
      if (
        normalizeSourcePath(parsed.source) !==
        normalizeSourcePath(metadata.source)
      ) {
        await invoke('clear_draft', { path: filePath });
        set({ pendingDraft: null, draftLoadErrorState: null });
        return;
      }
      set({ pendingDraft: parsed, draftLoadErrorState: null });
    } catch (e) {
      set({
        pendingDraft: null,
        draftLoadErrorState: toErrorState(e),
      });
    }
  },

  clearDraft: async () => {
    const { filePath } = get();
    if (!filePath) {
      set({ pendingDraft: null });
      return;
    }
    try {
      await invoke('clear_draft', { path: filePath });
    } finally {
      set({ pendingDraft: null });
    }
  },

  restoreDraft: () => {
    const { pendingDraft } = get();
    if (!pendingDraft) return;
    // Apply the draft to the store as an in-memory edit. The user still has
    // to press 適用 to persist, which mirrors the normal edit flow and gives
    // them a chance to back out.
    set({
      metadata: pendingDraft,
      dirty: true,
      pendingDraft: null,
    });
  },

  discardDraft: async () => {
    await get().clearDraft();
  },

  discardEdits: async () => {
    const { filePath } = get();
    cancelDraftSave();
    if (filePath) {
      // #589: drop the on-disk draft first so the trailing loadDraft() inside
      // load() does not re-surface the discarded edits as pendingDraft.
      try {
        await get().clearDraft();
      } catch {
        // draft may not exist; the subsequent load() is the source of truth
      }
      await get().load(filePath);
    } else {
      get().loadSample();
    }
  },

  loadSample: () => {
    cancelDraftSave();
    set({
      metadata: sampleMetadata,
      filePath: null,
      dirty: false,
      loadErrorState: null,
      applying: false,
      applyErrorState: null,
      hasBackup: false,
      restoring: false,
      restoreErrorState: null,
      loadedMtimeMs: null,
      conflictErrorState: null,
      pendingDraft: null,
      draftLoadErrorState: null,
      draftSaving: false,
      draftSaveErrorState: null,
    });
  },

  reloadFromDisk: async () => {
    const path = get().filePath;
    if (!path) return; // sample mode: no disk to reload
    try {
      // #834 order: read mtime BEFORE contents so a concurrent writer between
      // the two calls leaves the stored mtime <= content's (conservative).
      const mtime = await invoke<number | null>('get_metadata_mtime', { path });
      const raw = await invoke<unknown>('load_metadata', { path });
      const parsed = MetadataSchema.parse(raw);
      set({
        metadata: parsed as unknown as Metadata,
        loadedMtimeMs: mtime ?? null,
        dirty: false,
        loadErrorState: null,
        applyErrorState: null,
        restoreErrorState: null,
        conflictErrorState: null,
      });
      await get().refreshBackupStatus();
    } catch (e) {
      // reload failure surfaces an error but keeps the current in-memory
      // metadata (the crop already wrote to disk; this is a read failure).
      //
      // Note: on reload failure, loadedMtimeMs is intentionally left stale
      // (not reset here). This is conservatively SAFE: a later apply() will
      // compare the stale (older) mtime against the newer disk mtime and
      // detect a conflict (surfacing ConflictModal -> user reloads) rather
      // than silently clobbering external changes. (#893 R2-3)
      //
      // Phase 1 has no live caller of reloadFromDisk yet; the caller-context
      // behavior (e.g. how the MinimapScreen reacts to a reload failure) will
      // be finalized in the Phase 2 MinimapScreen wiring PR.
      set({ loadErrorState: toErrorState(e) });
    }
  },

  refreshFromDiskPreservingEdits: async () => {
    const path = get().filePath;
    if (!path) return; // sample mode: no disk to refresh from
    // #1106 Phase 2 review R2: await を跨いで別の録画が load され得る。読み出し
    // 対象 (`path`) と現在の `filePath` が食い違ったら何も install しない
    // (録画 A の metadata を B の filePath に載せると、その後の Apply が A の
    // match を B のファイルへ書き込み得る)。
    const stillLoaded = () => get().filePath === path;
    try {
      // reloadFromDisk と同じ順序 (mtime → 内容) で読む。逆順だと write が
      // 間に挟まったとき mtime が内容より古くなり、次の apply が「衝突なし」で
      // 古い前提のまま書き込み得る。
      const mtime = await invoke<number | null>('get_metadata_mtime', {
        path,
      });
      if (!stillLoaded()) return;
      const raw = await invoke<unknown>('load_metadata', { path });
      if (!stillLoaded()) return;
      const parsed = MetadataSchema.parse(raw) as unknown as Metadata;
      // #1106 Phase 2 review R1/R2: disk 側の変更 (indicator_layout / mtime) は
      // 取り込むが、GUI-only の編集フィールドは in-memory 側を正として引き継ぐ。
      // マージ元は **commit 時点の live state** を読む — entry 時の snapshot を
      // 使うと、await 中に入った編集が古い値で上書きされる。
      // `dirty` は変更しない (編集は未適用のまま)。
      const priorByIndex = new Map(
        (get().metadata?.matches ?? []).map((m) => [m.index, m]),
      );
      set({
        metadata: {
          ...parsed,
          matches: parsed.matches.map((m) => {
            const prior = priorByIndex.get(m.index);
            if (!prior) return m;
            return {
              ...m,
              ...(prior.name !== undefined ? { name: prior.name } : {}),
              ...(prior.type_override !== undefined
                ? { type_override: prior.type_override }
                : {}),
              ...(prior.edited !== undefined ? { edited: prior.edited } : {}),
            };
          }),
        },
        loadedMtimeMs: mtime ?? null,
        loadErrorState: null,
      });
    } catch (e) {
      // 読み出し失敗時は in-memory をそのまま残す (stale な mtime は次の
      // 実行 / apply で CAS 衝突として表面化する。黙って進めるより安全)。
      // 別の録画に切り替わっていたら、その画面に無関係な error を出さない。
      if (!stillLoaded()) return;
      set({ loadErrorState: toErrorState(e) });
    }
  },
  };
});
