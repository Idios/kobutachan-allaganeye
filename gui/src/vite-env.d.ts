/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** E2E runner build only (`VITE_E2E_SEAM=1`); enables test-only window hooks. */
  readonly VITE_E2E_SEAM?: string;
}

/**
 * gui/package.json の version を build 時に埋め込んだ定数 (#944 §D)。
 * 定義は `gui/vite.config.ts` の `define`。
 */
declare const __APP_VERSION__: string;
