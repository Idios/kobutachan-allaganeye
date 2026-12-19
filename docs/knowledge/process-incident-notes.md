# 開発プロセスの事故・経緯メモ

規則の本文は `AGENTS.md` / `docs/l2-workflow.md` が正である。ここには、圧縮前の規則に付いていた過去 PR の事故・経緯の記録を残す。規則の 1 文は本文を参照すること。

## レビュー収束・差分検証

- **PR #627 Round 4（base 取り込みで機能 regression）**: base `develop-0.2.0` が別 PR で `_build_metadata_payload(detection_started_at, detection_completed_at)` の引数追加を含んでいた。PR #627 は merge conflict 解消時にこの引数追加を取り込み忘れたが、test fixture / schema / 実装が内部整合性で揃っていたため CI 全 8 ジョブが pass した。この事例が、CI green と機能 regression を別軸で扱う base / head の同ファイル grep 対比の根拠である。
- **PR #1229（収束ゲート導入の根拠）**: Codex の diff レビューが 0 件 + CI green を「収束」と誤認し、指摘修正を回したのに再現条件・副作用・docs 同期・指摘 ID の振り分けが漏れて 2 巡した。
- **PR #1229 の ae-eval3（修正が新しい退行を生んだ）**: 指摘 R1–R7 の修正が新しい major 4 件を生んだ（手動範囲で rank が悪化 / 上位 N 表示の範囲と書き出しの不一致 / 上位 N で表示外の行を理由に［切り抜く］が無効 / explorer に `/` 区切りを渡して「ドキュメント」が開く）。既存テストが旧の不変条件を回帰テストとして持つとは限らないため、差分実測・層間一致・OS 実挙動・修正後の最終 diff への Codex review を必須にした。
- **#1093（reword の再生産）**: 前ラウンドの修正文そのものへの指摘が、過大記述 → 過少記述 → symbol 名の誤りと 3 ラウンド連続した。この事例が、reword より削除 / SSoT へのポインタ化を優先する根拠である。

## destructive write boundary

- **#930（`--name-pattern` の path 脱出）**: `--name-pattern` の値が `-o` の外へ脱出し、原本 MP4 を exit 0 + `[OK]` のまま不可逆に破壊しうる欠陥が、plan → subagent → review → Codex adversarial-review の各層をすべて通過した。当時の skill に「security」「外部入力」という抽象語の観点は既に存在したが、5 層のレビューが不可逆データ損失を 1 件も検出できなかった。検出力は具体列挙（外部入力境界と不可逆操作の対応ペア）にのみ宿る、というのが本チェックリストの根拠である。
- **#930 手動ゲートの観測記録漏れ**: export 実機確認中に「出力パスの表示がおかしい」という異常が実際に観測されていたが、「export 自体は正常に完走した」を根拠にゲートは pass と記録され、異常は別件として切り離された。後にパス処理を全経路 audit したところ、同じ根からデータ損失を含む blocker が 3 件見つかった。この事例が、観測した異常を主目的の成否と別軸で記録する根拠である。

## 用語 sweep・ドキュメント参照

- **PR #1051 Round 4/5**: 用語 sweep を「まとめて置換」したが、shell script と versioning doc の残存をラウンドごとに個別回収する形になった。この事例が、旧用語リスト更新 → 実 tree で red 確認 → sweep → CI green の順序を規約にした根拠である。
- **PR #597 / PR #667（節参照の破綻）**: 節構造を再編した際に「相互参照は破綻していない」と報告したが、別 skill が旧見出しを参照したまま残っていた。merge で取り込んだ（自分が書いていない）skill / doc の pre-existing 参照も対象。`§「<名前>」` の grep だけでは content-level の inner reference が拾えないため、移動した概念ラベルも grep する。
- **PR #784**: partial-string match 許容（見出し末尾の注釈を除いた本体名で一致判定）を明文化した。

## 変更収束・スコープ・subagent

- **#918 / #912 / #910 / #658 / #876 / #934（3 点セット集約の根拠）**: 6 件の issue が「新ガードは発火実証まで」という同一の規律を別々に書いていたため、規約・ガード導入の 3 点セットへ集約した。
- **PR #819 R4→R5（red 実証の実例）**: `pytest` 9 では `addopts` 内の `--strict-markers` が silent no-op になり、ini option `strict_markers = true` が正だった。「追加した」だけでは動作証拠にならない。
- **PR #746（brainstorming sweep の漏れ）**: dangling 参照の sweep 範囲を brainstorming で 3 箇所と確定したが、実装中の scan で 2 file 追加 discovery が発生し、承認を再取得して Phase D で修正した。この事例が Q1 の前に repo-wide grep を実行する規約の根拠である。
- **PR #746 Phase C（subagent の独断 fix）**: scan を dispatch した subagent が dangling 参照を独断で fix commit し、別 file の 4 件は out-of-scope と判定した。fix-vs-flag の境界判断は controller が行う。prompt の Stop conditions と self-confirm を必須にした。
- **PR #741（orphan commit）**: subagent が detached HEAD 上で commit し、Task 5 の docs commit が parent = old base の orphan になった。final reviewer の head claim と PR 実 head の食い違いで発覚し、cherry-pick で再生成した。controller が到達性を確認する。
- **#732（scope 拡大選択肢の提示）**: subagent reviewer が scope 外と判定した finding に「本 PR 内修正」を選択肢として追加しない。recommendation を第一候補に置く。

## テスト・計測・依存

- **#967（validate-checklist の実測）**: 2026-08-08 時点の直近 merged PR 200 本（#585〜#972）を renderer 突合した結果、`Self-Test Report` 節ありは 155/200、`## 受け入れ条件` の完全一致 heading ありは 16/200、節内 checkbox 最小件数は 1、fail-closed で red になる本文は 54/200（すべて 2026-05-18 以前）だった。この数値は renderer（`gh api markdown` の incomplete task 個数）と突き合わせて計測した記録である。
- **#649 → #651 → #703 → #721（外部依存の hotfix 連発）**: get-pip.py の SHA pin、versioned tag URL、BtbN monthly snapshot を順に直した。daily snapshot の retention 14 日や master の breaking change が DL URL に影響する。
- **#916（Python 依存の解決ずれ）**: `opencv-python-headless>=4.8`（上限なし）が CI と配布物で 5.x に解決される一方、検出精度の bit-exact baseline は 4.13.0 でしか検証されていなかった。`rich` も上限なし transitive で 15 系へ上がり、pin 形の test を CI で常に真（false-green）にした。
- **PR #930 以前の検出制限の経緯**: 旧 ffmpeg `fps` filter 経路は version 依存で output PTS と実フレーム内容に最大 ~1.1s のオフセットを生じたため、`select='not(mod(n,N))'` + dual seek（frame-index ベース）へ置き換え、v0.3.0 の rollback env var も撤去した。
- **音声昇格の凍結継続（#865）**: 「解凍 / 撤去 / 凍結継続」の 3 択を比較し、実行時コストはゼロで撤去は CLI 表面と scipy 依存を落とす破壊的変更になるため凍結継続を選んだ。再評価の期日は設けない。解凍時の検討材料は `allaganeye/audio/__init__.py` に集約してある。
- **post-match trailing の非破壊化（#805）**: 旧実装の不可逆削除を `post_match: true` フラグ付与へ置き換えた。scorebar FN 環境で実試合の trailing を silent に削除しうるリスクを構造的に消した。
