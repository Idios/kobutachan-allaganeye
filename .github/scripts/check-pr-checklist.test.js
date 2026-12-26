// .github/scripts/check-pr-checklist.test.js
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { countAcceptanceCriteriaCheckboxes } = require('./check-pr-checklist.js');

const CHECKER_PATH = path.join(__dirname, 'check-pr-checklist.js');
const TEMPLATE_PATH = path.join(__dirname, '..', 'pull_request_template.md');

/**
 * actions/github-script 経由の実行を子プロセスで再現し、**生の exit code** を観測する (#936)。
 * `core.setFailed` は @actions/core と同じく `process.exitCode = 1` を立てる実装にしてある。
 * カウント関数の戻り値を assert するだけでは「gate が実際に CI を red にするか」を検証できないため、
 * 発火実証はこのハーネス経由で行う。
 */
const CHILD_SOURCE = `
const checker = require(process.env.CHECKER_PATH);
const core = {
  info: (m) => process.stdout.write('[info] ' + m + '\\n'),
  setFailed: (m) => { process.stdout.write('::error::' + m + '\\n'); process.exitCode = 1; },
};
const context = {
  repo: { owner: 'Idios', repo: 'kobutachan-allaganeye' },
  payload: {
    pull_request: {
      number: 1,
      body: process.env.PR_BODY,
      user: process.env.PR_USER_TYPE ? { type: process.env.PR_USER_TYPE } : undefined,
    },
  },
};
// PR_FILES 未指定なら「1 file の code PR」を既定にする。#945 で checker が fail-closed に
// なったため、files を渡さない既存テストが全部 red になるのを避ける (それらは俯瞰レビュー検査の
// 対象外を見ているテストであり、file list の可用性を測る意図ではない)。
const DEFAULT_FILES = [{ filename: 'allaganeye/x.py', status: 'modified' }];
const listFiles = process.env.PR_FAIL_LIST_FILES
  ? async () => { throw new Error('simulated API failure'); }
  : async () => ({ data: process.env.PR_FILES ? JSON.parse(process.env.PR_FILES) : DEFAULT_FILES });
// #1102: PR 本文は API から最新を読む。未指定なら payload と同じ本文を返し、既存テストの
// 意味 (payload の body を見る) を変えない。
const get = process.env.PR_FAIL_GET
  ? async () => { throw new Error('simulated pulls.get failure'); }
  : async () => ({
      data: {
        body: process.env.PR_API_BODY !== undefined ? process.env.PR_API_BODY : process.env.PR_BODY,
      },
    });
const github = { rest: { pulls: { listFiles, get } } };
checker({ github, context, core }).catch((e) => {
  process.stdout.write('[throw] ' + e.message + '\\n');
  process.exitCode = 2;
});
`;

function runCheckerProcess(body, userType, files, opts) {
  const env = { ...process.env, CHECKER_PATH, PR_BODY: body };
  if (userType) env.PR_USER_TYPE = userType;
  else delete env.PR_USER_TYPE;
  if (files) env.PR_FILES = JSON.stringify(files);
  else delete env.PR_FILES;
  if (opts && opts.failListFiles) env.PR_FAIL_LIST_FILES = '1';
  else delete env.PR_FAIL_LIST_FILES;
  if (opts && opts.apiBody !== undefined) env.PR_API_BODY = opts.apiBody;
  else delete env.PR_API_BODY;
  if (opts && opts.failGet) env.PR_FAIL_GET = '1';
  else delete env.PR_FAIL_GET;
  const result = spawnSync(process.execPath, ['-e', CHILD_SOURCE], { env, encoding: 'utf8' });
  return { status: result.status, stdout: result.stdout || '', stderr: result.stderr || '' };
}

/**
 * 現行 `.github/pull_request_template.md` と同じ heading 階層を持つ本文を組み立てる。
 * Self-Test Report 節の中身だけを差し替えられるようにしてある。
 */
function templateShapedBody(selfTestItems) {
  return `
## 受け入れ条件

- [x] 条件 1 — 対応 diff: \`foo.py:1\`

## PR チェックリスト (Iron Law 遵守確認)

### Iron Law 1: 受け入れ条件検証

- [ ] 元 issue の \`## 受け入れ条件\` を上記で逐条検証した
- [ ] UI/出力変更の場合、実サンプルを本文に添付した

### Iron Law 3: スコープ遵守 (scope-guard)

- [ ] 変更ファイルがすべて元 issue のスコープ内であることを確認した
- [ ] スコープ外変更がある場合、理由と子 issue 番号を記載した

### Iron Law 4: クローズキーワード禁止

- [ ] 本文・コミットメッセージにクローズキーワードが含まれていない

### Iron Law 6: PR 作成前検証

#### ベース同期確認 (Pre-flight)

- PR 作成時の base HEAD: \`b5de787\`

#### Self-Test Report (machine-verified — 全件 \`[x]\` で validate-checklist 通過)

${selfTestItems}

#### 関連ドキュメント / マトリクス更新

- [ ] 関連ドキュメント更新 — 該当なしなら \`[x]\` + 理由付記
- [ ] AGENTS.md / \`docs/l2-workflow.md\` の更新要否確認

#### 実機検証 (machine-unverifiable — plain bullet で書く)

- 該当なし (gpu_detector.py / audio/ / video/detector.py / gui/ 変更なし)
`;
}

// --- #967: GitHub のレンダリングとの整合 -------------------------------------
//
// 期待値は推測ではなく **GitHub 自身の GFM renderer** (`gh api markdown`) の出力から決めた。
// 各ケースは「未消化 checkbox が GitHub 上で何個見えるか」を測り、それと counter を一致させる。
// renderer の実測結果 (2026-08-08、`aria-label="Incomplete task"` の個数と heading tag):
//
//   ケース                          GitHub の描画                       期待 unchecked
//   ------------------------------- ----------------------------------- --------------
//   h4 (対照)                       <h4> + 未消化 1                     1
//   1 / 3 / 4 space インデント h4   <h4> + 未消化 1 (list 直後は h4)    1
//   h1 / h5 / h6                    <h1>/<h5>/<h6> + 未消化 1           1
//   blockquote 内 heading           <h4> + 未消化 1                     1
//   `####` + tab 区切り             <h4> + 未消化 1                     1
//   閉じ ATX (`#### ... ####`)      <h4> + 未消化 1                     1
//   U+2011 ハイフンの heading text  <h4> + 未消化 1                     1
//   `####` + U+3000 区切り          heading にならない (段落)           0
//   setext (`---` 下線)             <hr> になり heading にならない      0
//   `**bold**` 疑似見出し           heading にならない                  0
//   blockquote 内 fence             未消化 0 (code)                     0
//   list 配下 4 space の fence      未消化 0 (code)                     0
//   root の 4 space インデント行    未消化 0 (indented code block)      0
//   コメント内の孤立 fence          未消化 1 (節も普通に描画される)     1
//
// 「heading にならない」ケースで 0 なのは、GitHub 上にも Self-Test Report 節が存在しないため。
// 節と項目の存在自体を要求するか (自己申告 gate をやめるか) は #967 修正方針 6 で別途判断する。

// 実テンプレートと同じ「受け入れ条件節 → 介在 h2 → Self-Test 節」構造。
// **介在 h2 は load-bearing**: これが無いと Self-Test heading を認識できなくても項目が
// 受け入れ条件節に吸収されて数えられてしまい、gate としての差が出ない (テスト自体が false-green)。
const TPL_PREFIX = [
  '## 受け入れ条件',
  '',
  '- [x] 条件 1',
  '',
  '## PR チェックリスト (Iron Law 遵守確認)',
  '',
].join('\n');
const ST_TITLE = 'Self-Test Report (machine-verified)';

/** テンプレート構造 + Self-Test 節 (heading の形を差し替え) + 未消化 1 件 */
function stBody(headingLine, item = '- [ ] pytest') {
  return `${TPL_PREFIX}${headingLine}\n\n${item}\n`;
}

// [label, body, 期待 unchecked] — 期待値は上記 renderer 実測から導出
const RENDER_ORACLE_CASES = [
  // GitHub が Self-Test heading として描画する = 節として認識すべき (unchecked 1)
  ['h4 対照', stBody(`#### ${ST_TITLE}`), 1],
  ['1 space インデント h4', stBody(` #### ${ST_TITLE}`), 1],
  ['3 space インデント h4', stBody(`   #### ${ST_TITLE}`), 1],
  ['h1', stBody(`# ${ST_TITLE}`), 1],
  ['h5', stBody(`##### ${ST_TITLE}`), 1],
  ['h6', stBody(`###### ${ST_TITLE}`), 1],
  ['tab 区切り', stBody(`####\t${ST_TITLE}`), 1],
  ['閉じ ATX (trailing hashes)', stBody(`#### ${ST_TITLE} ####`), 1],
  ['U+2011 ハイフンの heading text', stBody('#### Self‑Test Report (machine-verified)'), 1],
  ['blockquote 内 heading', `${TPL_PREFIX}> #### ${ST_TITLE}\n>\n> - [ ] pytest\n`, 1],
  ['setext は heading として認識しない (下記のトレードオフ参照)', `${TPL_PREFIX}${ST_TITLE}\n---\n\n- [ ] pytest\n`, 0],

  // GitHub が heading として描画しない = 節が存在しない (unchecked 0)
  ['U+3000 区切りは heading でない', stBody(`####　${ST_TITLE}`), 0],
  ['bold 疑似見出しは heading でない', stBody(`**${ST_TITLE}**`), 0],
  ['4 space インデントは list 文脈が無ければ indented code block', stBody(`    #### ${ST_TITLE}`), 0],
];

for (const [label, body, expected] of RENDER_ORACLE_CASES) {
  test(`#967 heading 認識が GitHub の描画と一致する: ${label}`, () => {
    const result = countAcceptanceCriteriaCheckboxes(body);
    assert.equal(result.unchecked, expected, `body:\n${body}`);
  });
}

test('#967: 4 space インデント heading は list 文脈なら heading (renderer 実測)', () => {
  // 直前が list の場合、GitHub は 4 space インデントの `#### ...` を <h4> として描画する
  // (list item の継続扱い)。同じ 4 space でも文脈で意味が変わる。
  const body = `## 受け入れ条件\n\n- [x] 条件 1\n\n    #### ${ST_TITLE}\n\n    - [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

// --- setext を認識しないトレードオフ (実測で決めた) ---------------------------
//
// GitHub は「段落 + `---`」を setext h2 として描画するので、素直に実装すると Self-Test 節を
// setext で書いた本文も拾える。しかし実測すると:
//   - 実在 31 本で setext 見出しを使った本文は **0 件**
//   - `---` 区切りを含む本文は **3 件** (表や引用の直後に置く形はこの repo の PR 本文で頻出)
// 後者では直前行が段落扱いになり、**偽の setext heading が対象節を打ち切る false-green** が出る
// (renderer 実測で確認。実在 PR #943 の本文に `---` を 1 行足すと exit 1 → exit 0 に反転した)。
// 得るものが 0 件で害が 3 件なので、setext は認識しない側に倒す。
// 代償として setext 形の Self-Test 節は gate 対象外になる (宣言済みの近似)。

test('#967: 表の直後の `---` は偽の heading を作らない (節を打ち切らない)', () => {
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n| 項目 | 結果 |\n| --- | --- |\n| pytest | pass |\n---\n\n- [ ] ruff\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967: 引用の直後の `---` も偽の heading を作らない', () => {
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n> 注記: GPU 実機は未検証\n---\n\n- [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

// --- checkbox の box に入る Unicode 空白 --------------------------------------

for (const [label, ch] of [
  ['全角空白 (日本語 IME)', '\u3000'],
  ['NBSP (copy-paste)', '\u00a0'],
  ['tab', '\t'],
]) {
  test(`#967 false-green: box が ${label} でも未消化として数える`, () => {
    // GFM は box の中身が 1 文字の空白なら未消化 task item として描画する
    // (renderer 実測: Incomplete task 1 個)。ASCII space 固定だと日本語環境で素通りする。
    const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n- [x] ruff\n- [${ch}] pytest 未実施\n`;
    const result = countAcceptanceCriteriaCheckboxes(body);
    assert.equal(result.unchecked, 1);
  });
}

test('#967 false-green: U+3000 区切りの兄弟行は節を打ち切らない', () => {
  // GitHub は `####　関連ドキュメント` を heading にしないので Self-Test 節は続いており、
  // 未消化 1 件が描画される (renderer 実測: <h4> Self-Test + Incomplete task 1)。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n####　関連ドキュメント\n\n- [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967 false-red: blockquote 内の fenced code block は数えない', () => {
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n- [x] pytest\n\n> \`\`\`markdown\n> - [ ] 引用された未消化\n> \`\`\`\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 2);
});

test('#967 false-red: list 配下 4 space インデントの fence は数えない', () => {
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n- [x] pytest\n\n    抜粋:\n\n    \`\`\`markdown\n    - [ ] ruff check\n    \`\`\`\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  // `unchecked === 0` だけを見ると「何も数えない」退行実装でも通ってしまうので、
  // 節内の可視項目が数えられていること (positive control) も同時に固定する。
  assert.equal(result.checked, 2, 'fence 外の [x] は数える (受け入れ条件 1 + Self-Test 1)');
  assert.equal(result.selfTestItems, 1);
});

test('#967 false-red: root の 4 space インデント行は indented code block として数えない', () => {
  // renderer 実測: <pre> になり Incomplete task は 0 個。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n- [x] pytest\n\n段落:\n\n    - [ ] インデントコードブロック内\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967: list 配下 4 space インデントの入れ子 checkbox は数える', () => {
  // 上記の裏。同じ 4 space でも親 list があれば GitHub は task item として描画する。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n- [x] 親\n    - [ ] 4 space の入れ子\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967 false-green: backtick fence の info string に backtick があると fence は開かない', () => {
  // CommonMark §4.5: backtick fence の info string は backtick を含めない。含む場合 fence は
  // 開かないため後続行は通常の markdown として描画される (renderer 実測: Incomplete task 1)。
  // Codex adversarial-review [high]。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n\`\`\` \`pytest\`\n- [ ] pytest\n\`\`\`\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967: tilde fence の info string は backtick を含んでよい (対照)', () => {
  // tilde fence には backtick 制約がないため fence は開き、中身は code になる
  // (renderer 実測: Incomplete task 0)。上の修正でこちらを壊さないことを固定する。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n~~~ \`pytest\`\n- [ ] inside tilde code\n~~~\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967 false-red: 閉じ fence の後ろに文字がある行は fence を閉じない', () => {
  // CommonMark §4.5: 閉じ fence は空白 / tab のみを後続に許す。`\`\`\` still code` は
  // code 内容であり fence を閉じない (renderer 実測: Incomplete task 0)。
  // Codex adversarial-review [medium]。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n\`\`\`markdown\n\`\`\` still code\n- [ ] not visible\n\`\`\`\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967 false-green: 行中で開いた HTML コメントは後続行を飲み込まない', () => {
  // 行頭の `<!--` は HTML block を開始するが、**行中**の `<!--` は inline HTML であり
  // 後続行のブロック構造 (list item) を飲み込まない。GitHub は 2 行目を
  // Incomplete task として描画する (renderer 実測: Completed 2 / Incomplete 1)。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n- [x] 済み <!-- note\n- [ ] コメント継続中に見える項目\n-->\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
  assert.equal(result.checked, 2);
});

// CommonMark のインデントは ASCII の space / tab のみ。JS の `trimStart()` / `trim()` は
// NBSP や全角空白まで落とすため、GitHub 上では段落テキストの行が heading / task item に
// 化けて gate の判定を狂わせる (Codex adversarial-review round 3 [high] + 自前 sweep)。
const NBSP = ' ';
const IDEOGRAPHIC_SPACE = '　';

for (const tag of ['pre', 'script', 'textarea']) {
  test(`#967 false-red: <${tag}> ブロック (CommonMark type 1) 内の行は数えない`, () => {
    // type 1 HTML block は**閉じタグまで**続き空行では終わらない。ログ貼り付けで
    // `<pre>` を使うと中の checkbox 記法を数えてしまう誤爆があった (renderer 実測: 0 個)。
    const body = `#### ${ST_TITLE}\n\n- [x] done\n\n<${tag}>\n- [ ] ${tag} 内\n</${tag}>\n`;
    const result = countAcceptanceCriteriaCheckboxes(body);
    assert.equal(result.unchecked, 0);
  });
}

test('#967: type 1 の終了条件は `</tag>` の完全一致 (`</pre >` では閉じない)', () => {
  // CommonMark §4.6 type 1 の終了条件は `</pre>` / `</script>` / `</style>` / `</textarea>` の
  // **文字列一致**で、空白を挟んだ `</pre >` では閉じない (renderer 実測: Incomplete task 0 個。
  // Codex は「閉じる」と予測したが GitHub は閉じなかった)。
  const body = `#### ${ST_TITLE}\n\n<pre>\nlog\n</pre >\n\n- [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967 false-red: `</pres>` のような near-miss で type 1 を閉じない', () => {
  // 閉じタグ判定を緩めると (regex の `\\s` エスケープ落ちで `s*` になっていた) `</pres>` が
  // 終了扱いになり、GitHub では code 内のままの checkbox を数える誤爆になる
  // (renderer 実測: Incomplete task 0 個)。
  const body = `#### ${ST_TITLE}\n\n<pre>\nlog\n</pres>\n\n- [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967: type 1 の閉じタグは大文字でも閉じる', () => {
  const body = `#### ${ST_TITLE}\n\n<pre>\nlog\n</PRE>\n\n- [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967: type 1 ブロックが閉じた後の checkbox は数える (対照)', () => {
  const body = `#### ${ST_TITLE}\n\n<pre>\nlog\n</pre>\n\n- [ ] pre の後の項目\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967 regression: 4 space 入れ子 list の 2 件目以降の兄弟も数える', () => {
  // PR #970 の list 文脈判定 (`indent >= lastListIndent + 2`) は、入れ子項目が
  // lastListIndent を 4 に上げた直後の**同じインデントの兄弟**を弾いてしまい、
  // GitHub 上に見える未消化項目を落としていた (pre-#970 は正しく数えていた regression)。
  // renderer 実測: Incomplete task 1 個。
  const body = '## 受け入れ条件\n\n- [x] A\n    - [x] B1\n    - [ ] B2\n';
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967 regression: 閉じ忘れ fence が list container を抜けたら閉じる', () => {
  // list 配下 (indent 4) で開いた fence を閉じ忘れると、fence が EOF まで残って
  // 後続の対象節ごと読み飛ばし、`hasAnySection=false` で gate が丸ごと skip されていた。
  // GitHub は list container の終端 (列 0 の heading) で code block を閉じるため、
  // 受け入れ条件と Self-Test Report の未消化項目は普通に描画される (renderer 実測: 2 個)。
  const body =
    '## 修正内容\n\n- 変更点:\n\n    ```diff\n    -old\n    +new\n\n## 受け入れ条件\n\n- [ ] 条件 1\n\n' +
    '## PR チェックリスト\n\n#### Self-Test Report (machine-verified)\n\n- [ ] pytest\n';
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.hasAnySection, true);
  assert.equal(result.unchecked, 2);
});

test('#967 近似境界: list item の content indent を超える深い入れ子は数える (false-red、既知)', () => {
  // GitHub は list item 内の 6 space (content indent + 4) を indented code block として描画する
  // (renderer 実測: Incomplete task 0 個) が、checker は list 文脈と見て数える。
  // 誤りの向きが false-red なので許容し、docs/l2-workflow.md §「この gate が見ていない集合」
  // に記載済み。**これは未知の穴ではなく宣言済みの近似**であることを固定する。
  const body = `#### ${ST_TITLE}\n\n- 親\n\n      - [ ] 6 space インデント\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967: top level の 0-3 space インデント fence は列 0 行で閉じない (GitHub と同じ)', () => {
  // list の外で開いた fence は CommonMark の「0-3 space インデント fence」であり、
  // 中の列 0 行も code 内容 (renderer 実測: Incomplete task 0 個)。container 終端で
  // 閉じる規則は **list 内で開いた fence にのみ** 適用しないと誤爆する。
  const body = `#### ${ST_TITLE}\n\n- [x] done\n\n段落\n\n  \`\`\`text\n- [ ] 列 0 の行\n  \`\`\`\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967: list 配下 fence 内の列 0 行は fence を抜ける (GitHub と同じ)', () => {
  // CommonMark では列 0 の行で list item が終わり code block も閉じるため、その行は
  // 新しい task item として描画される (renderer 実測: Incomplete task 1 個)。
  const body =
    '## 受け入れ条件\n\n- [x] 条件 1\n  ```diff\n- [ ] 列 0 の行\n  ```\n\n## PR チェックリスト\n\n- [x] 関係ない box\n';
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967: 列 0 で開いた fence は閉じ忘れても最後まで code (GitHub と同じ)', () => {
  // 逆方向の対照。top level の未閉鎖 fence は文書末まで code なので、以降の項目は
  // 数えない (GitHub もそう描画する)。indent scoping が過剰に働かないことを固定する。
  const body = '## 受け入れ条件\n\n- [x] 条件 1\n\n```diff\n- [ ] code のまま\n';
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967 false-red: checkbox の直後に空白が無い行は task item でない', () => {
  // GFM の task list item は `[ ]` の後に空白を要求する。`- [ ]項目` は通常の list item
  // として描画される (renderer 実測: Incomplete task 0 個)。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n- [ ]項目 (box の後に空白なし)\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967 false-red: HTML ブロック内の行は markdown として解釈されない', () => {
  // `<div>` / `<details>` 等の HTML ブロックは空行まで続き、中身は markdown として
  // 解釈されない (renderer 実測: Incomplete task 0 個)。`<details>` を使う PR 本文で
  // 現実に起こる誤爆。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n<div>\n- [ ] div 内\n</div>\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967: HTML ブロックは空行で終わるので、その後の checkbox は数える', () => {
  // `<details>` の後に空行を入れた形は markdown として解釈され、checkbox が描画される。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n<details>\n\n- [ ] details 内 (空行あり)\n\n</details>\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967 false-green: NBSP 始まりの行は heading でないので節を打ち切らない', () => {
  // renderer 実測: NBSP 行は段落。直近の heading は Self-Test の h4 なので節は継続し、
  // 未消化 1 件が節内に見える。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n${NBSP}#### 関連ドキュメント\n\n- [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967 false-green: 全角空白始まりの行も heading でない', () => {
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n${IDEOGRAPHIC_SPACE}#### 関連ドキュメント\n\n- [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967 false-red: NBSP 始まりの行は task item でない', () => {
  // renderer 実測: Incomplete task 0 個 (段落テキストとして描画される)。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n${NBSP}- [ ] NBSP インデント項目\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967: NBSP 始まりの required heading は節を開始しない', () => {
  // renderer 実測: heading にならないため Self-Test 節が存在せず、後続項目は gate 対象外。
  const body = `## 受け入れ条件\n\n- [x] 条件 1\n\n## PR チェックリスト\n\n${NBSP}#### ${ST_TITLE}\n\n- [ ] pytest\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967 false-green: blockquote 内で開いた fence は引用の外まで続かない', () => {
  // 引用が終われば中の fenced block も終わる。GitHub は引用の外の `- [ ]` を
  // Incomplete task として描画する (renderer 実測: Incomplete 1)。
  // blockquote prefix を一律に剥がすだけだと fence が引用境界を越えて残り、
  // 可視の未消化項目を読み飛ばす false-green になる。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n> \`\`\`markdown\n- [ ] 引用の外\n\`\`\`\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967: fence の外側で開いた fence 内の引用行は code のまま (逆方向の対照)', () => {
  // 逆向き: top level で開いた fence の中に `>` 行があっても、それは code 内容。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n\`\`\`markdown\n> - [ ] code 内の引用\n\`\`\`\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967: hash のみの兄弟見出しは節を閉じる', () => {
  // `####` 単独も CommonMark では heading (GitHub 実測: 空の <h4>)。同レベルなので
  // Self-Test 節を閉じ、後続の未消化項目は gate 対象外になる。
  const body = `${TPL_PREFIX}#### ${ST_TITLE}\n\n####\n\n- [ ] 節の外の項目\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
});

test('#967 false-green: HTML コメント内の孤立 fence が節を消さない', () => {
  // 2 段 replace (fence 除去 → コメント除去) では、コメント内の ``` が後続の実 code block と
  // ペアリングして間の節を丸ごと削除していた (lexer desync)。
  const body = `${TPL_PREFIX}<!--\n\`\`\`\n-->\n\n#### ${ST_TITLE}\n\n- [ ] pytest\n\n\`\`\`text\nsample\n\`\`\`\n`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#967: 閉じ ATX heading の受け入れ条件節も認識する', () => {
  // GitHub は `## 受け入れ条件 ##` の trailing hashes を落として heading text にする。
  const result = countAcceptanceCriteriaCheckboxes('## 受け入れ条件 ##\n\n- [ ] 条件\n');
  assert.equal(result.unchecked, 1);
  assert.equal(result.hasAnySection, true);
});

test('counts unchecked items only inside ## 受け入れ条件 section', () => {
  const body = `
## 概要

(略)

## 受け入れ条件

- [ ] 項目 1
- [x] 項目 2

## Test plan

- [ ] レビューで実機検証
- [ ] 確認 2
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
  assert.equal(result.checked, 1);
  assert.equal(result.hasAnySection, true);
});

test('PR #621 structure passes (Test plan with - [ ] does not fail)', () => {
  const body = `
## 受け入れ条件

- [x] 受け入れ条件 1
- [x] 受け入れ条件 2

## Test plan

- [ ] レビュー時に実機検証
- [ ] レビューで GUI 起動確認
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 2);
});

// --- #936: Self-Test Report を CI 強制対象に含める ---------------------------

test('#936: Self-Test Report 節の - [ ] はカウントされる (旧 pin test の反転)', () => {
  // 反転前 (#622 当時の pin): 「Self-Test Report に `- [ ]` があっても fail しない」
  // 反転後 (#936): Self-Test Report は machine-verified 限定の節なので `- [ ]` は CI red にする。
  // なお h2 `## Self-Test Report` は配下の h3 小見出しを本文として吸収するため、
  // machine-unverifiable な項目は checkbox ではなく plain bullet `-` で書く (テンプレート規約)。
  const body = `
## 受け入れ条件

- [x] 受け入れ条件 1

## Self-Test Report (本 PR 提出前にローカルで実行済)

- [x] ruff check
- [ ] pyright
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
  assert.equal(result.checked, 2);
  assert.equal(result.hasAnySection, true);
});

test('#936: 括弧書き suffix 付き h4 heading が prefix match で拾われる', () => {
  // 実物の heading は `#### Self-Test Report (machine-verified — 全件 [x] で validate-checklist 通過)`。
  // 受け入れ条件側の完全一致 regex ではこの形を拾えないため prefix match が要る。
  const body = templateShapedBody(
    ['- [x] `ruff check .`', '- [ ] `pytest` (python-core 変更時、slow 除外)'].join('\n')
  );
  const result = countAcceptanceCriteriaCheckboxes(body);
  // 受け入れ条件 1 件 [x] + Self-Test 1 件 [x] = 2 checked、Self-Test の未消化 1 件のみ unchecked
  assert.equal(result.unchecked, 1);
  assert.equal(result.checked, 2);
});

test('#936 D9: Iron Law 1/3/4 群と関連ドキュメント群の - [ ] はカウントされない', () => {
  // blast radius を回帰から守る pin。Self-Test Report を全件 [x] にすれば、
  // Iron Law 1 (2) / Iron Law 3 (2) / Iron Law 4 (1) / 関連ドキュメント (2) に
  // `- [ ]` が残っていても green でなければならない。
  const body = templateShapedBody(['- [x] `ruff check .`', '- [x] `pytest`'].join('\n'));
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 3); // 受け入れ条件 1 + Self-Test 2
});

test('#936 D9: Self-Test Report 節は次の兄弟 h4 で終わる (関連ドキュメントを飲み込まない)', () => {
  // `#### Self-Test Report` の直後に `#### 関連ドキュメント` が来る構造で、
  // 後者の `- [ ]` が Self-Test 節に混入しないことを固定する。
  const body = templateShapedBody('- [x] `ruff check .`');
  const withExtraUnchecked = body.replace(
    '- [ ] 関連ドキュメント更新',
    '- [ ] 関連ドキュメント更新 (増設分)'
  );
  const result = countAcceptanceCriteriaCheckboxes(withExtraUnchecked);
  assert.equal(result.unchecked, 0);
});

test('#936: h2 Self-Test Report + h3 machine-verified 小見出し配下もカウントされる', () => {
  // 実在 PR (#909 / #924 / #927 等) の形。h2 節が配下の h3 を吸収しないと gate が無発火になる。
  const body = `
## Self-Test Report

### machine-verified

- [x] \`ruff check .\`
- [ ] \`pytest\`

### machine-unverifiable

- doc の記述が実装と一致しているかは reviewer が逐条確認した
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
  assert.equal(result.checked, 1);
  assert.equal(result.hasAnySection, true);
});

test('#936: 受け入れ条件 節は配下の h3 小見出しを吸収する (既存 gate を縮小しない)', () => {
  // 実在 PR #956 の形。`## 受け入れ条件` の中に `###` 小見出しを置く本文は実際に使われており、
  // heading level を見ずに h2-h4 で素朴に split すると、この 13 box 相当が丸ごと gate 対象外になる。
  const body = `
## 受け入れ条件

- [x] 前段の条件

### 実装計画 PR-A2 の受け入れゲート

- [x] ゲート 1
- [ ] ゲート 2

## PR チェックリスト (Iron Law 遵守確認)

### Iron Law 1: 受け入れ条件検証

- [ ] 逐条検証した
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1); // 小見出し配下の未消化が見える
  assert.equal(result.checked, 2);
});

test('#936: Self-Test Report だけの本文でも gate が有効 (skip しない)', () => {
  // `## 受け入れ条件` が無い本文 (実在 PR #909 等) は従来 hasAnySection=false で全 skip だった。
  const body = `
## Summary

- 変更概要

## Self-Test Report

- [ ] \`pytest\`
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.hasAnySection, true);
  assert.equal(result.unchecked, 1);
});

test('#936 D9: 実テンプレートは 17 box 全件が gate 対象 (儀式用非対象 box ゼロ)', () => {
  // 実物の `.github/pull_request_template.md` を通した end-to-end の固定。
  // 内訳: 受け入れ条件 2 + Self-Test Report 15 = 17 (すべて required)
  // Stage 1-1 で CI が数えない儀式用 checkbox 11 個を撤去し、`check_scope.py` 行を Self-Test Report に追加して全 box を gate 対象に揃えた。
  // Stage 1-3 で `check_screenshot_freshness.py` 行を追加した (+1)。
  // #1138 で「CLI オプションの追加・変更・削除時」行を追加した (+1)。
  const template = fs.readFileSync(TEMPLATE_PATH, 'utf8');
  const totalUnchecked = (template.match(/- \[ \]/g) || []).length;
  const result = countAcceptanceCriteriaCheckboxes(template);
  assert.equal(totalUnchecked, 17, 'テンプレート全体の - [ ] 総数');
  assert.equal(result.unchecked, 17, 'gate 対象となる - [ ] の数 (受け入れ条件 2 + Self-Test 15)');
});

test('Stage 1-1 Fast-Track: 実質追加 150 行未満の小規模コード修正および 50 行未満 doc 修正が validate-checklist と元 issue 抽出を通過する', () => {
  const fastTrackBody = [
    '## 概要 (Fast-Track)',
    '- 期待値・現状: ドライブ直下のパス区切り欠落を解消する',
    '- 修正内容: splitPath でルート区切り文字を保持',
    '- Refs #1194',
    '- 計画・波及収束: 軽量変更メモ / 波及 0 件 (未処理 0 件)',
    '- 収束ゲート: 再現条件=テスト追加 / 副作用=なし / docs 同期=非該当 / ID トリアージ=0 件',
    '- CHANGELOG entry: `## [Unreleased]` 追記済み',
    '- 実機検証: 該当なし',
    '',
    '#### Self-Test Report (machine-verified)',
    '- [x] `cd gui && npm test`',
  ].join('\n');
  // 製品コード追加 120 行 + テスト追加 200 行 + 削除 300 行 → 実質追加 120 行 (< 150) で pass
  const r = runCheckerProcess(fastTrackBody, undefined, [
    { filename: 'gui/src/utils/path.ts', status: 'modified', additions: 120, deletions: 300, changes: 420 },
    { filename: 'gui/src/utils/path.test.ts', status: 'modified', additions: 200, deletions: 0, changes: 200 },
  ]);
  assert.equal(r.status, 0, `stdout:\n${r.stdout}`);
  // 50 行未満の軽微 doc 修正 (49 行) も俯瞰レビュー免除で Fast-Track を通過する
  const docMinor = runCheckerProcess(fastTrackBody, undefined, [
    { filename: 'docs/cli-spec.md', status: 'modified', additions: 30, deletions: 19, changes: 49 },
  ]);
  assert.equal(docMinor.status, 0, `stdout:\n${docMinor.stdout}`);
  // #1235 の行頭 Refs 抽出規則で行頭箇条書き `- Refs #1194` が抽出可能であること
  assert.match(fastTrackBody, /^ {0,3}(?:[-*+][ \t]+)?Refs?\b.*#1194/m);
  assert.match(fastTrackBody, /CHANGELOG entry:/);
});

test('Stage 1-1 Fast-Track & Phase-split CI gates: 実質追加 150 行以上の Fast-Track と無承認の 1,000 行超 PR を fail-closed で拒否する', () => {
  const fastTrackBody = [
    '## 概要 (Fast-Track)',
    '- 期待値・現状: 機能追加',
    '- Refs #1194',
    '',
    '#### Self-Test Report (machine-verified)',
    '- [x] `pytest`',
  ].join('\n');
  // 実質追加 150 行ちょうどは Fast-Track 不可 (< 150 のみ可)
  const overFastTrack = runCheckerProcess(fastTrackBody, undefined, [
    { filename: 'allaganeye/cli.py', status: 'modified', additions: 150, deletions: 0, changes: 150 },
  ]);
  assert.equal(overFastTrack.status, 1);
  assert.match(overFastTrack.stdout, /Fast-Track.*150/);

  // Phase 分割基準超過 (実質追加 1,005 行): `--allow-large` 記録なしは red、承認理由付きは green
  const oversizedFiles = [
    { filename: 'allaganeye/cli.py', status: 'modified', additions: 1005, deletions: 10, changes: 1015 },
  ];
  const noScopeRow = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `pytest`\n',
    undefined,
    oversizedFiles
  );
  assert.equal(noScopeRow.status, 1);
  assert.match(noScopeRow.stdout, /Phase 分割基準/);

  const noAllowLarge = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `python3 scripts/check_scope.py --base origin/develop-0.4.0`\n',
    undefined,
    oversizedFiles
  );
  assert.equal(noAllowLarge.status, 1);
  assert.match(noAllowLarge.stdout, /--allow-large/);

  const placeholderLeft = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `python3 scripts/check_scope.py --base origin/<base>`\n',
    undefined,
    [{ filename: 'allaganeye/cli.py', status: 'modified', additions: 10, deletions: 0, changes: 10 }]
  );
  assert.equal(placeholderLeft.status, 1);
  assert.match(placeholderLeft.stdout, /placeholder/);

  const withAllowLarge = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `python3 scripts/check_scope.py --base origin/develop-0.4.0 --allow-large` (理由: ユーザー承認済み一括移行)\n',
    undefined,
    oversizedFiles
  );
  assert.equal(withAllowLarge.status, 0, `stdout:\n${withAllowLarge.stdout}`);

  // テスト・台帳・superpowers・削除行で 3,000 行あっても実質追加 80 行なら `--allow-large` 不要で green
  const excludedHeavyFiles = [
    { filename: 'allaganeye/legacy.py', status: 'removed', additions: 0, deletions: 1500, changes: 1500 },
    { filename: 'allaganeye/cli.py', status: 'modified', additions: 80, deletions: 20, changes: 100 },
    { filename: 'tests/test_cli.py', status: 'modified', additions: 900, deletions: 0, changes: 900 },
    { filename: 'gui/mutation-baseline.json', status: 'modified', additions: 800, deletions: 800, changes: 1600 },
    { filename: 'gui/src/types/tauri-bindings.generated.ts', status: 'added', additions: 900, deletions: 0, changes: 900 },
    { filename: 'crates/allaganeye-cli/tests/cli_smoke.rs', status: 'added', additions: 500, deletions: 0, changes: 500 },
    { filename: 'Cargo.lock', status: 'modified', additions: 500, deletions: 0, changes: 500 },
    { filename: 'docs/superpowers/plans/p.md', status: 'added', additions: 400, deletions: 0, changes: 400 },
  ];
  const excludedGreen = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `python3 scripts/check_scope.py --base origin/develop-0.4.0`\n- [x] 俯瞰レビュー (#945): 実施 (手段/モデル: subagent / finding 0 件 / 消化 0 件 / 残 0 件)\n',
    undefined,
    excludedHeavyFiles
  );
  assert.equal(excludedGreen.status, 0, `stdout:\n${excludedGreen.stdout}`);

  // F1: 実テンプレート全文（冒頭 HTML コメント内の `## 概要 (Fast-Track)` と fenced code block を保持）で 200 行の Standard PR が誤って Fast-Track 扱いされず pass する
  const filledRealTemplate =
    fs
      .readFileSync(TEMPLATE_PATH, 'utf8')
      .replace(/origin\/<base>/g, 'origin/develop-0.4.0')
      .replace(
        /- \[ \] 俯瞰レビュー \(#945\):.*/,
        '- [x] 俯瞰レビュー (#945): 非実施 (理由: 起動条件に非該当)'
      )
      .replace(/- \[ \]/g, '- [x]') +
    '\n```markdown\n## 概要 (Fast-Track)\n```\n';
  const standard200 = runCheckerProcess(filledRealTemplate, undefined, [
    { filename: 'allaganeye/cli.py', status: 'modified', additions: 200, deletions: 10, changes: 210 },
  ]);
  assert.equal(standard200.status, 0, `stdout:\n${standard200.stdout}`);

  // F1: docs/superpowers/specs/ 新規追加 PR (effectiveAddedLines=0 だが俯瞰レビュー起動条件 (b) に該当) は俯瞰レビュー実施行があっても Fast-Track 見出しでは reject される
  const specFastTrack = runCheckerProcess(
    [
      '## 概要 (Fast-Track)',
      '- Refs #1194',
      '',
      '#### Self-Test Report (machine-verified)',
      '- [x] 俯瞰レビュー (#945): 実施 (手段/モデル: subagent / finding 0 件 / 消化 0 件 / 残 0 件)',
    ].join('\n'),
    undefined,
    [{ filename: 'docs/superpowers/specs/2026-12-18-x.md', status: 'added', additions: 80, deletions: 0, changes: 80 }]
  );
  assert.equal(specFastTrack.status, 1);
  assert.match(specFastTrack.stdout, /俯瞰レビュー起動条件/);

  // F2: `--allow-large` 理由なしバイパス 3 パターンはすべて red、一方 `origin/develop-0.4.0...HEAD` の 3 ドット記法は green
  for (const bypassRow of [
    '- [x] `python3 scripts/check_scope.py --allow-large --base origin/develop-0.4.0`',
    '- [x] `python3 scripts/check_scope.py --base origin/develop-0.4.0 --allow-large` (Pre-flight Step 2)',
    '- [x] `python3 scripts/check_scope.py --base origin/develop-0.4.0` (大規模変更は `--allow-large` を併記)',
  ]) {
    const bypassRes = runCheckerProcess(
      `#### Self-Test Report (machine-verified)\n\n${bypassRow}\n`,
      undefined,
      oversizedFiles
    );
    assert.equal(bypassRes.status, 1, `bypass row unexpectedly passed: ${bypassRow}`);
  }
  const threeDotGreen = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `python3 scripts/check_scope.py --base origin/develop-0.4.0` (`origin/develop-0.4.0...HEAD`)\n',
    undefined,
    [{ filename: 'allaganeye/cli.py', status: 'modified', additions: 20, deletions: 0, changes: 20 }]
  );
  assert.equal(threeDotGreen.status, 0, `stdout:\n${threeDotGreen.stdout}`);

  // check-scope.mjs (正規) でも placeholder 拒否・--allow-large 必須・理由付き pass が動作する
  const mjsPlaceholder = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `node scripts/check-scope.mjs --base origin/<base>`\n',
    undefined,
    [{ filename: 'crates/allaganeye-cli/src/main.rs', status: 'modified', additions: 10, deletions: 0, changes: 10 }]
  );
  assert.equal(mjsPlaceholder.status, 1);
  assert.match(mjsPlaceholder.stdout, /placeholder/);

  const mjsNoAllowLarge = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `node scripts/check-scope.mjs --base origin/develop-0.5.0`\n',
    undefined,
    oversizedFiles
  );
  assert.equal(mjsNoAllowLarge.status, 1);
  assert.match(mjsNoAllowLarge.stdout, /--allow-large/);

  const mjsWithAllowLarge = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `node scripts/check-scope.mjs --base origin/develop-0.5.0 --allow-large` (理由: ユーザー承認済み一括移行)\n',
    undefined,
    oversizedFiles
  );
  assert.equal(mjsWithAllowLarge.status, 0, `stdout:\n${mjsWithAllowLarge.stdout}`);

  const duplicateMixed = runCheckerProcess(
    '#### Self-Test Report (machine-verified)\n\n- [x] `node scripts/check-scope.mjs --base origin/develop-0.5.0`\n- [x] `python3 scripts/check_scope.py --base origin/develop-0.5.0`\n',
    undefined,
    [{ filename: 'crates/allaganeye-cli/src/main.rs', status: 'modified', additions: 10, deletions: 0, changes: 10 }]
  );
  assert.equal(duplicateMixed.status, 1);
  assert.match(duplicateMixed.stdout, /1 本にしてください/);
});

test('#936: `*` / `+` / 番号付き list marker の checkbox も数える (false-green 修正)', () => {
  // Codex adversarial-review round 2 [medium]。GFM の task list は `-` 以外の marker でも
  // checkbox としてレンダリングされるため、`- ` 固定だと可視の未消化を見逃す。
  const body = `
## Self-Test Report

* [ ] pytest
+ [x] ruff
1. [ ] pyright
2) [x] markdownlint
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 2);
  assert.equal(result.checked, 2);
});

test('#936: 行頭でない `- [ ]` (文中・コードスパン) は数えない (false-red 修正)', () => {
  // GitHub は行中の `- [ ]` を checkbox としてレンダリングしない。
  // checker 自身を説明する本文 (当 PR の本文がまさにそれ) が誤って red になるのを防ぐ。
  const body = `
## 受け入れ条件

- [x] Self-Test Report に \`- [ ]\` を 1 件残すと非ゼロ exit する — 対応 test: 発火実証
- [x] 文中に - [ ] と書いても checkbox にはならない
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 2);
});

test('#936: 同じ本文を繰り返し渡しても結果が変わらない (module 級 /g regex の lastIndex 汚染なし)', () => {
  const body = '## 受け入れ条件\n\n- [ ] a\n- [x] b\n';
  const first = countAcceptanceCriteriaCheckboxes(body);
  for (let i = 0; i < 3; i++) {
    assert.deepEqual(countAcceptanceCriteriaCheckboxes(body), first);
  }
  assert.equal(first.unchecked, 1);
});

test('#936: 多段 blockquote 内の checkbox も数える', () => {
  const result = countAcceptanceCriteriaCheckboxes('## 受け入れ条件\n\n> > - [ ] nested quote\n');
  assert.equal(result.unchecked, 1);
});

test('#936: インデントされた入れ子の checkbox も数える', () => {
  const body = `
## 受け入れ条件

- [x] 親項目
  - [ ] 入れ子の未消化
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
  assert.equal(result.checked, 1);
});

test('#936: HTML コメント内の heading は section を打ち切らない (false-green 修正)', () => {
  // Codex adversarial-review round 1 [high]。GitHub 上でレンダリングされないコメント行が
  // heading とみなされ、その後ろの**可視の** `- [ ]` が数えられない false-green があった。
  // テンプレート抜粋をコメントで貼る本文で実際に起こる。
  const body = '## Self-Test Report\n<!--\n## hidden template heading\n-->\n- [ ] pytest\n';
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#936: 受け入れ条件 節でも同じ false-green が塞がれている (base からの既存穴)', () => {
  // 同じ入力を base 実装に通すと unchecked=0 になる (実測済み)。gate 拡大にあわせて既存穴も塞ぐ。
  const body = '## 受け入れ条件\n<!--\n## hidden\n-->\n- [ ] item\n';
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('#936: HTML コメント内の - [ ] はカウントされない (不可視の項目は gate 対象外)', () => {
  const body = `
## 受け入れ条件

<!-- 記入例: - [ ] (条件 1 を逐条記入) -->

- [x] 実際の条件
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 1);
});

test('#936: CRLF 改行の本文でも heading / checkbox を認識する', () => {
  // GitHub の `pull_request.body` は CRLF で届く。行ベースの section 抽出が \r で崩れないことを固定。
  const body = templateShapedBody('- [ ] `pytest`').replace(/\n/g, '\r\n');
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
  assert.equal(result.checked, 1);
  assert.equal(result.hasAnySection, true);
});

// --- #967 修正方針 6: fail-closed (節と項目の存在を強制する) ----------------------
//
// heading 形式を認識できなかったとき、これまでは `hasAnySection=false` → skip → **green** だった。
// つまり絵文字前置 / bold 疑似見出し / 全角空白区切り / setext / 節の削除・改名 はすべて
// 「gate が黙って無効化される」false-green になっていた。認識漏れを **red 側に倒す** ことで
// このクラス全体を一括で閉じる (Idios 裁定)。
//
// 必須化の範囲は実測で決めた (実在 merged PR 本文 + テンプレート 29 本):
//   - Self-Test Report 節: 29/29 に存在 → **必須化しても blast radius ゼロ**
//   - 節内の checkbox: 最小 2 件 (0 件の本文は無い) → **1 件以上を必須化してもゼロ**
//   - `## 受け入れ条件` 節: **22/31 に存在しない** (`## 受け入れ条件 (issue #611) 最終判定` のような
//     suffix 形が多く、完全一致 regex では拾えない #936 Q5 (A) 凍結仕様) → **必須にしない**
//   - bot 作成 PR: 実在 1 件 (#831 dependabot) は heading 0 / checkbox 0 / `user.type=Bot`
//     → bot は除外する

test('#967 fail-closed: Self-Test Report 節が無い本文は非ゼロ exit', () => {
  const body = '## 概要\n\n変更の説明。\n\n## 受け入れ条件\n\n- [x] 条件 1\n';
  const { status, stdout } = runCheckerProcess(body);
  assert.equal(status, 1, `exit code が 1 でない (stdout: ${stdout})`);
  assert.match(stdout, /::error::/);
});

test('#967 fail-closed: 節はあるが checkbox が 1 件も無い本文は非ゼロ exit', () => {
  // 項目を plain bullet に落として証跡ゼロで通す bypass を塞ぐ
  const body = `#### ${ST_TITLE}\n\n- ruff check\n- pytest\n`;
  const { status, stdout } = runCheckerProcess(body);
  assert.equal(status, 1, `exit code が 1 でない (stdout: ${stdout})`);
});

test('#967 fail-closed: heading 認識漏れは red になる (絵文字前置)', () => {
  // GitHub は `#### ✅ Self-Test Report` を h4 として描画するが、prefix 一致に落ちる。
  // fail-closed なので「節が無い」と判定して red になり、作者が heading を直せる。
  const body = `## 受け入れ条件\n\n- [x] 条件 1\n\n#### ✅ ${ST_TITLE}\n\n- [ ] pytest\n`;
  const { status } = runCheckerProcess(body);
  assert.equal(status, 1);
});

for (const [label, heading] of [
  ['bold 疑似見出し', `**${ST_TITLE}**`],
  ['全角空白区切り', `####　${ST_TITLE}`],
  ['setext 形', `${ST_TITLE}\n---`],
]) {
  test(`#967 fail-closed: heading 認識漏れは red になる (${label})`, () => {
    const body = `## 受け入れ条件\n\n- [x] 条件 1\n\n${heading}\n\n- [x] pytest\n`;
    const { status } = runCheckerProcess(body);
    assert.equal(status, 1);
  });
}

test('#967 fail-closed: 節を削除しても red になる', () => {
  const body = '## 受け入れ条件\n\n- [x] 条件 1\n\n## 備考\n\n特になし。\n';
  const { status } = runCheckerProcess(body);
  assert.equal(status, 1);
});

test('#967 fail-closed: 受け入れ条件節が無くても Self-Test があれば pass', () => {
  // 実在 merged PR の 22/31 がこの形 (`## 受け入れ条件` の完全一致 heading を持たない)。
  // 受け入れ条件節を必須にすると大量に red になるため必須にしない。
  const body = `## Summary\n\n- 変更概要\n\n#### ${ST_TITLE}\n\n- [x] pytest\n- [x] ruff\n`;
  const { status, stdout } = runCheckerProcess(body);
  assert.equal(status, 0, `exit code が 0 でない (stdout: ${stdout})`);
});

test('#967 fail-closed: bot 作成の PR は節の存在を要求しない', () => {
  // 実在 #831 (dependabot) は heading 0 / checkbox 0。bot に template 遵守は求められない。
  const body = 'Bumps vite from 8.0.9 to 8.0.16.\n\nRelease notes ...\n';
  const asHuman = runCheckerProcess(body);
  const asBot = runCheckerProcess(body, 'Bot');
  assert.equal(asHuman.status, 1, '人間の PR なら red');
  assert.equal(asBot.status, 0, `bot の PR なら pass (stdout: ${asBot.stdout})`);
});

test('#967 fail-closed: bot でも未消化 checkbox があれば red', () => {
  // bot 例外は「節の存在要求」だけを免除する。実際に未消化があるなら落とす。
  const body = `#### ${ST_TITLE}\n\n- [ ] pytest\n`;
  const { status } = runCheckerProcess(body, 'Bot');
  assert.equal(status, 1);
});

test('#967 fail-closed: 実テンプレートを全件 [x] にした本文は pass (対照)', () => {
  const body = templateShapedBody(['- [x] `ruff check .`', '- [x] `pytest`'].join('\n'));
  const { status, stdout } = runCheckerProcess(body);
  assert.equal(status, 0, `exit code が 0 でない (stdout: ${stdout})`);
});

// --- Codex adversarial-review [high] / [medium] の消化 -------------------------

test('#967 fail-closed: bot でも節が認識できて checkbox 0 件なら red', () => {
  // bot 例外は「節の存在要求」だけを免除する。節が認識できているのに項目ゼロなら落とす
  // (Codex [high]: 2 条件を 1 つの分岐にまとめていたため bot が両方すり抜けていた)。
  const body = `#### ${ST_TITLE}\n\n- pytest not run\n`;
  const { status } = runCheckerProcess(body, 'Bot');
  assert.equal(status, 1);
});

test('#967: 対象節の入れ子 (AC 配下の Self-Test) を own kind として認識する', () => {
  // GitHub は両方 heading として描画する。入れ子を親の節に吸収すると selfTestFound が立たず
  // 「節が無い」と誤判定して false-red になる (Codex [medium])。
  const body = '## Acceptance criteria\n\n- [x] criterion\n\n### Self-Test Report\n\n- [x] pytest\n';
  const { status, stdout } = runCheckerProcess(body);
  assert.equal(status, 0, `exit code が 0 でない (stdout: ${stdout})`);
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.hasSelfTestSection, true);
  assert.equal(result.selfTestItems, 1);
  assert.equal(result.checked, 2);
});

test('#967: 入れ子の対象節が閉じたら外側の節が復帰する (数え落ちしない)', () => {
  // 入れ子節を own kind にするだけでは、閉じた後に外側の節へ戻れず後続項目を数え落とす。
  // section stack で外側へ復帰することを固定する。
  const body =
    '## 受け入れ条件\n\n- [x] a\n\n### Self-Test Report\n\n- [x] b\n\n### その他の条件\n\n- [ ] c\n';
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1, '外側の受け入れ条件節に戻って c を数える');
  assert.equal(result.checked, 2);
  assert.equal(result.selfTestItems, 1, 'b だけが Self-Test 節の項目');
});

test('#967 fail-closed: ST 配下に対象節が入れ子でも「項目ゼロ」にならない', () => {
  // `## Self-Test Report` の中に `### Acceptance criteria` を入れ子にすると、stack の先頭が
  // AC になるため「Self-Test 節の項目」を先頭フレームだけで数えると 0 になり、全部 [x] なのに
  // fail-closed で red になる false-red (Codex adversarial-review round 2 [medium])。
  // renderer 実測: Completed 1 / Incomplete 0 = 直すべきものは何も無い本文。
  const body = '## Self-Test Report\n\n### Acceptance criteria\n\n- [x] pytest\n';
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.selfTestItems, 1, 'Self-Test 節の子孫にある項目も Self-Test の項目として数える');
  const { status, stdout } = runCheckerProcess(body);
  assert.equal(status, 0, `exit code が 0 でない (stdout: ${stdout})`);
});

// --- #936: 発火実証 (生の exit code) ----------------------------------------

test('#936 発火実証: Self-Test Report に - [ ] が 1 件残ると非ゼロ exit', () => {
  const body = templateShapedBody(
    ['- [x] `ruff check .`', '- [ ] `pytest` (未実施)'].join('\n')
  );
  const { status, stdout } = runCheckerProcess(body);
  assert.equal(status, 1, `exit code が 1 でない (stdout: ${stdout})`);
  assert.match(stdout, /::error::/);
});

test('#936 発火実証: 全件 [x] なら exit 0 (false-red がないことの対照実験)', () => {
  const body = templateShapedBody(['- [x] `ruff check .`', '- [x] `pytest`'].join('\n'));
  const { status, stdout } = runCheckerProcess(body);
  assert.equal(status, 0, `exit code が 0 でない (stdout: ${stdout})`);
  assert.doesNotMatch(stdout, /::error::/);
});

test('#936 発火実証: 受け入れ条件の未消化は従来どおり非ゼロ exit', () => {
  const { status } = runCheckerProcess('## 受け入れ条件\n\n- [ ] 未消化\n');
  assert.equal(status, 1);
});

// --- 既存挙動の pin ---------------------------------------------------------

test('counts unchecked items inside ## Acceptance criteria (English variant, case-insensitive)', () => {
  const body = `
## Acceptance criteria

- [ ] Item A
- [x] Item B

## Test plan

- [ ] Manual check
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
  assert.equal(result.checked, 1);
});

test('counts unchecked items inside ## ACCEPTANCE CRITERIA (uppercase)', () => {
  const body = `
## ACCEPTANCE CRITERIA

- [ ] Uppercase heading
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('FAILS when unchecked items remain in 受け入れ条件 section', () => {
  const body = `
## 受け入れ条件

- [ ] 未消化項目
- [x] 完了項目
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('hasAnySection is false when no 受け入れ条件 / Acceptance criteria / Self-Test Report section', () => {
  const body = `
## 概要

これは spec 議論用 PR です。

## Test plan

- [ ] レビュー
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.hasAnySection, false);
});

test('blockquote-inner - [ ] inside 受け入れ条件 is currently counted (spec note)', () => {
  // 現状仕様: blockquote 内も grep される (spec docs/superpowers/specs/2026-05-08-lane-iv-b-group-g-design.md §7.1)
  const body = `
## 受け入れ条件

> - [ ] このブロッククォート内の項目はカウントされる
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 1);
});

test('fenced code blocks are excluded from heading detection', () => {
  // PR 本文に skill spec / template 抜粋を貼ると code block 内 heading が誤 match していた問題を修正 (PR #688 P2-1)
  const body = `
## 受け入れ条件

- [x] item 1

\`\`\`markdown
## 受け入れ条件

- [ ] this should NOT be counted (inside code block)
- [ ] another fake item inside code block
\`\`\`
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  // code block 内の `## 受け入れ条件` は section として認識されない
  // また code block 内の `- [ ]` × 2 はカウントされない
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 1);
  assert.equal(result.hasAnySection, true);
});

test('fenced code block 内の #### Self-Test Report も除外される', () => {
  // #936 で対象 heading が増えたため、code block 内の Self-Test Report 抜粋でも誤 match しないことを固定。
  const body = `
## 受け入れ条件

- [x] item 1

\`\`\`markdown
#### Self-Test Report (machine-verified)

- [ ] template 抜粋なのでカウントされない
\`\`\`
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 1);
});

test('suffix-付き heading は skip される (e.g., `## 受け入れ条件 (追加)`)', () => {
  // spec で完全一致 regex を採用 (Q5 (A) 採択)。suffix 付き heading は対象外として凍結。
  const body = `
## 受け入れ条件 (追加)

- [ ] this should NOT be counted (suffix variant excluded)
- [x] also excluded

## 受け入れ条件

- [x] valid item
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  // 完全一致のみ対象、suffix 付きは無視
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 1);
  assert.equal(result.hasAnySection, true);
});

test('`### Iron Law 1: 受け入れ条件検証` は受け入れ条件 heading と誤認されない', () => {
  // 完全一致 regex のため prefix/suffix 付きの Iron Law 見出しは対象外 (D9 の前提)。
  const body = `
### Iron Law 1: 受け入れ条件検証

- [ ] 逐条検証した
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.hasAnySection, false);
  assert.equal(result.unchecked, 0);
});

test('uppercase - [X] is counted as checked (case-insensitive gi flag)', () => {
  // spec で `gi` flag 採用、大文字 `[X]` も checked として認識される挙動を凍結
  const body = `
## 受け入れ条件

- [X] uppercase X
- [x] lowercase x
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 2);
});

test('tilde fence (~~~) is stripped from heading detection', () => {
  // CommonMark §4.5 valid な tilde fence も strip 対象 (PR #688 R2-1)
  const body = `
## 受け入れ条件

- [x] outer item

~~~markdown
## 受け入れ条件

- [ ] tilde fence inside
~~~
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 1);
  assert.equal(result.hasAnySection, true);
});

test('indented backtick fence (0-3 space indent within list) is stripped', () => {
  // list 内 fence (CommonMark §4.5 で 0-3 space indent 許容) も strip 対象 (PR #688 R2-2)
  const body = `
## 受け入れ条件

- [x] outer item

  \`\`\`markdown
  ## 受け入れ条件

  - [ ] indented fence inside
  - [ ] another inside
  \`\`\`
`;
  const result = countAcceptanceCriteriaCheckboxes(body);
  assert.equal(result.unchecked, 0);
  assert.equal(result.checked, 1);
  assert.equal(result.hasAnySection, true);
});

// --- #945: 俯瞰レビュー行の semantic 検査 (Codex adversarial-review round 1-2 / #1236 モデル非依存化) --------
//
// checkbox の消化だけを見る gate は「レビューを実行せずに緑」を防げない。
// 走査は **Self-Test Report 節の task 行だけ**に限定する — 本文全体を見る実装では、
// 行の削除・節外の decoy 行・分割で無効化できた (round 2 [high])。

const {
  validateOverviewReviewRow,
  launchConditionApplies,
  countAcceptanceCriteriaCheckboxes: countCB,
} = require('./check-pr-checklist.js');

const ROW_UNRUN = '- [x] 俯瞰レビュー (#945): 非実施 (理由: 起動条件に非該当)';
const ROW_RUN = '- [x] 俯瞰レビュー (#945): 実施 (finding 2 件 / 消化 2 件 / 残 0 件)';
const ROW_RUN_WITH_METHOD =
  '- [x] 俯瞰レビュー (#945): 実施 (手段/モデル: 独立セッション / Gemini 4 Neon / finding 2 件 / 消化 2 件 / 残 0 件)';
const DOC_ONLY_FILES = [{ filename: 'docs/a.md', status: 'modified', additions: 40, deletions: 15, changes: 55 }];
const DOC_MINOR_ONLY_FILES = [{ filename: 'docs/a.md', status: 'modified', additions: 10, deletions: 2, changes: 12 }];
const CODE_FILES = [
  { filename: 'allaganeye/export/pool.py', status: 'modified', additions: 30, deletions: 10, changes: 40 },
  { filename: 'docs/cli-spec.md', status: 'modified', additions: 5, deletions: 2, changes: 7 },
];
const SPEC_ADDED_FILES = [
  { filename: 'allaganeye/export/pool.py', status: 'modified', additions: 20, deletions: 5, changes: 25 },
  { filename: 'docs/superpowers/specs/2026-08-21-x.md', status: 'added', additions: 100, deletions: 0, changes: 100 },
];
const PR_1108_EQUIVALENT_FILES = [
  ...Array.from({ length: 8 }, (_, i) => ({
    filename: `docs/doc-${i}.md`,
    status: 'modified',
    additions: 10,
    deletions: 2,
    changes: 12,
  })),
  { filename: 'tests/test_sample.py', status: 'modified', additions: 1, deletions: 0, changes: 1 },
];
const CODE_HEAVY_DOC_MINOR_FILES = [
  { filename: 'allaganeye/export/pool.py', status: 'modified', additions: 40, deletions: 10, changes: 50 },
  { filename: 'allaganeye/export/clips.py', status: 'modified', additions: 30, deletions: 10, changes: 40 },
  { filename: 'tests/test_clips.py', status: 'modified', additions: 25, deletions: 5, changes: 30 },
  { filename: 'docs/cli-spec.md', status: 'modified', additions: 8, deletions: 2, changes: 10 },
];
const DOC_LINE_DOMINANT_FILES = [
  { filename: 'allaganeye/cli.py', status: 'modified', additions: 6, deletions: 4, changes: 10 },
  { filename: 'docs/l2-workflow.md', status: 'modified', additions: 60, deletions: 20, changes: 80 },
];
const CODE_PLUS_LARGE_CHANGELOG_FILES = [
  { filename: 'allaganeye/export/clips.py', status: 'modified', additions: 15, deletions: 5, changes: 20 },
  { filename: 'CHANGELOG.md', status: 'modified', additions: 60, deletions: 0, changes: 60 },
];
const CHANGELOG_ONLY_FILES = [
  { filename: 'CHANGELOG.md', status: 'modified', additions: 1, deletions: 1, changes: 2 },
];

/** Self-Test 節の task 行だけを渡す (checker 本体と同じ経路で抽出する) */
function rowsFromBody(body) {
  return countCB(body).selfTestRows;
}
function bodyWith(rows) {
  return ['#### Self-Test Report (machine-verified)', '', '- [x] `ruff check .`', ...rows, ''].join('\n');
}

test('#945 semantic: 50 行以上の doc-only PR で `非実施` は red、50 行未満の軽微 doc-only PR は免除 (green)', () => {
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), DOC_ONLY_FILES);
  assert.equal(r.ok, false);
  assert.match(r.reason, /doc-only/);

  // 49 行以下の軽微な doc-only 修正は俯瞰レビュー起動対象外 (Fast-Track 適用可能)
  assert.equal(launchConditionApplies(DOC_MINOR_ONLY_FILES), false);
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), DOC_MINOR_ONLY_FILES).ok, true);
});

test('#945 semantic: spec 新規追加 PR で `非実施` は red (code file 混在でも (b) で発火)', () => {
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), SPEC_ADDED_FILES);
  assert.equal(r.ok, false);
  assert.match(r.reason, /specs\/plans/);
});

test('#945 semantic: 通常の code PR で `非実施` は green (対照)', () => {
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), CODE_FILES).ok, true);
});

test('#945 semantic: `実施` + 実数 3 件は green / 手段・モデル併記も green / 数値不足は red', () => {
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_RUN])), DOC_ONLY_FILES).ok, true);
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_RUN_WITH_METHOD])), DOC_ONLY_FILES).ok, true);
  const short = '- [x] 俯瞰レビュー (#945): 実施 (finding 2 件)';
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([short])), DOC_ONLY_FILES).ok, false);
});

test('#1234: 旧表記 (Fable 俯瞰レビュー) は廃止済みのため俯瞰レビュー行として受理しない', () => {
  const legacyRun = '- [x] Fable 俯瞰レビュー (#945): 実施 (finding 1 件 / 消化 1 件 / 残 0 件)';
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([legacyRun])), DOC_ONLY_FILES);
  assert.equal(r.ok, false);
  assert.match(r.reason, /ありません/);
});

test('#1234: PR #1108 相当 (docs 8 + test 1 行) は起動条件に該当し `非実施` は red', () => {
  assert.equal(launchConditionApplies(PR_1108_EQUIVALENT_FILES), true);
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), PR_1108_EQUIVALENT_FILES);
  assert.equal(r.ok, false);
  assert.match(r.reason, /過半|50/);

  // 生 exit code でも red / green を実証
  const red = runCheckerProcess(bodyWith([ROW_UNRUN]), undefined, PR_1108_EQUIVALENT_FILES);
  assert.equal(red.status, 1);
  const green = runCheckerProcess(bodyWith([ROW_RUN_WITH_METHOD]), undefined, PR_1108_EQUIVALENT_FILES);
  assert.equal(green.status, 0);
});

test('#1234: 逆方向 (code 主体 + doc 数行) は起動条件に非該当で `非実施` は green', () => {
  assert.equal(launchConditionApplies(CODE_HEAVY_DOC_MINOR_FILES), false);
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), CODE_HEAVY_DOC_MINOR_FILES).ok, true);
});

test('#1234: 条件 (c) doc ファイル過半は doc 変更 50 行以上かつ条件 (d) 非該当時に単独発火し、50 行未満の軽微 doc 混在では発火しない', () => {
  // 2 docs x 25 行 = 50 行 (>= 50) vs 1 code x 80 行 (total 130 行 → doc 比率 38% < 50% で (d) は false) → (c) 過半のみで発火
  const majorityOver50 = [
    { filename: 'docs/a.md', status: 'modified', additions: 20, deletions: 5 },
    { filename: 'docs/b.md', status: 'modified', additions: 20, deletions: 5 },
    { filename: 'allaganeye/x.py', status: 'modified', additions: 70, deletions: 10 },
  ];
  assert.equal(launchConditionApplies(majorityOver50), true);
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), majorityOver50);
  assert.equal(r.ok, false);
  assert.match(r.reason, /過半/);
  assert.doesNotMatch(r.reason, /50% 以上/);

  // 2 docs x 5 行 = 10 行 (< 50) vs 1 code x 30 行 → 軽微 doc 修正のため非該当
  const majorityMinorDoc = [
    { filename: 'docs/a.md', status: 'modified', additions: 3, deletions: 2 },
    { filename: 'docs/b.md', status: 'modified', additions: 4, deletions: 1 },
    { filename: 'allaganeye/x.py', status: 'modified', additions: 25, deletions: 5 },
  ];
  assert.equal(launchConditionApplies(majorityMinorDoc), false);

  // 50% 同数境界 (1 doc + 1 code、doc 行数 < 50) は非該当
  assert.equal(
    launchConditionApplies([
      { filename: 'docs/a.md', status: 'modified', additions: 10, deletions: 0 },
      { filename: 'allaganeye/x.py', status: 'modified', additions: 10, deletions: 0 },
    ]),
    false
  );

  // changes フィールド省略時は additions + deletions 合計にフォールバックして (d) が発火する
  assert.equal(
    launchConditionApplies([
      { filename: 'docs/a.md', status: 'modified', additions: 40, deletions: 10 },
      { filename: 'allaganeye/x.py', status: 'modified', additions: 20, deletions: 10 },
    ]),
    true
  );
});

test('#1234: doc 変更行数 50 行以上かつ 50% 以上で起動する (境界値 pin)', () => {
  assert.equal(launchConditionApplies(DOC_LINE_DOMINANT_FILES), true);
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), DOC_LINE_DOMINANT_FILES);
  assert.equal(r.ok, false);
  assert.match(r.reason, /50/);

  // 境界: 49 行は非該当、50 行かつ 50% は該当、50 行だが 50% 未満は非該当
  assert.equal(
    launchConditionApplies([
      { filename: 'allaganeye/a.py', status: 'modified', additions: 10, deletions: 0, changes: 10 },
      { filename: 'docs/a.md', status: 'modified', additions: 49, deletions: 0, changes: 49 },
    ]),
    false
  );
  assert.equal(
    launchConditionApplies([
      { filename: 'allaganeye/a.py', status: 'modified', additions: 50, deletions: 0, changes: 50 },
      { filename: 'docs/a.md', status: 'modified', additions: 50, deletions: 0, changes: 50 },
    ]),
    true
  );
  assert.equal(
    launchConditionApplies([
      { filename: 'allaganeye/a.py', status: 'modified', additions: 51, deletions: 0, changes: 51 },
      { filename: 'docs/a.md', status: 'modified', additions: 50, deletions: 0, changes: 50 },
    ]),
    false
  );
});

test('#1234: CHANGELOG.md は比率・行数計算から除外する (機能 PR 誤発火と日付単独 PR 誤発火を防止)', () => {
  assert.equal(launchConditionApplies(CODE_PLUS_LARGE_CHANGELOG_FILES), false);
  assert.equal(
    validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), CODE_PLUS_LARGE_CHANGELOG_FILES).ok,
    true
  );
  assert.equal(launchConditionApplies(CHANGELOG_ONLY_FILES), false);
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_UNRUN])), CHANGELOG_ONLY_FILES).ok, true);
  // CHANGELOG.md 以外の変更ファイルがすべて doc で 50 行以上なら (a) doc-only として発火、49 行以下なら非発火
  assert.equal(
    launchConditionApplies([
      { filename: 'docs/a.md', status: 'modified', additions: 40, deletions: 10, changes: 50 },
      { filename: 'CHANGELOG.md', status: 'modified', additions: 5, deletions: 0, changes: 5 },
    ]),
    true
  );
  assert.equal(
    launchConditionApplies([
      { filename: 'docs/a.md', status: 'modified', additions: 5, deletions: 1, changes: 6 },
      { filename: 'CHANGELOG.md', status: 'modified', additions: 60, deletions: 0, changes: 60 },
    ]),
    false
  );
});

test('#945 false-red guard: 他の Self-Test 行の注記に「俯瞰レビュー」を含んでも重複誤検知しない', () => {
  const otherRow = '- [x] `node --test .github/scripts/check-pr-checklist.test.js` (俯瞰レビュー行テスト含む)';
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([otherRow, ROW_RUN])), DOC_ONLY_FILES);
  assert.equal(r.ok, true, r.reason);
});

// --- round 2 [high]: 行の削除 / 節外 decoy / 重複 -----------------------------------

test('#945 bypass: 俯瞰レビュー行を削除すると red (不在は緑にしない)', () => {
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([])), DOC_ONLY_FILES);
  assert.equal(r.ok, false);
  assert.match(r.reason, /ありません/);
});

test('#945 bypass: Self-Test 節の外に置いた行は数えない (decoy 無効)', () => {
  // 節の外に準拠行を置き、節内には置かない → 不在として red になるべき。
  const body = [
    '#### Self-Test Report (machine-verified)',
    '',
    '- [x] `ruff check .`',
    '',
    '#### 関連ドキュメント / マトリクス更新',
    '',
    ROW_RUN, // 節外の decoy
    '',
  ].join('\n');
  const r = validateOverviewReviewRow(rowsFromBody(body), DOC_ONLY_FILES);
  assert.equal(r.ok, false, '節外 decoy では通らない');
  assert.match(r.reason, /ありません/);
});

test('#945 bypass: 節内に 2 本あると red (準拠 decoy + 非準拠の併置)', () => {
  const r = validateOverviewReviewRow(rowsFromBody(bodyWith([ROW_RUN, ROW_UNRUN])), DOC_ONLY_FILES);
  assert.equal(r.ok, false);
  assert.match(r.reason, /2 本/);
});

// --- round 2 [low]: placeholder 判定の範囲 ------------------------------------------

test('#945: placeholder トークンが残っていれば red、山括弧だけなら green', () => {
  const unfilled = '- [x] 俯瞰レビュー (#945): 実施 (finding N 件 / 消化 M 件 / 残 K 件)';
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([unfilled])), DOC_ONLY_FILES).ok, false);

  // #1234: 数値だけ埋めて 手段/モデル の placeholder を放置した場合も red (false-green 防止)
  for (const ph of ['...', '<使用した手段・モデル>']) {
    const unfilledMethod = `- [x] 俯瞰レビュー (#945): 実施 (手段/モデル: ${ph} / finding 0 件 / 消化 0 件 / 残 0 件)`;
    const r = validateOverviewReviewRow(rowsFromBody(bodyWith([unfilledMethod])), DOC_ONLY_FILES);
    assert.equal(r.ok, false, `placeholder "${ph}" は red`);
    assert.match(r.reason, /未記入/);
  }

  // 正当な回答に山括弧が入っても弾かない (false-red 回避)
  const withAngle =
    '- [x] 俯瞰レビュー (#945): 実施 (finding 1 件 / 消化 1 件 / 残 0 件) 詳細 <https://example.com/x>';
  assert.equal(validateOverviewReviewRow(rowsFromBody(bodyWith([withAngle])), DOC_ONLY_FILES).ok, true);
});

test('#945: `未実施` / `未実行` は専用メッセージで red', () => {
  for (const w of ['未実施', '未実行']) {
    const r = validateOverviewReviewRow(rowsFromBody(bodyWith([`- [x] 俯瞰レビュー (#945): ${w} (理由: x)`])), DOC_ONLY_FILES);
    assert.equal(r.ok, false);
    assert.match(r.reason, /語彙は/);
  }
});

test('#945: スキップ / N/A 等の語彙も red', () => {
  for (const w of ['スキップ', 'N/A', '省略']) {
    const r = validateOverviewReviewRow(rowsFromBody(bodyWith([`- [x] 俯瞰レビュー (#945): ${w}`])), DOC_ONLY_FILES);
    assert.equal(r.ok, false, `${w} は red`);
  }
});

// --- corpus: 実テンプレート ---------------------------------------------------------

test('#945 corpus: 実テンプレートは Self-Test 節に俯瞰レビュー行を 1 本だけ持つ', () => {
  const tpl = fs.readFileSync(TEMPLATE_PATH, 'utf8');
  const overviewRows = countCB(tpl).selfTestRows.filter((r) => /俯瞰レビュー/.test(r));
  assert.equal(overviewRows.length, 1, '節内にちょうど 1 本');
});

test('#945 corpus: 実テンプレートの未記入行は red (placeholder のまま [x] にしただけでは通らない)', () => {
  const tpl = fs.readFileSync(TEMPLATE_PATH, 'utf8').replace('- [ ] 俯瞰レビュー', '- [x] 俯瞰レビュー');
  const r = validateOverviewReviewRow(countCB(tpl).selfTestRows, DOC_ONLY_FILES);
  assert.equal(r.ok, false);
  assert.match(r.reason, /未記入/);
});

test('#1234 corpus: release/SKILL.md Step 3-6 テンプレートは Self-Test Report・俯瞰レビュー行を含み実数記入で pass', () => {
  const skillPath = path.join(__dirname, '..', '..', '.agents', 'skills', 'release', 'SKILL.md');
  const text = fs.readFileSync(skillPath, 'utf8');
  const m = text.match(/printf '%s\\n' "(## Release[\s\S]*?作成: <session-id>)"/);
  assert.ok(m, 'release/SKILL.md Step 3-6 の PR 本文テンプレートが見つからない');
  const filled = m[1]
    .replace(/^    /gm, '')
    .replace(/\\`/g, '`')
    .replace(/<リリース PR の宛先>/g, 'main')
    .replace(/<使用した手段・モデル>/g, '独立セッション / Gemini')
    .replace(/<実数>/g, '0');
  const r = runCheckerProcess(filled, undefined, [
    { filename: 'pyproject.toml', status: 'modified', additions: 1, deletions: 1, changes: 2 },
    { filename: 'CHANGELOG.md', status: 'modified', additions: 1, deletions: 1, changes: 2 },
  ]);
  assert.equal(r.status, 0, `stdout:\n${r.stdout}`);

  // F3: main 宛の minor/major リリース PR (実質追加 1,500 行超) でも Step 3-6 テンプレートがそのまま pass する
  const minorRelease = runCheckerProcess(filled, undefined, [
    { filename: 'allaganeye/cli.py', status: 'modified', additions: 1500, deletions: 200, changes: 1700 },
    { filename: 'CHANGELOG.md', status: 'modified', additions: 120, deletions: 0, changes: 120 },
  ]);
  assert.equal(minorRelease.status, 0, `stdout:\n${minorRelease.stdout}`);
});

// --- fail-closed: files が取れない場合 ----------------------------------------------

test('#945 fail-closed: listFiles が失敗すると exit 1 (silent skip しない)', () => {
  const body = bodyWith([ROW_UNRUN]);
  const boom = runCheckerProcess(body, undefined, undefined, { failListFiles: true });
  assert.equal(boom.status, 1, 'API 失敗は red');
  assert.match(boom.stdout, /取得できませんでした/);
});

test('#945 fail-closed: 生 exit code — doc-only PR の誤った `非実施` で red / 正しい `実施` で green', () => {
  const body = bodyWith([ROW_UNRUN]);
  const red = runCheckerProcess(body, undefined, DOC_ONLY_FILES);
  assert.equal(red.status, 1);
  assert.match(red.stdout, /::error::/);

  const green = runCheckerProcess(bodyWith([ROW_RUN]), undefined, DOC_ONLY_FILES);
  assert.equal(green.status, 0);
});

test('#945 regression: bot PR は fail-closed の影響を受けない (Dependabot が落ちない)', () => {
  // fail-closed 化で「全 PR が listFiles 成功に依存する」ようになったが、
  // bot 例外 (Self-Test 節を持たない bot PR) は file list 検査より**手前**で return する。
  // 順序が入れ替わると Dependabot が本 gate で落ちるので pin する。
  const body = '## 受け入れ条件\n\n- [x] ok\n';
  const r = runCheckerProcess(body, 'Bot', undefined, { failListFiles: true });
  assert.equal(r.status, 0, 'bot PR は listFiles 失敗でも緑');
  assert.match(r.stdout, /Bot-authored PR/);
});

test('#945 regression: 人間 PR は listFiles 失敗で red (fail-closed が効いている対照)', () => {
  const body = '#### Self-Test Report (machine-verified)\n\n- [x] ruff\n';
  const r = runCheckerProcess(body, undefined, undefined, { failListFiles: true });
  assert.equal(r.status, 1);
  assert.match(r.stdout, /取得できませんでした/);
});

// ---------------------------------------------------------------------------
// #1102: PR 本文は event payload のスナップショットではなく最新を読む
//
// payload の body はイベント発生時点の内容で、rerun では更新されない。本文を直してから
// rerun すると同じ理由で red のままになり「CI エラーでマージできない」と誤認させる
// (実例: PR #1087 の run 40429109702 は attempt 2 でも未チェック 1 件で failure。
//  同時点の本文は未チェック 0 件)。よって API の最新本文を正とする。
// ---------------------------------------------------------------------------

test('#1102: payload が未チェックでも最新本文が clean なら green (stale payload の false-red 解消)', () => {
  const staleBody = templateShapedBody('- [ ] pytest');
  const freshBody = templateShapedBody('- [x] pytest');
  const r = runCheckerProcess(staleBody, undefined, undefined, { apiBody: freshBody });
  assert.equal(r.status, 0, `stdout:\n${r.stdout}`);
});

test('#1102: payload が clean でも最新本文に未チェックがあれば red (false-green 防止)', () => {
  const staleBody = templateShapedBody('- [x] pytest');
  const freshBody = templateShapedBody('- [ ] pytest');
  const r = runCheckerProcess(staleBody, undefined, undefined, { apiBody: freshBody });
  assert.equal(r.status, 1, `stdout:\n${r.stdout}`);
  assert.match(r.stdout, /unchecked item/);
});

test('#1102: 最新本文の取得に失敗したら payload へ fallback して評価する (bot PR を落とさない)', () => {
  // fallback は「修正前と同じ挙動」なので現状より悪化しない。fail-closed にすると
  // GitHub API の一時障害で全 PR (Dependabot 含む) が red になる。
  const body = templateShapedBody('- [x] pytest');
  const r = runCheckerProcess(body, undefined, undefined, { failGet: true });
  assert.equal(r.status, 0, `stdout:\n${r.stdout}`);
  assert.match(r.stdout, /最新取得に失敗/);
});

test('#1102: 取得失敗時でも bot PR は緑のまま (fallback が bot 例外より前で死なない)', () => {
  const body = '## 受け入れ条件\n\n- [x] ok\n';
  const r = runCheckerProcess(body, 'Bot', undefined, { failGet: true });
  assert.equal(r.status, 0, `stdout:\n${r.stdout}`);
  assert.match(r.stdout, /Bot-authored PR/);
});

// ---------------------------------------------------------------------------
// [runner coverage] workflow が `.github/scripts/` の pin test を取りこぼさないこと (#946)
//
// **この test の置き場所は意図的である。** 以前 `check-pr-checklist-test.yml` は
// `check-pr-checklist.test.js` だけを名指しで実行しており、#999 が追加した
// `check-preflight-freshness.test.js` (47 test) は CI で 1 度も走っていなかった
// (ローカルで見ていた glob 形は 166 pass、CI が実際に回していた単一ファイル形は 119 pass。
//  差の 47 が死んでいた)。checker を壊しても CI は緑のままになる false-green だったので、
// **単一ファイル形に戻された場合でも走る唯一のファイル** = 本ファイルに coverage 検査を置く。
// 別ファイルに置くと、まさに塞ぎたい退行 (run 行の単一ファイル固定) で検査自身が走らなくなる。
//
// ## この検査が見ていない集合 (false-green)
//
// - workflow の解釈は **YAML parser ではなく正規表現の近似**である (stdlib に YAML parser が無い)。
//   近似がずれて「0 件」を返すと検査が空回りして緑になるため、`paths` ブロック数・`files=(...)`
//   行数・発見できた test ファイル数を **すべて件数で assert** して、空振りを red 側へ倒している
//   (Codex adversarial-review [medium])
// - `runs-on` / `node-version` / job 名は検査しない。実行系の同一性までは pin しない
// - 「その test が意味のある assert をしているか」は見ない。見るのは **実行されるかどうか**だけ
// ---------------------------------------------------------------------------

const SCRIPTS_DIR = __dirname;
const RUNNER_WORKFLOW = path.join(__dirname, '..', 'workflows', 'check-pr-checklist-test.yml');

/**
 * glob を正規表現へ落とす。`*` = セパレータを跨がない / `**` = 跨ぐ。
 *
 * `**` の直後にセパレータが続く形 (`a/ **\/ *.js`) は **0 段も含む**。ここを素朴に `.*` + `/` と
 * すると `.github/scripts/**` + `/` + `*.test.js` が「必ず 1 段以上ネストしている」ことを要求し、
 * 直下のファイルが漏れる。漏れた側は「対象外」= 検査が緩む方向なので必ず塞ぐ
 * (Codex adversarial-review [medium] の機構部分。指摘された `.github/scripts/**` 単体では
 *  実測上この問題は起きないが、`**​/` を含む形では実際に起きる)。
 */
function globToRegExp(pattern) {
  let out = '';
  for (let i = 0; i < pattern.length; i += 1) {
    if (pattern.startsWith('**/', i)) {
      out += '(?:[^/]*\\/)*'; // 0 段以上
      i += 2;
      continue;
    }
    const ch = pattern[i];
    if (ch === '*') {
      if (pattern[i + 1] === '*') {
        out += '.*';
        i += 1;
      } else {
        out += '[^/]*';
      }
    } else {
      out += ch.replace(/[.+?^${}()|[\]\\/]/g, '\\$&');
    }
  }
  return new RegExp(`^${out}$`);
}

/** `.github/scripts/` 配下を **再帰的に** 走査し、repo 相対 posix path を返す。 */
function walkScripts(dir = SCRIPTS_DIR, prefix = '.github/scripts') {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const rel = `${prefix}/${entry.name}`;
    if (entry.isDirectory()) out.push(...walkScripts(path.join(dir, entry.name), rel));
    else out.push(rel);
  }
  return out.sort();
}

const TEST_FILE_RE = /\.test\.[cm]?js$/;
const SOURCE_FILE_RE = /\.[cm]?js$/;

const discoverTestFiles = () => walkScripts().filter((f) => TEST_FILE_RE.test(f));
const discoverCheckerFiles = () =>
  walkScripts().filter((f) => SOURCE_FILE_RE.test(f) && !TEST_FILE_RE.test(f));

/** workflow の `paths:` ブロックを列挙する (pull_request / push の 2 個を期待)。 */
function parsePathsBlocks(workflowText) {
  return [...workflowText.matchAll(/^\s*paths:\s*$((?:\r?\n\s*-\s*\S.*)+)/gm)].map((m) =>
    [...m[1].matchAll(/^\s*-\s*(.+?)\s*$/gm)].map((x) => x[1].replace(/^['"]|['"]$/g, ''))
  );
}

/** workflow の実行対象 glob (`files=(...)`) を取り出す。 */
function parseRunnerPatterns(workflowText) {
  const lines = [...workflowText.matchAll(/^\s*files=\((.*)\)\s*$/gm)].map((m) => m[1]);
  assert.equal(lines.length, 1, `files=(...) 行が ${lines.length} 本あります (1 本を期待)`);
  return lines[0]
    .split(/\s+/)
    .filter(Boolean)
    .map((p) => p.replace(/^['"]|['"]$/g, ''));
}

test('[runner coverage] glob 変換器が ** の 0 段ネストを取りこぼさない', () => {
  const deep = globToRegExp('.github/scripts/**/*.test.js');
  assert.ok(deep.test('.github/scripts/a.test.js'), '直下のファイルが漏れています');
  assert.ok(deep.test('.github/scripts/sub/a.test.js'), 'ネストしたファイルが漏れています');
  assert.ok(!deep.test('.github/scripts/a.js'), '非 test ファイルを拾っています');
  assert.ok(!deep.test('.github/other/a.test.js'), 'ディレクトリ外を拾っています');

  const dirGlob = globToRegExp('.github/scripts/**');
  assert.ok(dirGlob.test('.github/scripts/a.js'));
  assert.ok(dirGlob.test('.github/scripts/sub/a.js'));
  assert.ok(!dirGlob.test('.github/scriptsx/a.js'), 'セパレータ境界を跨いでいます');

  const single = globToRegExp('.github/scripts/*.js');
  assert.ok(single.test('.github/scripts/a.js'));
  assert.ok(!single.test('.github/scripts/sub/a.js'), '* が / を跨いでいます');
});

test('[runner coverage] pin test ファイルが 1 本以上見つかる (glob が空振りしていない)', () => {
  const files = discoverTestFiles();
  assert.ok(
    files.length >= 1,
    `.github/scripts/ の test ファイルが見つかりません: ${files.join(', ')}`
  );
  assert.ok(files.includes('.github/scripts/check-pr-checklist.test.js'));
});

test('[runner coverage] workflow の実行対象 glob が全 test ファイルを覆っている', () => {
  const wf = fs.readFileSync(RUNNER_WORKFLOW, 'utf8');
  const patterns = parseRunnerPatterns(wf);
  assert.ok(patterns.length >= 1, '実行対象の glob が 1 本もありません');
  const matchers = patterns.map(globToRegExp);

  const files = discoverTestFiles();
  assert.ok(files.length >= 1, 'test ファイルの発見に失敗しています (検査が空回りします)');
  for (const file of files) {
    assert.ok(
      matchers.some((re) => re.test(file)),
      `${file} が workflow の実行対象 (${patterns.join(' ')}) から漏れています。` +
        '単一ファイル固定や平坦な glob へ戻すと新しい pin test が CI で走らなくなります (#946)。'
    );
  }
});

test('[runner coverage] 実行対象 glob が 3 拡張子 x 再帰を覆っている (将来の置き方も先回りで塞ぐ)', () => {
  const wf = fs.readFileSync(RUNNER_WORKFLOW, 'utf8');
  const matchers = parseRunnerPatterns(wf).map(globToRegExp);
  // 実在しない「将来ありうる置き方」を代表点で当てる。ここを緩めると、
  // 新しい test を足した PR がその PR 自身では red にならず、静かに実行対象から外れる。
  for (const hypothetical of [
    '.github/scripts/new-checker.test.js',
    '.github/scripts/new-checker.test.cjs',
    '.github/scripts/new-checker.test.mjs',
    '.github/scripts/checkers/new-checker.test.js',
    '.github/scripts/a/b/deep.test.js',
  ]) {
    assert.ok(
      matchers.some((re) => re.test(hypothetical)),
      `${hypothetical} が実行対象から漏れます (job は起動するが test は走らない false-green)。`
    );
  }
});

test('[runner coverage] glob が空振りしたときに緑にせず落とす guard がある', () => {
  const wf = fs.readFileSync(RUNNER_WORKFLOW, 'utf8');
  // **`shopt` 行に scope を絞る。** 本文全体を検索すると、workflow 冒頭の説明コメントが
  // `nullglob` / `globstar` に言及しているだけで緑になる (実測: `shopt -s globstar nullglob` を
  // `shopt -s globstar` に書き換えても全 test が pass した)。source-scan guard の典型的な
  // false-green で、statement に scope を絞らないと検出力を持たない。
  const shoptLines = [...wf.matchAll(/^\s*shopt\s+-s\s+(.+?)\s*$/gm)].map((m) => m[1]);
  assert.equal(shoptLines.length, 1, `shopt -s 行が ${shoptLines.length} 本あります (1 本を期待)`);
  const shoptOpts = shoptLines[0].split(/\s+/);
  assert.ok(
    shoptOpts.includes('nullglob'),
    `shopt -s に nullglob がありません (${shoptLines[0]})。未展開の glob 文字列が node へ渡ります`
  );
  assert.ok(
    shoptOpts.includes('globstar'),
    `shopt -s に globstar がありません (${shoptLines[0]})。** が再帰しません`
  );
  assert.match(
    wf,
    /\$\{#files\[@\]\}\s*-eq\s*0[\s\S]{0,200}?exit 1/,
    '対象 0 件を fail-closed で落とす guard がありません (空振りを緑にしない)'
  );
});

test('[runner coverage] workflow の paths filter が全 test ファイル / checker 本体を覆っている', () => {
  const wf = fs.readFileSync(RUNNER_WORKFLOW, 'utf8');
  const blocks = parsePathsBlocks(wf);
  assert.equal(blocks.length, 2, `paths ブロックが ${blocks.length} 個です (pull_request / push)`);

  const files = [...discoverTestFiles(), ...discoverCheckerFiles()];
  assert.ok(files.length >= 2, `対象ファイルが ${files.length} 本しか見つかりません`);

  for (const [i, patterns] of blocks.entries()) {
    const where = i === 0 ? 'pull_request' : 'push';
    assert.ok(patterns.length >= 1, `${where} の paths が空です`);
    const matchers = patterns.map(globToRegExp);
    for (const file of files) {
      assert.ok(
        matchers.some((re) => re.test(file)),
        `${file} が ${where} の paths filter (${patterns.join(', ')}) から漏れています。` +
          'trigger から漏れると checker を壊しても job が起動しません (#946)。'
      );
    }
    assert.ok(
      matchers.some((re) => re.test('.github/workflows/check-pr-checklist-test.yml')),
      `${where} の paths filter が workflow 自身を含んでいません (自己変更で起動しない)。`
    );
  }
});
