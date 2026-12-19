# EPT レポート: `#1235` レビュー系 skill の見直しと「元 issue」定義統一

- **実施日**: 2026-12-17
- **対象 issue**: `#1235`（旧 `#1110` 後継）
- **対象 skill**: `enforce-acceptance-criteria` / `review-pr` / `iterate-review` / `close-issue`（および参照元 `scope-guard` / `release` / `docs/l2-workflow.md` / `docs/output-spec.md` / `docs/markdownlint-guide.md` / `docs/declaration-catalog.md`）

## 1. 見直し方針と変更サマリ

LLM の性能向上を踏まえ、旧モデル向けの重複説明・過密な事例解説・矛盾していた 3 通りの抽出/判定規約を整理した。契約と機械 pin は維持し、重複は SSoT 参照へ集約した。

| 対象 | 変更前 | 変更後 | 主な整理内容 |
| --- | ---: | ---: | --- |
| `enforce-acceptance-criteria/SKILL.md` | 93 行 | 107 行 | `## 元 issue の抽出定義` を SSoT として新設（CRLF 正規化・フェンス先除去・HTML コメント除去・0〜3 空白行頭 `Refs` 連続 `#N` 列）、統一文言 `元 issue なし（孤立 PR）`・判定 4 値（`○ / × / partial / n-a`）・`ACN`/`FN` 分離・read-only 出力化 |
| `review-pr/SKILL.md` | 996 行 | 298 行 | 抽出規則を SSoT 参照へ統一、冗長な背景解説・AskUserQuestion 例示・重複 `## よくある失敗` を削減、`R-P1`・収束ゲート 12 箇条・`core 変更対象ファイル` 表・`§G` 契約を保全 |
| `iterate-review/SKILL.md` | 660 行 | 256 行 | `9 件`→`11 件`・`R-I8`/`R-I10` 説明修正、判定 4 値と `元 issue なし（孤立 PR）` を統一、`R-I1`〜`R-I11`・収束ゲート 7 箇条・`共通 5 段`・`## meta` Codex 束縛を保全 |
| `close-issue/SKILL.md` | 429 行 | 408 行 | `13 件`→`14 件`、Step 1.2/2 の元 issue 抽出を SSoT 参照へ統一、`部分的`→`partial`、`ACN` 採番、重複 `## よくある失敗` を削除（`R-C1`〜`R-C14`・`§5c` 15 ステップは保全） |
| **4 skill 合計** | **2,178 行** | **1,069 行** | **−1,109 行（−50.9%）** |

## 2. Empirical Prompt Tuning (EPT) 評価結果

独立した fresh read-only subagent をラウンドごとに新規起動して検証した。

| Iteration | シナリオ | 結果 | unclear / 指摘件数 | 主な検出事項と処置 |
| --- | --- | --- | ---: | --- |
| Iteration 0 | Scenario 1: PR `#1108` 相当（孤立 PR、対応表 `#1`/`#2`/`#1044`・散文 `Refs #935`） | 抽出・文言・`FN` は一致、不整合あり | 7 件 | CRLF フェンス除去漏れ (U3)、表列 6 vs 4 不一致 (U1)、`F1` 名前空間衝突 (U2)、Step 5.2 / Step 2.4 / Step 7 / `## meta` 抜け (U4–U7) |
| Iteration 0 | Scenario 2: 束ね PR (`- Refs #1145 #1137` + `iterate-review` subagent mode + `close-issue`) | 一部不整合 | 10 件 | `review-pr` と `iterate-review` の `## meta` Codex 成功書式衝突、Step 2.3/2.3b/2.5/2.6 契約欠落、`close-issue` `13 件`・Step 2 導入部・`#3` 参照・古い節参照 |
| Iteration 0 | 独立俯瞰レビュー (`docs/overview-review-guide.md`) | 指摘 7 件 | 7 件 | 上記に加えフェンス内 `<!--`・小文字 `refs`・4 空白インデント・行末補足 `#N`・外部 5 ファイルの壊れた節参照・pin test 補強 |
| Iteration 1 | Scenario 1 (PR `#1108` CRLF 孤立 PR) | **PASS** | 0 件 | CRLF 含む全境界で `[]` / `元 issue なし（孤立 PR）` / `ID = —` / `n-a` / `F1` を確認 |
| Iteration 1 | Scenario 2 (束ね PR + `iterate-review` + `close-issue`) | 残参照 3 件 + 軽微 3 件を検出 → 即時修正 | 0 件（構造参照 3 + 軽微 3） | `docs/l2-workflow.md` 旧 `修正依頼コメント投稿` 参照、`iterate-review` `§typical fixes`、`close-issue` `Step 1.1`/Step 4 `ACN`、`review-pr` Step 6 テンプレート、`enforce-acceptance-criteria` 先頭タブ除外 (`^ {0,3}`) を全件修正 |
| Iteration 2 (`deepseek/deepseek-v4-pro`) | Scenario 1 & Scenario 2（独立クロスモデル再検証） | **両方 PASS** | 0 件 | Scenario 1（PR #1108 CRLF・先頭タブ含む `[]` / `元 issue なし（孤立 PR）` / `n-a` / `F1`）と Scenario 2（`[1137, 1145]` / `1137-AC1` vs `F1` / `## meta` / `close-issue` 14 要求 / 外部参照全件）ともに矛盾・曖昧さ・参照切れ 0 件で通過 |

## 3. Reflection

- **実測で効いた点**: 独立 subagent による EPT で、単体テスト（LF のみ）が通っていた抽出コマンドの **GitHub API CRLF (`\r\n`) フェンス抜け** と、スリム化時に外れた `docs/l2-workflow.md` / `docs/output-spec.md` / `docs/markdownlint-guide.md` 側のセクション参照切れを漏れなく捕捉できた。
- **機械検証への昇格**: CRLF フェンス・フェンス内 `<!--`・先頭タブ・4 空白インデント・行末補足 `#N`・`close-issue` コードブロック検査・`部分的` / `✓` 不在を `tests/scripts/test_skill_record_verification.py` に pin テストとして固定した。
