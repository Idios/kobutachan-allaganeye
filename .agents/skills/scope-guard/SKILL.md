---
name: scope-guard
description: 実装中の無計画な「ついで直し」（スコープ逸脱）を検知し、計画文書へ立ち戻って記録した直接の波及拡大（`impact-converge` 準拠）と切り分けたうえで、無関係な逸脱を (a) 別 issue 起票 / (b) revert / (c) スコープ拡大 / (d) Phase 分割 のユーザー判断へ回す。Iron Law 3 の執行機構。
---

> Iron Law 3 (`AGENTS.md`) および変更収束ワークフロー（[`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §変更収束ワークフロー）の手順実装。詳細な背景・条文は `AGENTS.md` §Iron Law を参照。

## 呼び出しタイミング

- **実装中**: 着手 issue の範囲外変更、または計画文書に未記載の波及先を触る必要が生じた瞬間
- **PR 作成直前**: `git diff --stat` と `scripts/check-scope.mjs` で変更範囲を確認する際に必ず実行
- **単独呼び出し**: `scope-guard` で任意のタイミングでチェック

## 手順 (Gate Function)

### Step 1: 現在の issue スコープと計画文書を特定

```bash
# 着手している issue の本文からスコープ記述を抽出
gh issue view <ISSUE番号> --json title,body | node -e 'const d=JSON.parse(require("fs").readFileSync(0,"utf8"));console.log(d.title);console.log((d.body||"").slice(0,500));'

# issue の「## 確認項目 / 作業項目」or 「## 修正対象」セクション、および対応する計画文書 (docs/superpowers/plans/ または軽量変更メモ) を確認
```

もし着手 issue が不明 (作業ブランチ名に番号が無い等) なら、ユーザーに確認:

```text
AskUserQuestion: 現在の作業ブランチはどの issue に対応しますか？
```

### Step 2: 変更範囲の確認

現行 develop ブランチを特定してから実行:

```bash
# 現行 develop ブランチを特定（origin の develop-* から最新版を選択）
DEVELOP_BRANCH=$(git branch -r | grep -E 'origin/develop-[0-9]+' | sed 's|.*origin/||' | sort -V | tail -1)
echo "base: $DEVELOP_BRANCH"  # 例: develop-0.4.0

# 変更範囲と multi-scope 判定を確認
git diff --stat "origin/$DEVELOP_BRANCH"...HEAD
git diff "origin/$DEVELOP_BRANCH"...HEAD --name-only
node scripts/check-scope.mjs --base "origin/$DEVELOP_BRANCH"
```

ブランチ特定が不明瞭な場合は `AskUserQuestion` でユーザー確認。

変更ファイル一覧を issue スコープ・計画文書（または軽量変更メモ）と照合:

| 変更ファイル | 目的 | 区分 | 判定 |
| --- | --- | --- | --- |
| (ファイル 1) | 当初スコープ内の実装・テスト | issue スコープ内 | 続行可 |
| (ファイル 2) | 影響確認・テスト・レビューで判明した直接の波及先で、計画文書（波及ログ）へ記録済み | 文書化済みの波及拡大 (`impact-converge`) | 正当な拡大として続行可（ただし実質対象ファイル数 >30 / 実質追加行数 >1000 時は Step 3 (d) を検討） |
| (ファイル 3) | 直接の波及先だが計画文書へ未記録 | 未記録の波及 | 一旦停止し、計画文書へ立ち戻って影響範囲と検証方法を追記してから続行 (`impact-converge`) |
| (ファイル 4) | 当該変更と因果関係のない改善・別課題（「ついで直し」） | 無計画なスコープ逸脱 | Iron Law 3 違反、Step 3 へ |

### Step 3: 逸脱検知時の対応

**無計画なスコープ逸脱（または大規模化・別レイヤー独立設計を伴う拡大）が 1 件でもあれば、以下を実行**:

1. `AskUserQuestion` でユーザーに方針確認:
   - **(a) 別 issue として起票**: 変更を revert せず、同 commit 内で但し書き、新 issue を起票して親 issue にリンク
   - **(b) 今すぐ revert**: `git reset <sha> -- <逸脱ファイル>` で変更を退避し、別ブランチで後日対応
   - **(c) スコープ拡大を認める**: 計画文書・元 issue の scope を更新し、変更を正当化 (ユーザー判断必須)
   - **(d) Phase 分割で別 PR に分ける** (大規模 refactor 案件、#L-γ A1): 実質対象ファイル数 > 30 または実質追加行数 > 1,000（テスト・生成物・台帳・計画/アーカイブ文書および削除行を除く）を超える場合の選択肢として [`docs/refactor-pattern.md`](../../../docs/refactor-pattern.md) §4 判定基準を引いて Phase 設計 spec を起票。実例: AppError migration (#663 → #689 → #714/716/725/730/733 → #745 → #746、`docs/refactor-pattern.md §3 Reference`)

2. 上記いずれかを実行、**独断で (a)/(b)/(c)/(d) を選ばない**

**フロー**: (b) revert を選択した場合は本スキル終了（作業ブランチから逸脱変更が消えたため Step 4 不要）。(a)/(c)/(d) を選択した場合は Step 4 に進み PR 本文への記載事項を確認する。

### Codex commit 検査範囲 (C4、`codex rescue` 経由の commit を含める)

`codex rescue` が `--write` で commit を作った場合、scope 外の独断 fix がないか本 skill が検査する:

```bash
git log --author='codex\|Codex' --oneline -10
```

該当 commit があれば Step 2 の変更範囲確認に含める。Codex の独断 fix も Iron Law 3 の対象であり、本 skill の (a)/(b)/(c)/(d) 4 択を経由させる。詳細は `AGENTS.md` §Codex 運用 §rescue を参照。

### Step 4: PR 作成前の最終確認

PR 作成直前に以下を PR 本文に明記:

- 着手 issue 番号
- 変更ファイル一覧と各々の目的
- 波及による拡大がある場合、計画文書（または軽量変更メモ）の該当記録と `計画・波及収束:` 行（`impact-converge`）
- 無関係なスコープ外変更を別 issue 化した場合、その理由と対応した子 issue 番号

## Red Flags (以下の思考が浮かんだら STOP)

| 浮かんだ思考 | 現実 | 取るべき行動 |
| --- | --- | --- |
| 「ついでに直しておこう」 | 因果関係のない改善は Iron Law 3 違反 | 止まって新 issue 起票または revert |
| 「軽微な修正だから記録なしで入れてよい」 | 直接の波及でも無記録修正は追跡を壊す | 計画文書へ立ち戻って追記（無関係なら別 issue） |
| 「元 issue の範囲を黙って広げれば済む」 | 無記録な拡大・大規模拡大は承認または文書化が必要 | 直接の波及は計画文書へ記録、無関係・大規模はユーザー確認 |
| 「分ける方が面倒」 | 大規模な無関係混入は #367 系の事故を招く | 別 PR / Phase に分ける |
| 「前から気になってたから直す」 | 今回の変更の波及ではなく別課題 | 新 issue 起票 |

## 許容される同 PR 拡大: 文書化された直接の波及 (`impact-converge` 準拠)

以下はいずれも「影響確認・テスト・レビューで判明した直接の波及先」として、**計画文書（または最小 5 行の軽量変更メモ）へ立ち戻って影響範囲と検証方法を記録したうえで** 同 PR 内で修正・収束させることを許容する（PR 本文に `計画・波及収束:` 行を明記）:

- **コード・テスト・同種バグの波及**: 呼び出し元、CLI/GUI や Python/Rust の対になる実装、失敗した既存テスト、根本原因調査で判明した同種パターンの類似箇所
- **コード変更 PR で発見した、コードと矛盾するドキュメント・ヘルプ・CHANGELOG**: 同 PR で修正（整合性維持のため）
- **doc / スキル変更 PR で発見した、CI 設定 (`.github/workflows/`)・機械ガード (`scripts/check-*.mjs` / `scripts/tests/`)・コード側参照との矛盾**: 同 PR で修正

**大規模化・別レイヤー独立設計への切り分け目安** (`review-pr/SKILL.md` §Step 5b の (A)/(B) 判定基準と同じ基準):

- **同 PR で波及収束する目安**: 直接の波及先（呼び出し元・テスト・CI・機械ガード・関連 doc・同種バグ横展開）で、単一 PR として受け入れ条件検証が破綻しない範囲
- **別 issue / Phase 分割へ回す目安**: 実質対象ファイル数 `> 30` または実質追加行数 `> 1,000`（テスト・生成物・台帳・計画/アーカイブ文書および削除行を除く）を超える大規模変更 / 別レイヤーの独立設計（1 セッション超）が必要 / 既存長時間テスト（GPU / 音声統合 30 分超）を新たに巻き込む別担当領域
- 判断に迷う場合は `AskUserQuestion` でユーザー (Idios) 判断に回す

今回の変更と因果関係のないドキュメント更新（無関係な説明追加・別箇所の掃除等）は別 PR で行う。

## 参考

- `docs/l2-workflow.md` §「変更収束ワークフロー」
- `docs/l2-workflow.md` §「ルールと強制メカニズム」
- `docs/issue-policy.md` §「path↔scope 対応表」
- #367 — 関連する受け入れ条件チェック (`enforce-acceptance-criteria` skill)
- #1236 — 変更収束ワークフロー (`impact-converge` skill) と波及拡大境界の明文化
