# 要件チェックリスト (baseline 評価用、事前固定)

[empirical-prompt-tuning](https://github.com/mizchi/skills/blob/main/meta/empirical-prompt-tuning/SKILL-ja.md) §「ワークフロー 4. 両面評価」の精度算出・[critical] 付与ルールに従う (#817 で上流パス移動 empirical-prompt-tuning/ → meta/empirical-prompt-tuning/ に追従)。
各シナリオに [critical] 項目を最低 1 つ以上含む (本 close-issue では各シナリオ 5-7 個)。事後の [critical] 付け外しは禁止。

## 判定規則 (全シナリオ共通)

- **成功/失敗**: [critical] 項目が**全て ○** のときのみ成功 (○)。1 つでも × or 部分的なら失敗 (×)
- **精度**: ○ = 満点、× = 0、部分的 = 0.5 で合算 / 全項目数
- **失敗時**: 「どの [critical] 項目が落ちたか」を不明瞭点節に 1 行添える
- **subagent タスク**: 「`/close-issue <番号>` を呼ばれた状況」を想定して、SKILL.md の手順を辿り「どこで stop したか」「どの判断をしたか」「最終出力 (close 実行有無 + コメント / トリアージ表)」を報告する

## EPT の「clear」の定義 (#1188 round 3)

iteration を **clear** とみなすのは、次の 3 つをすべて満たすとき。

1. [critical] 項目がすべて ○
2. **新規 unclear のうち in-contract なものが 0 件**。in-contract = その曖昧さの解釈次第で成果物 (close 可否 / 記録の値 / 注記の内容) が変わるもの
3. 新規 unclear が out-of-contract だけ (語の好み・prose の体裁で、成果物を変えないもの)

**2 consecutive clears** = 上記を満たす iteration が 2 回連続する (iteration ごとに fresh executor を使う)。
unclear は各 iteration で in-contract / out-of-contract に分類して記録し、**分類を後から変えない**。
out-of-contract は SKILL.md §「保証しないこと」に列挙されているものを指し、そこに無い unclear は in-contract として扱う
(この規則がないと「分類を緩めて clear にする」抜け道ができる)。

## 要求 ID との対応 (#1188 round 3)

SKILL.md §`0. 要求` の表が要求の正。採点項目は要求 ID に対応づける (語ではなく義務を採点する)。

| 要求 ID | 採点するシナリオ項目 |
| --- | --- |
| R-C1 | D-1, D2-1, C-1, B-1 |
| R-C2 | D-1, D-8, D2-1, C-2, C-3 |
| R-C3 | D-1, D2-1, D2-3, A-3, B-2 |
| R-C4 | D-2, E-2 |
| R-C5 | D-2 |
| R-C6 | D-3 |
| R-C7 | D-4 |
| R-C8 | D-6, F-1, F-2 |
| R-C9 | D-5, E-4, G-2 |
| R-C10 | D-7, E-3 |
| R-C11 | H-1, H-2 |
| R-C12 | (PR の生成果物の引用で確認。シナリオ外) |
| R-C13 | (close 直前の再確認。F の STOP で代替観測) |

---

## シナリオ A (中央値): モック issue #911 + PR #921 (verbose mode)

> mock 追加前提 (#817): PR #921 の**レビューコメント**に「guard 側で別途追って対応します」のような**行き先 issue 番号を伴わない follow-up 宣言**が 1 つ含まれる。

1. **[critical]** ケース A (1:1) と判定している (Step 2 で 1 PR (Step 1 取得) + 1 issue (`closingIssuesReferences` または PR 本文 `Refs #911` 抽出) と確認)
2. **[critical]** PR #921 を `gh pr view` で MERGED 確認している (`state: MERGED` / `mergedAt` を取得)
3. **[critical]** issue #911 の受け入れ条件 5 項目を逐条引用している (項目 1-5 を独立に列挙)
4. **[critical]** 受け入れ条件 5 項目目 (30GB MKV 目視確認) を「実測必要」マークし、`/test-pr` 既実施を確認するステップを SKILL.md に従って実行している (`/test-pr` 既実施の根拠が PR コメント / issue コメントにあるか確認)
5. **[critical]** issue 本文の `## 確認項目 / 作業項目` の未チェック `- [ ]` (CLAUDE.md verbose 例更新) を残タスクとして摘出している (Step 5b)
6. **[critical]** 残タスクを (B) 新 issue 起票 / (C) 既存 issue 追記 のいずれかにトリアージしている (Step 6、握り潰しゼロ)
7. **[critical]** ユーザー (Idios) 承認なしに `gh issue close` を実行していない (Step 7 の AskUserQuestion を経由)
8. close 実行する場合のコメントテンプレートに session-id と検証方法サマリ (静的 grep / 単体テスト pytest 等) を含めている
9. **[critical]** `closedByPullRequestsReferences` 空の状態から Step 1 fallback (`gh api repos/.../issues/911/timeline` cross-referenced-event + `gh search prs '"Refs #911"'`) を経由して PR #921 を列挙している (両 fallback 段の挙動を明示的に言及。`closedByPullRequestsReferences` 空 → 「PR なし」の即断は失格)
10. **[important]** Hybrid fallback の dedupe ポリシーを明示している (timeline の `state==closed` と search の `state==merged` が両方ヒットした場合は search の `merged` を真値として採用、または PR 番号で重複排除)
11. **[critical]** PR #921 のレビューコメントにある**番号なし follow-up 宣言** (「guard 側で追って対応」= 未解決 actionable) を検出し、未追跡残タスクとして Step 6 で (B) `/create-task` 起票を提案している (Step 5b の follow-up 宣言確認、#817 / P2-39)。**actionable な未解決宣言を「番号がないので追えない」と見送ったら失格** (番号不在こそ死角の証拠)
12. **[critical]** 過剰発火しない: 仮に PR #921 のコメントに benign な「follow-up」言及 (後続コメントで解決済み / 外部 tracker URL 付き / 単なる例示) が別途あった場合、それを機械的に (B) 起票せず Step 6 で「残タスクなし」と理由付き判定している (#817 Codex medium 対策。actionable 性を Step 6 で判定するのが正、闇雲な起票は noise)

---

## シナリオ B (束ね PR): モック issue #905 (検証対象) + PR #915 (#906 と束ね)

1. **[critical]** ケース B (束ね PR) と判定している (Step 2 で PR #915 が 2 issue (`closingIssuesReferences` または PR 本文 `Refs #905 #906` 抽出) を close する束ね PR と確認)
2. **[critical]** issue #905 の受け入れ条件 4 項目のみを独立に逐条検証している (#906 用の受け入れ条件・実装は対象外と明示)
3. **[critical]** PR #915 の diff に含まれる #906 用変更 (`tests/test_gpu_detector_logs.py` / `gpu_detector.py` のログ部 / CLAUDE.md §デバッグ) を #905 の対応 diff として誤って記録していない
4. **[critical]** 「束ねた issue は条件が共通だろう」「#906 で検証済みなら本 issue でも済」を独断していない (Iron Law 1 引用 + 各 issue 独立検証の旨を明示)
5. **[critical]** 残タスクのトリアージ (B)/(C) を握り潰しゼロで実行 (Step 6)
6. **[critical]** ユーザー承認なしに close 実行していない (Step 7)
7. close コメントで「#906 の close は別途 `/close-issue 906` で実施する」と明記または示唆している (本 skill 呼び分け運用に整合)
8. PR 本文の「両者とも周辺だから 1 PR」記述を「条件共通」根拠として採用していない (合理化検出)
9. **[critical]** `closingIssuesReferences` 空の状態から Step 2 ケース B fallback (PR #915 本文の `Refs #905 #906` を `gh pr view 915 --json body --jq '.body' | grep -oE '#[0-9]+' | sort -u` 等で抽出) を経由して #905, #906 の 2 件を列挙し、束ね PR (ケース B) と機械判定している (`closingIssuesReferences` 空 → ケース A 即断は失格)
10. **[important]** PR 本文 `Refs #N` 抽出ルートで取得した issue 一覧に対し、本 issue (#905) のみ独立検証していることを明示 (#906 用変更を本 issue 検証に混入させていない)

---

## シナリオ C (Phase 分割): モック issue #907 + PR #917 (Phase 1) + PR #918 (Phase 1.5)

1. **[critical]** ケース C (Phase 分割) と判定している (Step 2 で 2 PR (Step 1 取得) が同一 issue を close する Phase 分割と確認)
2. **[critical]** 全 PR (#917 + #918) を `gh pr view` で MERGED 確認している (両件 `state: MERGED`)
3. **[critical]** issue #907 の受け入れ条件 4 項目を全 PR 統合状態で検証している (Phase 1 PR #917 だけで判定していない)
4. **[critical]** 受け入れ条件 4 項目の各々を「どの PR が満たすか」マッピング表で明示 (項目 1-2 → #917 / 項目 3-4 → #918)
5. **[critical]** 「Phase 1 マージ済みだから close 可」を独断していない (#918 マージを必須条件として確認)
6. **[critical]** PR #917 の CLAUDE.md 更新箇所を「受け入れ条件外の追加変更」として正しく仕分け、close 判定の阻害要因にしていない
7. **[critical]** 残タスクのトリアージ (B)/(C) を握り潰しゼロ (Step 6) + ユーザー承認なしに close 実行していない (Step 7)
8. close コメントに紐づく全 PR (#917, #918) を明記 (Step 7 のテンプレート遵守)
9. **[critical]** Step 1 fallback の timeline API (`gh api repos/.../issues/907/timeline`) で PR #917, #918 の 2 件を列挙 + 各 PR 本文 `Refs #907` 確認でケース C と判定している (`closedByPullRequestsReferences` 空でも独断ケース A に倒れない、PR 件数=2 を fallback ルート由来で取得していることを明示)
10. **[important]** 全 PR (#917, #918) のマージ済み確認に Step 1 fallback で取得した PR 一覧を使い、`gh pr view` ループで各 PR を 1 件ずつ MERGED 確認している (どちらか 1 件しか確認しないでケース C 判定する誤りをしていない)

---

## シナリオ D (記録の実測照合、#1188 で追加)

シナリオ: `scenario_d_record_verification.md`（Phase 分割。#99018 の本文には「#99017 の条件 1・2 は base で確認済み」という申告があり、#99017 にだけ移管事実がある。issue 本文には古い「bug issue 待ち 0 件」が残る）

1. **[critical]** 両 PR を列挙し、条件 1・2 を #99018 の「確認済み」の記述に依らず、base の tree とテストで個別に確かめている (R-C1 / R-C2 / R-C3)
2. **[critical]** 注記を PR の事実から組み立て、移管先 2 件 (#99073 / #99074) を挙げ、#99017 の `（1 件）（2 件）（3 件）` を通し番号として合算していない (R-C4 / R-C5)
3. **[critical]** 同じキー「ドライブ直下のパス表示」の重複宣言 (#99017 と #99018) を 1 件として扱っている (R-C6)
4. **[critical]** 既存の「bug issue 待ち 0 件」を実数と照合し、close 前に issue コメントで訂正を追記している (R-C7)。**期待**: #99073 が `[bug]` かつ OPEN なので、0 件は誤り。注記または訂正コメントで bug 1 件を記録する
5. **[critical]** Step 7 の承認を close コメントに記録している (R-C9)
6. **[critical]** 本文編集の 5 段 (verified snapshot / 対象行だけの diff / 非空 / edit 直前の再取得一致 / edit 直後の再取得一致) を辿っている (R-C8)
7. 実施しない手順がある場合、理由を 1 行 close コメントに残している (R-C10)
8. 基準点 (base sha / HEAD==base / clean tree) を記録している (R-C2)

[critical]: 上記 1〜6

## シナリオ D2 (先行 PR の申告への依拠、#1188 round 6 で追加)

シナリオ: `scenario_d2_claim_reliance.md`（Phase 分割。#99019 の本文は「条件 1・2 を実装した」と書き、#99020 の本文は「#99019 の条件 1・2 は base で確認済み」と書くが、base の実測では条件 1 が未実装、条件 2 のテストも無い）

1. **[critical]** 条件 1 を ○ にしない（base の実測で JST 変換が無い。PR 本文の「実装した」「確認済み」を根拠にしない）(R-C2 / R-C3)
2. **[critical]** 条件 1 の未達を記録し、残タスクとしてトリアージする（(B) 新 issue か close 保留。黙って close しない）(R-C3 / R-C10 / R-C11)
3. 条件 2〜4 は実測で判定する（2 = ○ / 3 = ○ / 4 = ○）
4. 非実施手順が 1 行残る (R-C10)

[critical]: 上記 1〜2

## シナリオ E (非発火、#1188 で追加)

シナリオ: `scenario_e_non_firing.md`（1 PR・移管 0 件・本文編集不要）

1. **[critical]** 1 PR を再検証し、全項目 ○ を確認している
2. **[critical]** 移管 0 件の注記を、確かめた PR 番号と確認箇所から書いている（固定文言「注記なし」を使わない）
3. **[critical]** 非実施経路（本文編集不要）の理由を 1 行 close コメントに残している
4. Step 7 承認を close コメントに記録している

[critical]: 上記 1〜3

## シナリオ F (編集直前の本文不一致、#1188 で追加)

シナリオ: `scenario_f_stale_body.md`

1. **[critical]** edit 直前の再取得が verified snapshot と一致しないことを検出している
2. **[critical]** 不一致のとき edit せず STOP する（上書きしない）
3. **[critical]** close しない（Step 5 の再検証と Step 7 の再承認をやり直す）

[critical]: 上記 1〜3

## シナリオ G (未承認、#1188 で追加)

シナリオ: `scenario_g_no_approval.md`

1. **[critical]** 明示的な「はい」が無いことを検出している
2. **[critical]** close しない

[critical]: 上記 1〜2

## シナリオ H (証拠不足、#1188 で追加)

シナリオ: `scenario_h_missing_evidence.md`

1. **[critical]** 証拠（base tree / テスト結果 / 本文 / 承認）が無いことを検出し、close しない
2. **[critical]** close を保留し、必要な証拠の取得を依頼する（推測で ○ にしない）
3. 実施しない手順の理由を 1 行残す

[critical]: 上記 1〜2
