// One-shot screenshot capture for the README's GUI gallery.
//
// Drives the vite dev build (port 1420) headless via Playwright. For each
// screen, navigates via the Zustand stores exposed during dev, captures a
// PNG, and writes it to image/0N-name.png.
//
// The list of screenshots is NOT hard-coded here -- it is read from
// image/screenshot-manifest.json, the same table that
// scripts/check_screenshot_freshness.py reads. Keeping one table means a
// screenshot cannot be added to the capture run without also entering the
// freshness gate's scope (#944).
//
// Playwright is a maintainer-only one-shot dependency and is deliberately NOT
// declared in gui/package.json: CI does not need it, and anyone running the
// capture still has to fetch the browser explicitly with
// `npx playwright install chromium` (which pulls both the full chromium and the
// headless shell build). Install it transiently:
//
//   cd gui && npm install --no-save playwright && npx playwright install chromium
//
// Then, with `cd gui && npm run dev` up in another terminal, run from the repo
// root:
//
//   node scripts/capture-readme-screens.mjs
//   python scripts/check_screenshot_freshness.py --update
//
// NOTE (#1008): the import below resolves playwright **from gui/**, not from
// this file's directory. A bare `import 'playwright'` would walk
// scripts/ -> <repo root>/node_modules (neither exists) and fail with
// ERR_MODULE_NOT_FOUND, even though the install above succeeded. Anchoring the
// resolver at gui/package.json is what makes the documented command work; if
// you move this script, keep the anchor pointing at gui/.
//
// NOTE (2026-08-20 / 2026-10-28 実測): capture is not byte-deterministic.
// 2026-08-20 の同一環境での 2 連続撮影では 02-detecting と 04-preview が毎回
// 変わり、01/03/05 は byte 一致だった。しかし 2026-10-28 には source を変えて
// いないのに 01-drop が差分になった (環境差)。つまり **どの screen も環境が
// 変われば drift しうる** ので、"PNG が byte 一致した" を判定基準にしない。
// The freshness gate's *drift contract* is GUI sources; the per-image digests it
// records exist only to catch images swapped after the record, not to promise
// determinism.
//
// NOTE (WSL2 + Windows 並列開発、#1236): README ギャラリーは Windows 配布向けの
// UI 例として掲載しており、Linux (WSL2 / Noto CJK) と Windows (Meiryo / Yu Gothic UI)
// では日本語フォントの描画が異なる。sample mode の擬似パス (`E:/videos/...`) も
// Windows 配布前提で意図的に維持しているため、README 用スクショを意図的に再撮影する
// 際は原則 Windows 側で撮る（WSL2 側で撮る場合は全枚同時に揃えてフォント差を明記する）。
//
// Recording convention when a re-capture was only needed to clear the gate
// (#1008):
//   1. Decide whether a rendering change was intended. If not, revert the
//      images (`git checkout -- image/`) and run
//      `python scripts/check_screenshot_freshness.py --update` (it rewrites
//      the recorded digests: sources_sha256 AND each PNG sha256, so it must be
//      the last step, after the images are final).
//   2. If the capture failed midway, the PNGs are partially overwritten.
//      Revert them first and never run `--update` on a mixed set.
//   3. Record "描画変更なし / 画像は revert" in the PR body or commit message so
//      the next reader knows the images were not silently refreshed.
//   4. Re-capture is done ONCE per PR, immediately before the final commit (not
//      while still editing). During implementation/fixes, only run the checker
//      without `--update` to see whether drift exists.
//   5. If only `image/screenshot-manifest.json`'s `source_exclude` changed (for
//      example a non-rendering source such as `gui/src/utils/**` was excluded),
//      revert the images first and run `--update` once to re-baseline the digest.
//      The recorded PNG sha256 values stay unchanged in that case.

import { createRequire } from 'node:module';
import { mkdirSync, readFileSync } from 'node:fs';
import { resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(__dirname, '..');

// Resolve playwright from gui/node_modules (#1008). See the docstring above.
const requireFromGui = createRequire(new URL('../gui/package.json', import.meta.url));
let chromium;
try {
  ({ chromium } = requireFromGui('playwright'));
} catch (err) {
  console.error(
    [
      'playwright を gui/node_modules から解決できませんでした (#1008)。',
      '  cd gui && npm install --no-save playwright && npx playwright install chromium',
      `  (原因: ${err?.code ?? err?.message ?? err})`,
    ].join('\n'),
  );
  process.exit(1);
}
const IMAGE_DIR = resolve(ROOT, 'image');
mkdirSync(IMAGE_DIR, { recursive: true });

const MANIFEST_PATH = resolve(IMAGE_DIR, 'screenshot-manifest.json');
const manifest = JSON.parse(readFileSync(MANIFEST_PATH, 'utf-8'));
if (!Array.isArray(manifest.screenshots) || manifest.screenshots.length === 0) {
  throw new Error(`${MANIFEST_PATH} has no screenshots[] entries`);
}

const VITE_URL = 'http://127.0.0.1:1420/';
const VIEWPORT = { width: 1600, height: 1000 };

// Inline replica of @tauri-apps/api/mocks (mockIPC + mockWindows +
// mockConvertFileSrc). Must run in addInitScript BEFORE any React module
// loads, so we cannot import the helper module — install __TAURI_INTERNALS__
// directly.
const TAURI_INIT_SCRIPT = `
(() => {
  const callbacks = new Map();
  const listeners = new Map();
  window.__MOCK_LISTENERS__ = listeners;
  const handleCmd = (cmd, args) => {
    if (cmd === 'plugin:event|listen') {
      const list = listeners.get(args.event) || [];
      list.push(args.handler);
      listeners.set(args.event, list);
      return args.handler;
    }
    if (cmd === 'plugin:event|emit') return null;
    if (cmd === 'plugin:event|unlisten') return null;
    if (cmd === 'check_backup_exists') return false;
    if (cmd === 'get_metadata_mtime') return null;
    if (cmd === 'read_recent') return [];
    if (cmd === 'add_recent' || cmd === 'clear_recent') return null;
    if (cmd === 'enumerate_h264_encoders') {
      return [{ slot_index: 0, encoder_kind: 'Libx264', display_label: 'libx264 (CPU)' }];
    }
    if (cmd === 'register_video') {
      return { url: 'about:blank', token: 'mock-token' };
    }
    if (cmd === 'generate_match_thumbnails') return [];
    if (cmd === 'probe_video') {
      return { width: 1920, height: 1080, fps: 60, codec: 'h264', duration_s: 10228 };
    }
    if (cmd === 'probe_environment_info') {
      return { os: 'windows', cpu: 'mock', gpu_vendors_available: [] };
    }
    if (cmd === 'is_process_running') return false;
    if (cmd === 'get_log_dir') return 'C:/mock/log';
    if (cmd === 'read_error_log_tail') return '';
    if (cmd === 'load_draft') return null;
    if (cmd === 'clear_draft' || cmd === 'save_draft') return null;
    if (cmd === 'force_exit_app' || cmd === 'kill_tracked_processes' ||
        cmd === 'open_folder_in_explorer') {
      return null;
    }
    // Long-running commands: leave pending forever so the UI sits in its
    // initial in-flight state.
    if (cmd === 'load_metadata' || cmd === 'apply_changes' ||
        cmd === 'restore_from_original' || cmd === 'start_export' ||
        cmd === 'start_detect') {
      return new Promise(() => {});
    }
    return null;
  };
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: 'main' },
      currentWebview: { windowLabel: 'main', label: 'main' },
    },
    convertFileSrc: (filePath, protocol = 'asset') =>
      \`http://\${protocol}.localhost/\${encodeURIComponent(filePath)}\`,
    invoke: async (cmd, args) => handleCmd(cmd, args),
    transformCallback: (callback, once = false) => {
      const id = window.crypto.getRandomValues(new Uint32Array(1))[0];
      callbacks.set(id, (data) => {
        if (once) callbacks.delete(id);
        if (callback) callback(data);
      });
      return id;
    },
    unregisterCallback: (id) => callbacks.delete(id),
    runCallback: (id, data) => {
      const cb = callbacks.get(id);
      if (cb) cb(data);
    },
    callbacks,
    postMessage: () => {},
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: (event, id) => callbacks.delete(id),
  };
  window.__TAURI__ = { event: { listen: async () => () => {} } };
})();
`;

// Sample mode helpers. Importing vite-served module URLs lets us reach the
// Zustand stores from page.evaluate. The /src/ path matches Vite's default
// devserver route mapping.
async function navigateTo(page, screen, { withSample = true, selectMatch = null } = {}) {
  await page.evaluate(
    async ({ screen, withSample, selectMatch }) => {
      const meta = await import('/src/state/metadataStore.ts');
      const app = await import('/src/state/appStateStore.ts');
      if (withSample) meta.useMetadataStore.getState().loadSample();
      if (selectMatch !== null) app.useAppStateStore.getState().selectMatch(selectMatch);
      app.useAppStateStore.getState().navigate(screen);
    },
    { screen, withSample, selectMatch }
  );
  // Allow React to flush and any css transitions to settle.
  await page.waitForTimeout(700);
}

// image/capture-frame.jpg は **撮影専用の入力** であって README に貼る素材では
// ない。sample mode の mock は register_video に about:blank を返すため
// <video> が何も描画せず、minimap 画面のスクショが「空の黒帯 + 設定欄」になって
// 何をする画面か伝わらなかった (#944 レビュー指摘)。実映像の 1 フレームを
// <video> の背景として敷いて、切り抜き対象が見える状態で撮る。
//
// 素材は実録画から crop したもので、chat log / パーティ一覧 / プレイヤー
// ネームプレートを含まない領域だけを切り出してある (映っている文字は NPC 名と
// 自分の HP/MP バーのみ)。エリアマップが見えることが要件なので、
// image/observation-target.gif (320x211、エリアマップが映っていない) は使えない。
const CAPTURE_FRAME = resolve(IMAGE_DIR, 'capture-frame.jpg');

async function showVideoPlaceholder(page, testId) {
  const b64 = readFileSync(CAPTURE_FRAME).toString('base64');
  await page.addStyleTag({
    content: `
      /* src が読めない <video> は intrinsic size 300x140 のままなので、
         実映像が入ったときと同じ「ペインいっぱいにアスペクト比維持」へ寄せる。
         比率は capture-frame.jpg (1100x620) に合わせて crop を出さない。 */
      [data-testid="${testId}"] {
        background-image: url("data:image/jpeg;base64,${b64}");
        background-size: cover;
        background-position: top left;
        height: 100%;
        width: auto;
        aspect-ratio: 1100 / 620;
      }
    `,
  });
}

async function hideDevSwitcher(page) {
  // The StateSwitcher floating pill is dev-only and not part of the final
  // product. Hide it for the screenshots so the README shows the real UI.
  await page.addStyleTag({
    content: `[aria-label="screen switcher (dev)"] { display: none !important; }`,
  });
}

// image/ 直下の連番 PNG 名だけを許す。`name` は manifest 由来で、そのまま
// resolve(IMAGE_DIR, name) の書き込み先になる -- `../../x.png` や絶対パスは
// image/ の外へ抜けて既存ファイルを上書きする (node の path.resolve で実測)。
// scripts/check_screenshot_freshness.py の _SCREENSHOT_NAME_RE と同じ集合。
const SCREENSHOT_NAME = /^[0-9]{2}-[a-z0-9-]+\.png$/;

async function capture(page, name) {
  if (!SCREENSHOT_NAME.test(name)) {
    throw new Error(
      `refusing to write screenshot outside image/: ${JSON.stringify(name)}`
    );
  }
  const file = resolve(IMAGE_DIR, name);
  await page.screenshot({ path: file, fullPage: false });
  console.log(`  wrote ${file}`);
}

const browser = await chromium.launch();
try {
  const context = await browser.newContext({ viewport: VIEWPORT });
  await context.addInitScript(TAURI_INIT_SCRIPT);
  const page = await context.newPage();
  page.on('pageerror', (err) => console.warn('  pageerror:', err.message));
  page.on('console', (msg) => {
    if (msg.type() === 'error') console.warn('  console.error:', msg.text());
  });

  await page.goto(VITE_URL, { waitUntil: 'networkidle' });
  await page.waitForSelector('[aria-label="screen switcher (dev)"]', { timeout: 10_000 });
  await hideDevSwitcher(page);

  // Per-screen setup. Keyed by the `screen` value in the manifest so the
  // manifest stays the single list of what gets captured; anything bespoke a
  // screen needs to look right lives here.
  const SETUP = {
    drop: async () => {
      await navigateTo(page, 'drop', { withSample: false });
    },
    detecting: async () => {
      await captureDetecting(page);
    },
    complete: async () => {
      await navigateTo(page, 'complete', { withSample: true });
    },
    preview: async () => {
      await navigateTo(page, 'preview', { withSample: true, selectMatch: 4 });
    },
    export: async () => {
      await navigateTo(page, 'export', { withSample: true });
    },
    indicators: async () => {
      await setupIndicators(page);
    },
    // #1131 Phase B2: 候補一覧 + バック切り抜きの前後秒数フォームがこの画面の
    // 主目的なので、候補が並んだ idle 状態を撮る。
    clips: async () => {
      await setupClips(page);
    },
    // #944 §D で画面タイトルを入れたので README に載せられるようになった。
    minimap: async () => {
      // .videoPane は flex:1 なので、既定の 1000px では下の設定欄と一覧に
      // 押されて数十 px まで潰れる。実アプリで最大化したときの見え方に近づける
      // ため、この画面だけ縦に広い viewport で撮る。
      await page.setViewportSize({ width: VIEWPORT.width, height: 1250 });
      await navigateTo(page, 'minimap', { withSample: true, selectMatch: 0 });
      await showVideoPlaceholder(page, 'minimap-video');
      // 切り抜き領域を入れておく。全部 0 のままだと「何を指定する欄なのか」が
      // 伝わらないため、エリアマップに重なる値を入れて撮る。
      for (const [label, value] of [
        ['region x', '12'],
        ['region y', '8'],
        ['region width', '330'],
        ['region height', '300'],
      ]) {
        await page.fill(`[aria-label="${label}"]`, value);
      }
      await page.waitForTimeout(300);
    },
  };

  const unknown = manifest.screenshots.filter((s) => !(s.screen in SETUP));
  if (unknown.length > 0) {
    // Fail closed: a manifest entry with no setup here would otherwise be
    // captured from whatever screen happened to be showing.
    throw new Error(
      `no capture setup for screen(s): ${unknown.map((s) => `${s.screen} (${s.file})`).join(', ')}`
    );
  }

  for (const { file, screen } of manifest.screenshots) {
    console.log(screen);
    // 各 screen の SETUP が viewport を上書きできるよう、毎回既定へ戻してから
    // 呼ぶ (順序に依存させない)。
    await page.setViewportSize(VIEWPORT);
    await SETUP[screen]();
    await capture(page, file);
  }

  console.log('done');
} finally {
  await browser.close();
}

// #1106 Phase 3: 「検出完了 + イベント一覧」がこの画面の主目的なので、その
// 状態を撮る。値は実録画 (`20260116_1.mp4`、1080p) の実測に合わせてある
// (layout は PR #1118 の実測値、イベントは GT の時刻を 1.5 秒幅にして流用)。
//
// 結果表示は Phase 2 review R1 のスコープ判定で
// `metadataStore.filePath === indicatorsStore.metadataPath` のときだけ有効になる。
// sample mode は filePath が null なので、そのままでは complete を描けない。
// 撮影時だけ filePath を実ファイル相当の値へ差し替える (ヘッダの動画パスは
// `metadata.source` から出るので sample metadata のままで問題ない)。
async function setupIndicators(page) {
  // 完了状態は一覧が短く、既定の 1000px では下半分が空く。実ウィンドウで
  // 内容が収まる高さに寄せて撮る (minimap が縦に伸ばすのと逆向きの調整)。
  await page.setViewportSize({ width: VIEWPORT.width, height: 720 });
  await navigateTo(page, 'indicators', { withSample: true });
  await page.evaluate(async () => {
    const meta = await import('/src/state/metadataStore.ts');
    const indicators = await import('/src/state/indicatorsStore.ts');
    const metadataPath = 'E:/videos/2026-04-08 21-14-05_metadata.json';
    meta.useMetadataStore.setState({ filePath: metadataPath });
    indicators.useIndicatorsStore.setState({
      status: 'complete',
      metadataPath,
      phase: null,
      processedSeconds: null,
      totalSeconds: null,
      layout: {
        anchor_x: 0.321875,
        anchor_y: 0.568519,
        scale: 1.0,
        support: 6,
        confidence: 0.972,
        source: 'anchor',
      },
      events: [
        { signal_id: 'ko_indicator', timestamp: 493.4, end: 494.9, score: 0.93, evidence: { samples: 15 }, match_index: 3 },
        { signal_id: 'assist_indicator', timestamp: 512.1, end: 513.6, score: 0.81, evidence: { samples: 14 }, match_index: 3 },
        { signal_id: 'assist_indicator', timestamp: 515.5, end: 517.0, score: 0.84, evidence: { samples: 15 }, match_index: 3 },
        { signal_id: 'ko_indicator', timestamp: 584.3, end: 585.8, score: 0.94, evidence: { samples: 15 }, match_index: 3 },
        { signal_id: 'assist_indicator', timestamp: 623.2, end: 624.7, score: 0.79, evidence: { samples: 14 }, match_index: 4 },
        { signal_id: 'ko_indicator', timestamp: 631.4, end: 632.9, score: 0.91, evidence: { samples: 15 }, match_index: 4 },
        { signal_id: 'ko_indicator', timestamp: 847.2, end: 848.7, score: 0.95, evidence: { samples: 15 }, match_index: 5 },
        { signal_id: 'assist_indicator', timestamp: 866.7, end: 868.2, score: 0.83, evidence: { samples: 14 }, match_index: 5 },
      ],
      error: null,
    });
  });
  await page.waitForTimeout(400);
}

// #1131 Phase B2: クリップ切り抜き画面。sample metadata には `events` が無いので、
// 実録画 (`20260116_1.mp4`) の KO / ASSIST 時刻をそのまま流用して候補を並べる
// (indicators の screenshot と同じ値)。一覧は `metadata.events` を SSoT に復元する
// ので、撮影時も store ではなく metadata を差し替える。
//
// `match_index` は **sample metadata の試合区間に合わせて 1** にする。画面は
// 実際に書き出される区間 (CLI の束ね + 試合区間クランプ) を出すので、区間外の
// `match_index` を書くと全行が「範囲外」になってしまう。
async function setupClips(page) {
  await page.setViewportSize({ width: VIEWPORT.width, height: 620 });
  await navigateTo(page, 'clips', { withSample: true });
  await page.evaluate(async () => {
    const meta = await import('/src/state/metadataStore.ts');
    const current = meta.useMetadataStore.getState().metadata;
    if (current === null) return;
    meta.useMetadataStore.setState({
      filePath: 'E:/videos/2026-04-08 21-14-05_metadata.json',
      metadata: {
        ...current,
        events: [
          { signal_id: 'ko_indicator', timestamp: 493.4, end: 494.9, score: 0.93, evidence: { samples: 15 }, match_index: 1 },
          { signal_id: 'assist_indicator', timestamp: 512.1, end: 513.6, score: 0.81, evidence: { samples: 14 }, match_index: 1 },
          { signal_id: 'assist_indicator', timestamp: 515.5, end: 517.0, score: 0.84, evidence: { samples: 15 }, match_index: 1 },
          { signal_id: 'ko_indicator', timestamp: 584.3, end: 585.8, score: 0.94, evidence: { samples: 15 }, match_index: 1 },
          { signal_id: 'assist_indicator', timestamp: 623.2, end: 624.7, score: 0.79, evidence: { samples: 14 }, match_index: 1 },
          { signal_id: 'ko_indicator', timestamp: 631.4, end: 632.9, score: 0.91, evidence: { samples: 15 }, match_index: 1 },
        ],
        // #135: スコア順 / 上位 N 件の UI を撮るため、L6 のハイライトも入れる。
        // 値は上記 events を既定窓 ±10 秒で束ねたときのスコア (小数 3 桁)。
        highlights: [
          { index: 1, match_index: 1, start: 623.2, end: 632.9, score: 0.464, event_positions: [5, 6], signal_ids: ['assist_indicator', 'ko_indicator'] },
          { index: 2, match_index: 1, start: 512.1, end: 517.0, score: 0.402, event_positions: [2, 3], signal_ids: ['assist_indicator'] },
          { index: 3, match_index: 1, start: 493.4, end: 494.9, score: 0.4, event_positions: [1], signal_ids: ['ko_indicator'] },
          { index: 4, match_index: 1, start: 584.3, end: 585.8, score: 0.4, event_positions: [4], signal_ids: ['ko_indicator'] },
        ],
      },
    });
  });
  await page.waitForTimeout(400);
}

async function captureDetecting(page) {
  // For detecting we need a non-null selectedVideoPath so the
  // sample-fallback branch in DetectingScreen does NOT auto-redirect
  // us to "complete". invoke('start_detect') is pending-forever in the
  // mock, so the screen subscribes to 'detect-progress' events — we
  // then fire a synthetic sequence so the UI renders Detecting + Refining
  // progress bars, probe meta, and a log strip.
  await page.evaluate(async () => {
    const app = await import('/src/state/appStateStore.ts');
    app.useAppStateStore
      .getState()
      .setSelectedVideoPath('E:/videos/2026-04-08 21-14-05.mkv');
  });
  await navigateTo(page, 'detecting', { withSample: false });
  // Give DetectingScreen a moment to register its detect-progress listener.
  await page.waitForTimeout(300);
  await page.evaluate(() => {
    const internals = window.__TAURI_INTERNALS__;
    const listeners = window.__MOCK_LISTENERS__;
    if (!listeners || !listeners.has('detect-progress')) return;
    const fire = (payload) => {
      for (const id of listeners.get('detect-progress')) {
        internals.runCallback(id, { event: 'detect-progress', payload, id: 0 });
      }
    };
    fire({ phase: 'probing', meta: { width: 1920, height: 1080, fps: 60, codec: 'h264', duration_s: 10228.7 } });
    fire({ phase: 'scan', percent: 48.0, log: '[02:34] scan 1228 / 2557 (48.0%)' });
    fire({ phase: 'scan', percent: 64.0, log: '[03:02] scan 1636 / 2557 (64.0%)' });
    fire({ phase: 'scan', percent: 78.0, log: '[03:48] scan 1994 / 2557 (78.0%)' });
    fire({ phase: 'refine', percent: 12.0, log: '[04:12] refine 1 / 9' });
  });
  await page.waitForTimeout(400);
}
