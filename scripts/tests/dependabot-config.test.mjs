import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const CONFIG_PATH = path.join(REPO_ROOT, '.github', 'dependabot.yml');
const WORKFLOW_PATH = path.join(REPO_ROOT, '.github', 'workflows', 'security-audit.yml');
const PROTECTED = new Set(['main', 'master']);
const DEV_PREFIX = 'develop-';
const SCHEDULE_JOBS = ['cargo-audit', 'npm-audit', 'osv-scanner'];
const TARGET_REF_RE = /github\.event_name\s*==\s*'schedule'\s*&&\s*'(\[[^\]]*\])'/;

function stripYamlComment(line) {
  let quote = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (quote !== null) {
      if (ch === '\\' && quote === '"') i += 1;
      else if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === '#' && (i === 0 || /\s/.test(line[i - 1]))) {
      return line.slice(0, i);
    }
  }
  return line;
}

function unquoteYamlScalar(raw) {
  const value = raw.trim();
  if (
    value.length >= 2
    && ((value.startsWith('"') && value.endsWith('"')) || (value.startsWith("'") && value.endsWith("'")))
  ) {
    return value.slice(1, -1);
  }
  return value;
}

function parseDependabotUpdates(text) {
  const lines = text.split(/\r?\n/);
  const updates = [];
  let inUpdates = false;
  let current = null;
  for (const rawLine of lines) {
    const line = stripYamlComment(rawLine);
    if (!line.trim()) continue;
    if (/^updates:\s*$/.test(line)) {
      inUpdates = true;
      continue;
    }
    if (!inUpdates) continue;
    if (!line.startsWith(' ')) break;

    const itemMatch = /^  -\s+([A-Za-z0-9_-]+):\s*(.*)$/.exec(line);
    if (itemMatch) {
      current = { [itemMatch[1]]: unquoteYamlScalar(itemMatch[2]) };
      updates.push(current);
      continue;
    }
    const fieldMatch = /^    ([A-Za-z0-9_-]+):\s*(.*)$/.exec(line);
    if (fieldMatch && current !== null) {
      current[fieldMatch[1]] = unquoteYamlScalar(fieldMatch[2]);
    }
  }
  return updates;
}

function extractJobBlock(text, jobName) {
  const lines = text.split(/\r?\n/);
  let inJobs = false;
  let start = -1;
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (line === 'jobs:') {
      inJobs = true;
      continue;
    }
    if (!inJobs) continue;
    if (line.length > 0 && !line.startsWith(' ')) {
      if (start !== -1) return lines.slice(start, i);
      break;
    }
    const jobMatch = /^  ([A-Za-z0-9_-]+):\s*$/.exec(line);
    if (jobMatch) {
      if (start !== -1) return lines.slice(start, i);
      if (jobMatch[1] === jobName) start = i;
    }
  }
  return start !== -1 ? lines.slice(start) : null;
}

function firstCheckoutHasTargetRef(jobLines) {
  const cleaned = jobLines.map((l) => stripYamlComment(l));
  for (let i = 0; i < cleaned.length; i += 1) {
    const usesMatch = /^(\s*)(?:-\s+)?uses:\s*['"]?actions\/checkout@/.exec(cleaned[i]);
    if (!usesMatch) continue;
    const stepBaseIndent = cleaned[i].indexOf('- ') >= 0
      ? cleaned[i].indexOf('- ')
      : usesMatch[1].length - 2;
    let inWith = false;
    let withIndent = -1;
    for (let j = i + 1; j < cleaned.length; j += 1) {
      const line = cleaned[j];
      if (!line.trim()) continue;
      const indent = line.length - line.trimStart().length;
      if (indent <= stepBaseIndent) break;
      if (inWith) {
        if (indent <= withIndent) {
          inWith = false;
        } else {
          const refMatch = /^\s+ref:\s*(.+)$/.exec(line);
          if (refMatch) return unquoteYamlScalar(refMatch[1]) === '${{ matrix.target_ref }}';
        }
      }
      if (/^\s+with:\s*$/.test(line)) {
        inWith = true;
        withIndent = indent;
      }
    }
    return false;
  }
  return false;
}

function loadUpdates() {
  return parseDependabotUpdates(fs.readFileSync(CONFIG_PATH, 'utf8'));
}

test('dependabot updates is not empty', () => {
  assert.ok(loadUpdates().length > 0, 'dependabot.yml に updates が無い');
});

test('every ecosystem targets a develop-* branch and never a protected branch', () => {
  const problems = [];
  for (const entry of loadUpdates()) {
    const ecosystem = entry['package-ecosystem'] ?? '<unknown>';
    const target = entry['target-branch'];
    if (target === undefined || target === '') {
      problems.push(`${ecosystem}: target-branch が無い (既定ブランチ main に出る)`);
    } else if (PROTECTED.has(String(target))) {
      problems.push(`${ecosystem}: target-branch が保護ブランチを指している: ${target}`);
    } else if (!String(target).startsWith(DEV_PREFIX)) {
      problems.push(`${ecosystem}: target-branch が develop-* でない: ${target}`);
    }
  }
  assert.deepEqual(problems, [], problems.join('\n'));
});

test('cargo ecosystem is configured at repo root', () => {
  const cargoEntries = loadUpdates().filter(
    (entry) => entry['package-ecosystem'] === 'cargo' && entry.directory === '/',
  );
  assert.ok(cargoEntries.length > 0, 'dependabot.yml に / の cargo ecosystem が無い');
});

test('pip ecosystem and pip-audit job are retired', () => {
  const pipEntries = loadUpdates().filter((entry) => entry['package-ecosystem'] === 'pip');
  assert.equal(pipEntries.length, 0, 'dependabot.yml に pip ecosystem が残存している');
  const workflowText = fs.readFileSync(WORKFLOW_PATH, 'utf8');
  assert.equal(extractJobBlock(workflowText, 'pip-audit'), null, 'security-audit.yml に pip-audit job が残存している');
});

test('security-audit.yml schedule matrix tracks main and every dependabot target-branch', () => {
  const dependabotTargets = loadUpdates()
    .map((entry) => entry['target-branch'])
    .filter((target) => target !== undefined && target !== '');
  const expectedRefs = new Set(['main', ...dependabotTargets]);
  const workflowText = fs.readFileSync(WORKFLOW_PATH, 'utf8');

  const problems = [];
  for (const jobName of SCHEDULE_JOBS) {
    const jobLines = extractJobBlock(workflowText, jobName);
    if (jobLines === null) {
      problems.push(`${jobName}: job が security-audit.yml に無い`);
      continue;
    }
    const targetRefLine = jobLines.find((line) => /^\s+target_ref:\s*/.test(stripYamlComment(line))) ?? '';
    const match = TARGET_REF_RE.exec(targetRefLine);
    if (!match) {
      problems.push(`${jobName}: strategy.matrix.target_ref の schedule 配列が読めない: ${JSON.stringify(targetRefLine)}`);
      continue;
    }
    const refs = new Set(JSON.parse(match[1]));
    const missing = [...expectedRefs].filter((ref) => !refs.has(ref)).sort();
    if (missing.length > 0) {
      problems.push(`${jobName}: schedule target_ref に不足がある: ${JSON.stringify(missing)}`);
    }
    if (!firstCheckoutHasTargetRef(jobLines)) {
      problems.push(`${jobName}: Checkout step が ref: \${{ matrix.target_ref }} を指定していない`);
    }
  }
  assert.deepEqual(problems, [], problems.join('\n'));
});
