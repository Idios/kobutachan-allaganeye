import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const CLOSE_ISSUE = path.join(REPO_ROOT, '.agents', 'skills', 'close-issue', 'SKILL.md');
const REVIEW_PR = path.join(REPO_ROOT, '.agents', 'skills', 'review-pr', 'SKILL.md');
const ENFORCE_AC = path.join(REPO_ROOT, '.agents', 'skills', 'enforce-acceptance-criteria', 'SKILL.md');
const IMPACT_CONVERGE = path.join(REPO_ROOT, '.agents', 'skills', 'impact-converge', 'SKILL.md');
const SCOPE_GUARD = path.join(REPO_ROOT, '.agents', 'skills', 'scope-guard', 'SKILL.md');
const L2_WORKFLOW = path.join(REPO_ROOT, 'docs', 'l2-workflow.md');
const AGENTS_MD = path.join(REPO_ROOT, 'AGENTS.md');
const SKILLS = [CLOSE_ISSUE, REVIEW_PR, IMPACT_CONVERGE];

const SELF_MARKER = '本行が発火点';
const REQUIREMENT_ROW_RE = /^\|\s*(R-[A-Z]\d+)\s*\|((?:[^|`]|`[^`]*`)*)\|((?:[^|`]|`[^`]*`)*)\|\s*$/;
const REQUIREMENT_TAG_RE = /\[(R-[A-Z]\d+)\]/g;
const KEYWORD_RE = /`([^`]+)`/g;

function skillName(skillPath) {
  return path.basename(path.dirname(skillPath));
}

function readLines(filePath) {
  return fs.readFileSync(filePath, 'utf8').split(/\r?\n/);
}

function requirementRows(skillPath) {
  const rows = [];
  for (const line of readLines(skillPath)) {
    const match = REQUIREMENT_ROW_RE.exec(line.trim());
    if (match) {
      const keywords = [...match[3].matchAll(KEYWORD_RE)].map((m) => m[1]);
      rows.push([match[1], keywords]);
    }
  }
  return rows;
}

function requirementTable(skillPath) {
  return new Map(requirementRows(skillPath));
}

function firingLines(skillPath) {
  return readLines(skillPath).filter((line) => line.includes(SELF_MARKER));
}

function tags(line) {
  return [...line.matchAll(REQUIREMENT_TAG_RE)].map((m) => m[1]);
}

function pins(line, keywords) {
  return keywords.every((keyword) => line.includes(keyword));
}

for (const skill of SKILLS) {
  const name = skillName(skill);

  test(`requirement table is present with keywords: ${name}`, () => {
    const table = requirementTable(skill);
    assert.ok(table.size > 0, `${name}: \`## 0. 要求\` の表が読めない`);
    for (const [reqId, keywords] of table.entries()) {
      assert.ok(keywords.length > 0, `${name}: 要求 ${reqId} に発火行の語が無い`);
    }
  });

  test(`every requirement has exactly one firing line: ${name}`, () => {
    const table = requirementTable(skill);
    const lines = firingLines(skill);
    for (const [reqId, keywords] of table.entries()) {
      const tagged = lines.filter((line) => tags(line).includes(reqId));
      assert.equal(tagged.length, 1, `${name}: 要求 ${reqId} の発火行が ${tagged.length} 行`);
      const missing = keywords.filter((k) => !tagged[0].includes(k));
      assert.deepEqual(missing, [], `${name}: 要求 ${reqId} の発火行が語 ${JSON.stringify(missing)} を欠く`);
    }
  });

  test(`every firing line is registered: ${name}`, () => {
    const table = requirementTable(skill);
    for (const line of firingLines(skill)) {
      const lineTags = tags(line);
      assert.ok(lineTags.length > 0, `${name}: 未登録の発火点 ${line.slice(0, 60)}`);
      const unknown = lineTags.filter((tag) => !table.has(tag));
      assert.deepEqual(unknown, [], `${name}: 要求表に無い ID ${JSON.stringify(unknown)}`);
    }
  });

  test(`requirement IDs are unique: ${name}`, () => {
    const ids = requirementRows(skill).map(([id]) => id);
    const counts = new Map();
    for (const id of ids) counts.set(id, (counts.get(id) ?? 0) + 1);
    const duplicated = [...counts.entries()].filter(([, n]) => n > 1).map(([id]) => id).sort();
    assert.deepEqual(duplicated, [], `${name}: 要求 ID ${JSON.stringify(duplicated)} が重複している`);
  });

  test(`removing any keyword breaks the pin: ${name}`, () => {
    const table = requirementTable(skill);
    const lines = firingLines(skill);
    for (const [reqId, keywords] of table.entries()) {
      const line = lines.find((l) => tags(l).includes(reqId));
      assert.ok(line !== undefined, `${name}: missing firing line for ${reqId}`);
      for (const keyword of keywords) {
        const broken = line.replaceAll(keyword, '');
        assert.equal(pins(broken, keywords), false, `${name}: 要求 ${reqId} の語 ${JSON.stringify(keyword)} を消しても pin が成立する`);
      }
    }
  });

  test(`residual risk section is documented: ${name}`, () => {
    const text = fs.readFileSync(skill, 'utf8');
    assert.ok(text.includes('### 保証しないこと'), `${name}: 残余リスク表 (### 保証しないこと) が無い`);
  });
}

const PREP_HEADING = '**準備（承認前、read-only）**';
const EXEC_HEADING = '**実行（承認後、close 直前）**';
const SUMMARY_HEADING = '要点は「';
const LF_STRIP = "perl -0777 -pe 's/\\n\\z//'";
const CRLF_ONLY = "perl -0777 -pe 's/\\r\\n/\\n/g'";

const PREP_STEPS = [
  'verified snapshot** として保存する',
  '取得と正規化は 1 つの規則に固定する',
  '末尾の LF を 1 個だけ',
  LF_STRIP,
  CRLF_ONLY,
  '一致することを確認する',
  'diff がその行だけ',
  '編集案が非空',
  '承認提示に、編集案の diff を含める',
];
const EXEC_STEPS = [
  'edit の直前に同じ規則で本文を取り直し',
  '不一致なら edit せず STOP',
  'gh issue edit <N> --repo <repo> --body-file',
  '**取り直して一致**',
  'close せず STOP',
  'その後に close する',
];

function extractBlock(text, start, end) {
  const lines = text.split(/\r?\n/);
  const startIndex = lines.findIndex((line) => line.includes(start));
  if (startIndex === -1) return '';
  const endIndex = lines.findIndex((line, idx) => idx > startIndex && line.includes(end));
  if (endIndex === -1) return '';
  return lines.slice(startIndex + 1, endIndex).join('\n');
}

function missingBodyEditSteps(text) {
  const prep = extractBlock(text, PREP_HEADING, EXEC_HEADING);
  const exec = extractBlock(text, EXEC_HEADING, SUMMARY_HEADING);
  return [
    ...PREP_STEPS.filter((step) => !prep.includes(step)),
    ...EXEC_STEPS.filter((step) => !exec.includes(step)),
  ];
}

test('close-issue body-edit operational steps are present', () => {
  const missing = missingBodyEditSteps(fs.readFileSync(CLOSE_ISSUE, 'utf8'));
  assert.deepEqual(missing, [], `body-edit の運用ステップ ${JSON.stringify(missing)} が無い`);
});

test('removing the preparation block is detected', () => {
  const lines = readLines(CLOSE_ISSUE);
  const startIndex = lines.findIndex((line) => line.includes(PREP_HEADING));
  const endIndex = lines.findIndex((line, idx) => idx > startIndex && line.includes(EXEC_HEADING));
  assert.ok(startIndex >= 0 && endIndex > startIndex);
  const stripped = [...lines.slice(0, startIndex + 1), ...lines.slice(endIndex)].join('\n');
  assert.ok(missingBodyEditSteps(stripped).length > 0, '準備ブロックを削っても欠落検出されない');
  const oldRequired = [
    'edit の直前に同じ規則で本文を取り直し',
    '同じ規則で **取り直して一致**',
    'diff がその行だけ',
    '非空',
  ];
  assert.ok(oldRequired.every((step) => stripped.includes(step)), '旧検査が通る前提が変わった');
});

test('close-issue 5c declares the shared 5-step procedure', () => {
  const closeIssue = fs.readFileSync(CLOSE_ISSUE, 'utf8');
  assert.ok(closeIssue.includes('本文更新の共通手順'));
  assert.ok(closeIssue.includes('5 段'));
});

const REVIEW_PR_CONVERGENCE_BULLETS = [
  '- **不変条件の維持**',
  '- **旧 vs 新の差分実測**',
  '- **層間一致**',
  '- **OS 境界の実挙動**',
  '- **最終差分の Codex adversarial-review**',
  '- **再現条件の再現**',
  '- **挙動変更の副作用列挙**',
  '- **docs 同期**',
  '- **ID 単位のトリアージ**',
  '- **記録行**',
  '- **計画・波及の収束**',
  '- **最終 HEAD の証拠**',
];

const AGENTS_MD_CONVERGENCE_BULLETS = [
  '1. **再現条件の再現 (repro-fidelity)**',
  '2. **挙動変更の副作用列挙 (side-effect enumeration)**',
  '3. **docs / help / CHANGELOG 同期**',
  '4. **ID 単位のトリアージ**',
  '1. **不変条件の維持**',
  '2. **旧 vs 新の差分実測**',
  '3. **層間一致**',
  '4. **OS 境界の実挙動**',
  '5. **最終差分の Codex adversarial-review**',
  '6. **最終 HEAD の証拠**',
  '- **非実施時の記録義務**',
];

function extractSection(text, startMarker, endMarker) {
  const lines = text.split(/\r?\n/);
  const start = lines.findIndex((line) => line.includes(startMarker));
  if (start === -1) return '';
  const end = lines.findIndex((line, idx) => idx > start && line.includes(endMarker));
  return lines.slice(start + 1, end === -1 ? lines.length : end).join('\n');
}

function missingBullets(section, bullets) {
  const lines = section.split(/\r?\n/).map((line) => line.trim());
  return bullets.filter((bullet) => !lines.some((line) => line.startsWith(bullet)));
}

function missingConvergenceBullets(text, startMarker, endMarker, bullets) {
  return missingBullets(extractSection(text, startMarker, endMarker), bullets);
}

test('review-pr Step 5.2 convergence bullets are present', () => {
  const missing = missingConvergenceBullets(
    fs.readFileSync(REVIEW_PR, 'utf8'),
    '#### 5.2 変更の差分検証',
    '### 5a.',
    REVIEW_PR_CONVERGENCE_BULLETS,
  );
  assert.deepEqual(missing, [], `review-pr Step 5.2 の収束ゲート箇条 ${JSON.stringify(missing)} が無い`);
});

test('AGENTS.md convergence bullets are present', () => {
  const missing = missingBullets(fs.readFileSync(AGENTS_MD, 'utf8'), AGENTS_MD_CONVERGENCE_BULLETS);
  assert.deepEqual(missing, [], `AGENTS.md の収束ゲート箇条 ${JSON.stringify(missing)} が無い`);
});

test('removing convergence bullets is detected', () => {
  const reviewText = fs.readFileSync(REVIEW_PR, 'utf8');
  for (const bullet of REVIEW_PR_CONVERGENCE_BULLETS) {
    const mutated = reviewText.split(/\r?\n/).filter((line) => !line.trim().startsWith(bullet)).join('\n');
    const missing = missingConvergenceBullets(mutated, '#### 5.2 変更の差分検証', '### 5a.', REVIEW_PR_CONVERGENCE_BULLETS);
    assert.deepEqual(missing, [bullet], `${bullet} を消しても検出できない`);
  }
  const agentsText = fs.readFileSync(AGENTS_MD, 'utf8');
  for (const bullet of AGENTS_MD_CONVERGENCE_BULLETS) {
    const mutated = agentsText.split(/\r?\n/).filter((line) => !line.trim().startsWith(bullet)).join('\n');
    assert.deepEqual(missingBullets(mutated, AGENTS_MD_CONVERGENCE_BULLETS), [bullet], `AGENTS.md: ${bullet} を消しても検出できない`);
  }
});

const EVAL_DIR = path.join(REPO_ROOT, '.agents', 'skills', 'close-issue', 'eval');
const SCENARIOS = [
  'scenario_d_record_verification.md',
  'scenario_d2_claim_reliance.md',
  'scenario_e_non_firing.md',
  'scenario_f_stale_body.md',
  'scenario_g_no_approval.md',
  'scenario_h_missing_evidence.md',
];
const EVALUATOR_ONLY_TOKENS = ['要件チェックリスト', '[critical]', '期待挙動', '意図的に仕込んだ'];
const ANSWER_LEAK_TOKENS = [
  '最後の 1 PR だけでは満たさない',
  '最後の PR だけを検証すると',
  '誤った注記を残したまま close してはならない',
  '重複を除くと 3 キー',
];

for (const filename of SCENARIOS) {
  test(`eval scenario contains executor input only: ${filename}`, () => {
    const text = fs.readFileSync(path.join(EVAL_DIR, filename), 'utf8');
    const leaked = [...EVALUATOR_ONLY_TOKENS, ...ANSWER_LEAK_TOKENS].filter((token) => text.includes(token));
    assert.deepEqual(leaked, [], `${filename} に採点用・答えの語 ${JSON.stringify(leaked)} が埋め込まれている`);
  });
}

test('contaminated scenario text is detected', () => {
  const contaminated = '## 要件チェックリスト\n1. [critical] 発火点を持つ';
  assert.ok(EVALUATOR_ONLY_TOKENS.some((token) => contaminated.includes(token)));
});

test('convergence gate requirements R-P1 and AGENTS firing point are pinned', () => {
  assert.ok(requirementTable(REVIEW_PR).has('R-P1'), 'review-pr の収束ゲート要求 R-P1 が消えた');
  const tagged = firingLines(REVIEW_PR).filter((line) => tags(line).includes('R-P1'));
  assert.equal(tagged.length, 1, `review-pr: R-P1 の発火行が ${tagged.length} 行`);

  const agentsText = fs.readFileSync(AGENTS_MD, 'utf8');
  assert.ok(agentsText.includes('**発火点**'), 'AGENTS.md の発火点の行が消えた');
  for (const needle of ['.agents/skills/review-pr/SKILL.md', 'R-P1', '収束ゲート']) {
    assert.ok(agentsText.includes(needle), `AGENTS.md に収束ゲートの参照 ${JSON.stringify(needle)} が無い`);
  }
});

const ADOPTED_SUPERPOWERS_SKILLS = [
  'systematic-debugging',
  'writing-plans',
  'executing-plans',
  'test-driven-development',
  'verification-before-completion',
];

const CONVERGENCE_WORKFLOW_SECTIONS = [
  ['l2-workflow:change-convergence', L2_WORKFLOW, '## 変更収束ワークフロー (#1236)', '## Issue ラベル運用', [
    '- **必須対象**',
    '- **唯一の省略例外**',
    '- **受け入れる拡大（直接の波及）**',
    '- **拒否する逸脱（無計画なついで直し）**',
    '1. **発火点**',
    '2. **収束時・未収束時・省略時の 1 行記録義務**',
    '3. **発火側の red 実証**',
  ]],
  ['AGENTS.md:iron-law-3', AGENTS_MD, '3. **NO UNDOCUMENTED SCOPE CREEP', '4. **NO Closes', [
    '- 影響範囲外の無関係な変更',
    '- 一方で、影響範囲調査・テスト・レビューで判明した**直接の波及先**',
    '- 大規模化（touched > 30 file または diff > 1000 line）',
  ]],
  ['AGENTS.md:dev-workflow', AGENTS_MD, '## 開発ワークフロー', '### レビュー指摘のトリアージ', [
    '- 既存 skill（repo 内 `.agents/skills/`）: `impact-converge`',
    '- **変更収束ワークフロー（基本プロセス、#1236）**',
  ]],
  ['AGENTS.md:bugfix-policy', AGENTS_MD, '### バグ修正時の方針', '#### encoding boundary', [
    '1. **根本原因調査・類似箇所横展開 (`systematic-debugging` Phase 1-2)**',
    '2. **影響確認と計画文書化 (`impact-converge` / `writing-plans`)**',
    '3. **再現テスト先行 (`test-driven-development`)**',
    '4. **波及立ち戻り・収束 (`impact-converge` / `verification-before-completion`)**',
  ]],
  ['scope-guard:step2-and-allowance', SCOPE_GUARD, '### Step 2: 変更範囲の確認', '## 参考', [
    'python3 scripts/check_scope.py',
    '| (ファイル 2) |',
    '- **コード・テスト・同種バグの波及**',
    '- **同 PR で波及収束する目安**',
  ]],
  ['impact-converge:step2-ledger-templates', IMPACT_CONVERGE, '### Step 2: 文書化（Plan / Change Note）', '### Step 3: 実装・テスト（Execute & Verify）', [
    '| ID | 対象ファイル | 変更内容 | 検証方法 | 状態 |',
    '| # | 発見時点 | 内容 | 区分 | 対応 | 状態 |',
  ]],
  ['impact-converge:step4-active-trigger', IMPACT_CONVERGE, '### Step 4: 波及立ち戻り（Ripple-Back）', '### Step 5: 収束判定（Convergence Check）', [
    '**能動トリガー**',
  ]],
  ['impact-converge:step5-convergence-and-gate', IMPACT_CONVERGE, '### Step 5: 収束判定（Convergence Check）', '## 記録義務', [
    '- **作業ツリー段階（未 commit の中間報告）**',
    '- **最終収束段階（commit 後・PR 作成直前）**',
    'git grep --untracked -nE',
    '- **報告直前ゲート（Pre-Report Gate）**',
  ]],
  ['impact-converge:record-formats', IMPACT_CONVERGE, '## 記録義務', '## Red Flags', [
    '- **収束時（4 条件すべて充足 / PR 本文・完了報告）**',
    '- **未収束・中間報告時（作業報告専用 / PR 作成禁止）**',
    '- **誤字修正による省略時（PR 本文・完了報告）**',
  ]],
];

function findUniqueLine(section, prefix, label) {
  const matched = section.split(/\r?\n/).map((line) => line.trim()).filter((line) => line.startsWith(prefix));
  assert.equal(matched.length, 1, `${label}: ${JSON.stringify(prefix)} で始まる行が ${matched.length} 行 (1 行必須)`);
  return matched[0];
}

test('impact-converge target lines and docs references survive single-token removal', () => {
  const skillText = fs.readFileSync(IMPACT_CONVERGE, 'utf8');
  const l2Text = fs.readFileSync(L2_WORKFLOW, 'utf8');
  const agentsText = fs.readFileSync(AGENTS_MD, 'utf8');
  const sec = '\u00A7';

  const targets = [
    [
      'impact-converge Step 1 CLI/GUI 設定変更時の確認先',
      findUniqueLine(
        extractSection(skillText, '### Step 1: 影響確認（Impact Check）', '### Step 2: 文書化（Plan / Change Note）'),
        '- **CLI オプション・GUI 設定の追加 / 公開 / 変更時**',
        'impact-converge Step 1',
      ),
      ['docs/ui-interaction-spec.md', 'docs/quickstart.md', 'docs/tuning-guide.md', 'docs/system-architecture.md', 'scripts/e2e/gui-smoke.mjs'],
    ],
    [
      'impact-converge Step 5 条件 3 参照先',
      findUniqueLine(
        extractSection(skillText, '### Step 5: 収束判定（Convergence Check）', '## 記録義務'),
        '3. **対象チェックが最新状態で実測 pass**',
        'impact-converge Step 5',
      ),
      [
        '[`docs/l2-workflow.md`](../../../docs/l2-workflow.md)',
        `${sec}PR 作成 path 別自動チェック`,
        `${sec}実機検証 trigger 表`,
        '[`.agents/skills/gui-eval/SKILL.md`](../gui-eval/SKILL.md)',
        '[`docs/testing-guide.md`](../../../docs/testing-guide.md)',
        `${sec}GUI mutation testing`,
      ],
    ],
    [
      'l2-workflow 段階 5',
      findUniqueLine(
        extractSection(l2Text, '## 変更収束ワークフロー (#1236)', '## Issue ラベル運用'),
        '| 5. 収束判定 |',
        'l2-workflow 段階 5',
      ),
      ['gui-eval', 'gui-artifact-finalize-once', '報告直前ゲート'],
    ],
    [
      'l2-workflow 記録義務項目 2',
      findUniqueLine(
        extractSection(l2Text, '## 変更収束ワークフロー (#1236)', '## Issue ラベル運用'),
        '2. **収束時・未収束時・省略時の 1 行記録義務**',
        'l2-workflow 記録義務',
      ),
      ['未処理 <M> 件', '完了主張・PR 作成を禁止', '実機検証フォールバック'],
    ],
    [
      'AGENTS.md 変更収束ワークフロー行',
      findUniqueLine(
        extractSection(agentsText, '## 開発ワークフロー', '### レビュー指摘のトリアージ'),
        '- **変更収束ワークフロー（基本プロセス、#1236）**',
        'AGENTS.md 開発ワークフロー',
      ),
      ['未処理 <M> 件', '完了主張・PR 作成を禁止', '実機検証フォールバック'],
    ],
  ];

  for (const [label, line, tokens] of targets) {
    const missing = tokens.filter((token) => !line.includes(token));
    assert.deepEqual(missing, [], `${label} に必須語 ${JSON.stringify(missing)} が無い`);
    for (const token of tokens) {
      const broken = line.replace(token, '');
      assert.equal(broken.includes(token), false, `${label}: ${JSON.stringify(token)} を 1 箇所消しても検出できない`);
    }
  }
});

test('impact-converge requirements R-W1..R-W4 are pinned', () => {
  const expected = ['R-W1', 'R-W2', 'R-W3', 'R-W4'];
  const table = requirementTable(IMPACT_CONVERGE);
  const missing = expected.filter((id) => !table.has(id));
  assert.deepEqual(missing, [], `impact-converge の要求 ID が不足: ${JSON.stringify(missing)}`);
  for (const reqId of expected) {
    const tagged = firingLines(IMPACT_CONVERGE).filter((line) => tags(line).includes(reqId));
    assert.equal(tagged.length, 1, `impact-converge: ${reqId} の発火行が ${tagged.length} 行`);
  }
});

for (const [label, filePath, startMarker, endMarker, bullets] of CONVERGENCE_WORKFLOW_SECTIONS) {
  test(`change convergence section pinned: ${label}`, () => {
    const missing = missingConvergenceBullets(fs.readFileSync(filePath, 'utf8'), startMarker, endMarker, bullets);
    assert.deepEqual(missing, [], `${label} に必須箇条 ${JSON.stringify(missing)} が無い`);
  });

  test(`removing bullet or section is detected: ${label}`, () => {
    const lines = readLines(filePath);
    const start = lines.findIndex((line) => line.includes(startMarker));
    const end = lines.findIndex((line, idx) => idx > start && line.includes(endMarker));
    assert.ok(start >= 0 && end > start, `${label}: markers not found`);
    for (const bullet of bullets) {
      const sectionLines = lines.slice(start + 1, end).filter((line) => !line.trim().startsWith(bullet));
      const mutated = [...lines.slice(0, start + 1), ...sectionLines, ...lines.slice(end)].join('\n');
      assert.deepEqual(missingConvergenceBullets(mutated, startMarker, endMarker, bullets), [bullet], `${label}: ${bullet} を消しても検出できない`);
    }
    const emptied = [...lines.slice(0, start + 1), ...lines.slice(end)].join('\n');
    assert.deepEqual(missingConvergenceBullets(emptied, startMarker, endMarker, bullets), bullets, `${label}: 対象節を削除しても検出できない`);
  });
}

for (const name of ADOPTED_SUPERPOWERS_SKILLS) {
  test(`external superpowers skill is not vendored: ${name}`, () => {
    const skillDir = path.join(REPO_ROOT, '.agents', 'skills', name);
    assert.equal(fs.existsSync(skillDir), false, `${name} が .agents/skills/ に混入している`);
  });
}

test('source issue extraction SSoT is unified across skills and docs', () => {
  const enforceText = fs.readFileSync(ENFORCE_AC, 'utf8');
  assert.ok(enforceText.includes('## 元 issue の抽出定義'));
  assert.ok(enforceText.includes('元 issue なし（孤立 PR）'));
  assert.ok(enforceText.includes('FN') && enforceText.includes('ACN'));
  assert.equal(enforceText.includes('Fixes? #(\\d+)'), false);

  for (const [name, filePath] of [['review-pr', REVIEW_PR], ['close-issue', CLOSE_ISSUE], ['l2-workflow', L2_WORKFLOW]]) {
    const text = fs.readFileSync(filePath, 'utf8');
    assert.ok(text.includes('元 issue の抽出定義'), `${name} が SSoT を参照していない`);
    assert.equal(text.includes('grep -oE "#[0-9]+'), false, `${name} に旧抽出コマンドが残っている`);
    if (name !== 'close-issue') {
      assert.equal(text.includes("grep -oE '#[0-9]+'"), false, `${name} に旧抽出コマンドが残っている`);
    }
  }

  const closeBlocks = [...fs.readFileSync(CLOSE_ISSUE, 'utf8').matchAll(/```[^\n]*\n([\s\S]*?)```/g)].map((m) => m[1]);
  for (const block of closeBlocks) {
    assert.equal(block.includes("grep -oE '#[0-9]+'"), false, 'close-issue のコードブロックに旧抽出コマンドが残っている');
  }
});

test('source issue extraction command handles PR #1108 and edge cases', () => {
  const section = extractSection(fs.readFileSync(ENFORCE_AC, 'utf8'), '## 元 issue の抽出定義', '## 判定記号');
  const nodeMatch = /node -e '([^']+)'/.exec(section);
  const pyMatch = /python3 -c '([^']+)'/.exec(section);
  assert.ok(nodeMatch || pyMatch, 'enforce-acceptance-criteria に node -e または python3 -c 抽出コマンドが無い');

  const runExtract = (payload) => {
    const cmd = nodeMatch ? process.execPath : 'python3';
    const args = nodeMatch ? ['-e', nodeMatch[1]] : ['-c', pyMatch[1]];
    const proc = spawnSync(cmd, args, { input: JSON.stringify(payload), encoding: 'utf8' });
    assert.equal(proc.status, 0, proc.stderr);
    return proc.stdout.split(/\r?\n/).filter((line) => line.trim()).map((line) => Number.parseInt(line, 10));
  };

  const pr1108Body = [
    '## 修正内容',
    '',
    '| ID | 対象 | 備考 |',
    '| --- | --- | --- |',
    '| #1 | docs/a.md | 経緯 #1044 の整理 |',
    '| #2 | docs/b.md | 散文中の Refs #935 は元 issue でない |',
    '',
    '```markdown',
    'Refs #999',
    '```',
    '~~~text',
    'Refs #998',
    '~~~',
    '<!--',
    'Refs #888',
    '-->',
    '',
  ].join('\r\n');
  assert.deepEqual(runExtract({ closingIssuesReferences: [], body: pr1108Body }), []);
  assert.deepEqual(runExtract({ closingIssuesReferences: [], body: 'Refs #123\r\n' }), [123]);
  assert.deepEqual(runExtract({ closingIssuesReferences: [], body: 'refs: #123\nRefs: なし (issue なし)\n' }), [123]);
  assert.deepEqual(runExtract({ closingIssuesReferences: [], body: '- Refs #123 #456\n* Ref #10, #20\n' }), [10, 20, 123, 456]);
  assert.deepEqual(runExtract({ closingIssuesReferences: [], body: 'Refs #123 (旧 #1110, https://example.com#42)\n' }), [123]);
  assert.deepEqual(runExtract({ closingIssuesReferences: [], body: '    Refs #901\n\tRefs #904\n```text\nRefs #902\n````\n```text\nRefs #903\n' }), []);
  assert.deepEqual(runExtract({ closingIssuesReferences: [], body: '```html\n<!--\n```\nRefs #321\n<!-- comment -->\n' }), [321]);
  assert.deepEqual(runExtract({ closingIssuesReferences: [], body: 'Fixes #777\nCloses #888\n' }), []);
  assert.deepEqual(runExtract({ closingIssuesReferences: [{ number: 500 }], body: '説明\n\n- Refs #501\n' }), [500, 501]);
});

test('review skills unify status symbols and finding ID format', () => {
  const unifiedSymbols = '\u25CB / \u00D7 / partial / n-a';
  for (const [name, filePath] of [['enforce-acceptance-criteria', ENFORCE_AC], ['review-pr', REVIEW_PR]]) {
    const text = fs.readFileSync(filePath, 'utf8');
    assert.ok(text.includes('元 issue なし（孤立 PR）'), `${name} に統一孤立 PR 文言が無い`);
    assert.ok(text.includes(unifiedSymbols), `${name} の判定記号が 4 値に統一されていない`);
    assert.ok(text.includes('FN') && text.includes('F1'), `${name} に FN 記法が無い`);
    assert.ok(text.includes('AC1'), `${name} に ACN 記法が無い`);
  }
  for (const [name, filePath] of [['enforce-acceptance-criteria', ENFORCE_AC], ['review-pr', REVIEW_PR], ['close-issue', CLOSE_ISSUE]]) {
    assert.equal(fs.readFileSync(filePath, 'utf8').includes('部分的'), false, `${name} に廃止済みの判定語 \`部分的\` が残っている`);
  }
  assert.equal(fs.readFileSync(ENFORCE_AC, 'utf8').includes('\u2713'), false, 'enforce-acceptance-criteria に旧記号 U+2713 が残っている');
});
