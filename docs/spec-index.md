# 設計 spec 索引（履歴）と公開 doc の対応

`docs/superpowers/specs/` の dated spec は**設計経緯の記録**であり、公開契約の正ではない。利用者・メンテナが参照すべき決定事項は公開 doc (`docs/*.md`) に引き継ぎ、spec は履歴参照に留める (#1045)。

- **正は公開 doc**。spec と公開 doc が食い違ったら公開 doc を直すのではなく、どちらが現行かを確認して片方を更新する
- 新しい spec を書いたら、公開 doc へ引き継ぐ必要があるかを判断し、必要なら本表に 1 行足す
- 本表に載らない spec は、開発プロセス・時点記録・PoC レポートであり、公開 doc の契約を持たない

## 公開 doc に移行済みの決定

| spec | 公開 doc の移行先（契約の正） |
| --- | --- |
| [`2026-05-08-l2-appError-migration-completion-design.md`](superpowers/specs/2026-05-08-l2-appError-migration-completion-design.md) | [ui-interaction-spec.md](ui-interaction-spec.md) §1.5 / §1.5.1（AppError `code` 分岐と hint） |
| [`2026-05-08-l2b-668-integrity-check-design.md`](superpowers/specs/2026-05-08-l2b-668-integrity-check-design.md) | [system-architecture.md](system-architecture.md) / [cli-spec.md](cli-spec.md)（同梱物整合性と exit 7） |
| [`2026-05-11-group-c-preview-sample-mode-design.md`](superpowers/specs/2026-05-11-group-c-preview-sample-mode-design.md) | [ui-interaction-spec.md](ui-interaction-spec.md) §1.4 / §2.4（sample mode の read-only 明示） |
| [`2026-05-15-676-cross-screen-path-display-design.md`](superpowers/specs/2026-05-15-676-cross-screen-path-display-design.md) | [ui-interaction-spec.md](ui-interaction-spec.md) §1.6（パス表示の原則） |
| [`2026-05-16-security-alerts-response-design.md`](superpowers/specs/2026-05-16-security-alerts-response-design.md) | [ci-security-audit.md](ci-security-audit.md)（security job の役割分担） |
| [`2026-05-17-v020-v021-retro-codex-integration-design.md`](superpowers/specs/2026-05-17-v020-v021-retro-codex-integration-design.md) | [l2-workflow.md](l2-workflow.md) §Codex 運用（3-tier invocation / fallback） |
| [`2026-05-18-nvenc-parallel-export-design.md`](superpowers/specs/2026-05-18-nvenc-parallel-export-design.md) | [video-processing.md](video-processing.md) / [cli-spec.md](cli-spec.md)（export 並列化） |
| [`2026-05-18-v030-l3-detect-fps-filter-retirement-design.md`](superpowers/specs/2026-05-18-v030-l3-detect-fps-filter-retirement-design.md) | [video-processing.md](video-processing.md) §ffmpeg fps filter の version 依存制約 |
| [`2026-05-18-v030-l3-redefinition-design.md`](superpowers/specs/2026-05-18-v030-l3-redefinition-design.md) | [design-overview.md](design-overview.md)（L3 の定義） / [release-process.md](release-process.md)（版表） |
| [`2026-05-19-issue-791-nvdec-zero-copy-design.md`](superpowers/specs/2026-05-19-issue-791-nvdec-zero-copy-design.md) | [video-processing.md](video-processing.md) §GPU アクセラレーション（NVDEC zero-copy） |
| [`2026-05-19-v030-baseline-audit-design.md`](superpowers/specs/2026-05-19-v030-baseline-audit-design.md) | [v030-baseline-audit.md](v030-baseline-audit.md) / [reference-videos.md](reference-videos.md) |
| [`2026-05-29-presence-based-detection-engine-design.md`](superpowers/specs/2026-05-29-presence-based-detection-engine-design.md) | [detection-map.md](detection-map.md)（presence 検出エンジン） |
| [`2026-05-31-l3-detection-rearchitecture-two-signal-design.md`](superpowers/specs/2026-05-31-l3-detection-rearchitecture-two-signal-design.md) | [detection-map.md](detection-map.md)（2 信号 fusion の現状） |
| [`2026-06-05-masked-ultrawide-obs-detection-design.md`](superpowers/specs/2026-06-05-masked-ultrawide-obs-detection-design.md) | [detection-map.md](detection-map.md) / [video-processing.md](video-processing.md)（masked 経路） |
| [`2026-06-26-issue-805-post-match-nondestructive-design.md`](superpowers/specs/2026-06-26-issue-805-post-match-nondestructive-design.md) | [metadata-spec.md](metadata-spec.md) / [cli-spec.md](cli-spec.md)（`post_match` と trailing） |
| [`2026-07-03-issue-824-probe-failure-semantics-design.md`](superpowers/specs/2026-07-03-issue-824-probe-failure-semantics-design.md) | [detection-map.md](detection-map.md)（probe 失敗縮退の tri-state） |
| [`2026-07-07-capture-regions-metadata-schema-design.md`](superpowers/specs/2026-07-07-capture-regions-metadata-schema-design.md) | [metadata-spec.md](metadata-spec.md)（`capture_regions`） |
| [`2026-07-08-issue-481-minimap-crop-design.md`](superpowers/specs/2026-07-08-issue-481-minimap-crop-design.md) | [cli-spec.md](cli-spec.md)（`minimap` の提案 / crop） |
| [`2026-07-11-issue-822-masked-oversplit-anchor-design.md`](superpowers/specs/2026-07-11-issue-822-masked-oversplit-anchor-design.md) | [detection-map.md](detection-map.md) §5.4（masked fallback の 2 層） |
| [`2026-07-16-issue-893-minimap-gui-integration-design.md`](superpowers/specs/2026-07-16-issue-893-minimap-gui-integration-design.md) | [ui-interaction-spec.md](ui-interaction-spec.md) §2.6（MinimapScreen） |
| [`2026-07-17-vtuber-timeline-detection-design.md`](superpowers/specs/2026-07-17-vtuber-timeline-detection-design.md) | [video-processing.md](video-processing.md) / [cli-spec.md](cli-spec.md)（`--vtuber`） |
| [`2026-07-20-issue-899-nvdec-crop-decode-design.md`](superpowers/specs/2026-07-20-issue-899-nvdec-crop-decode-design.md) | [video-processing.md](video-processing.md)（crop 有りの NVDEC 経路） |
| [`2026-07-21-issue-860-wmic-less-hw-probe-fallback-design.md`](superpowers/specs/2026-07-21-issue-860-wmic-less-hw-probe-fallback-design.md) | [video-processing.md](video-processing.md)（GPU 列挙の fallback） |
| [`2026-07-22-issue-879-metadata-write-validation-hardening-design.md`](superpowers/specs/2026-07-22-issue-879-metadata-write-validation-hardening-design.md) | [metadata-spec.md](metadata-spec.md)（optional field の write 境界） |
| [`2026-07-31-911-version-check-hardening-design.md`](superpowers/specs/2026-07-31-911-version-check-hardening-design.md) | [versioning.md](versioning.md)（全バージョン保持箇所の検査） |
| [`2026-08-28-model-routing-deepseek-fallback-design.md`](superpowers/specs/2026-08-28-model-routing-deepseek-fallback-design.md) | [l2-workflow.md](l2-workflow.md) §モデルルーティング |
| [`2026-09-10-l4l6-highlight-signal-model-design.md`](superpowers/specs/2026-09-10-l4l6-highlight-signal-model-design.md) | [design-overview.md](design-overview.md) §価値評価 / [metadata-spec.md](metadata-spec.md)（`events[]`） |
| [`2026-11-16-l4-event-output-format-design.md`](superpowers/specs/2026-11-16-l4-event-output-format-design.md) | [metadata-spec.md](metadata-spec.md) / [cli-spec.md](cli-spec.md)（`indicators` / `clips`） |
| [`2026-11-24-clip-range-editor-ux-design.md`](superpowers/specs/2026-11-24-clip-range-editor-ux-design.md) | [ui-interaction-spec.md](ui-interaction-spec.md) §2.8（ClipsScreen） |
| [`2026-11-25-l6-streak-scoring-design.md`](superpowers/specs/2026-11-25-l6-streak-scoring-design.md) | [metadata-spec.md](metadata-spec.md)（`highlights[]`） / [design-overview.md](design-overview.md) §価値評価 |
| [`2026-12-12-l7-scored-highlight-selection-design.md`](superpowers/specs/2026-12-12-l7-scored-highlight-selection-design.md) | [cli-spec.md](cli-spec.md)（`clips --rank/--top/--window`） / [ui-interaction-spec.md](ui-interaction-spec.md) §2.8 |
| [`2026-12-20-rust-core-cli-unification-design.md`](superpowers/specs/2026-12-20-rust-core-cli-unification-design.md) | [release-process.md](release-process.md) / [design-overview.md](design-overview.md) / [system-architecture.md](system-architecture.md) / [cli-spec.md](cli-spec.md)（`v0.5.0` Rust 一本化 `#1277` 完了） |
| [`2026-12-27-l5-obs-integration-design.md`](superpowers/specs/2026-12-27-l5-obs-integration-design.md) | [release-process.md](release-process.md) / [design-overview.md](design-overview.md) / [obs-plugin-guide.md](obs-plugin-guide.md) / [obs-e2e-test.md](obs-e2e-test.md) / [system-architecture.md](system-architecture.md)（`v0.5.0` L5 OBS 33 プラグイン統合 `#1107`） |
| [`2026-12-27-highlight-digest-presets-design.md`](superpowers/specs/2026-12-27-highlight-digest-presets-design.md) | [cli-spec.md](cli-spec.md) / [output-spec.md](output-spec.md) / [ui-interaction-spec.md](ui-interaction-spec.md)（`v0.5.0` ハイライトダイジェスト結合・解像度 / fps 出力オプション `#1228`） |

## 履歴のみ（公開 doc の契約を持たない）

以下は開発プロセス・lane 分割・時点記録・PoC レポートの spec。現行の運用は各公開 doc（主に [l2-workflow.md](l2-workflow.md) / [release-process.md](release-process.md) / [declaration-catalog.md](declaration-catalog.md)）に再編済みで、spec 自体は経緯参照に留める。

- **L2 配布 / lint / CI 系**: `2026-05-01-l2-tier0-release-gates-design.md` / `2026-05-03-l2-tier1-stateswitcher-dev-only-design.md` / `2026-05-08-l2b-distribution-design.md` / `2026-05-08-l2-lane-ivc-group-h-design.md` / `2026-05-08-lane-iv-b-group-g-design.md`
- `2026-05-11-cleanup-claude-branches-design.md` / `2026-05-11-l2b-cleanup-design.md` / `2026-05-11-l2-lane-ib-group-b-design.md` / `2026-05-11-l2-lane-ii-b-group-d-696-design.md` / `2026-05-11-l2-v020-roadmap-update-design.md` / `2026-05-11-lane-iv-b-prime-design.md` / `2026-05-11-lane-v-phase-1-group-i-design.md`
- `2026-05-12-issue-729-integrity-manifest-bom-design.md` / `2026-05-13-issue-677-siderail-removal-design.md` / `2026-05-13-l2b-prime-group-d-residual-design.md` / `2026-05-13-lane-vi-group-l-design.md`（旧 `resume-plan handoff`、単一リポジトリ運用化に伴い廃止） / `2026-05-13-l2-lane-vii-group-m-design.md` / `2026-05-13-l2-v020-roadmap-update-design.md` / `2026-05-14-lane-v-phase-2-group-i-design.md` / `2026-05-15-lane-v-phase-3-group-i-design.md`
- `2026-05-16-issue-751-artifact-name-design.md` / `2026-05-18-issue-752-portable-zip-file-count-reduction-design.md` / `2026-05-18-issue-pr-clarity-preamble-design.md`
- `2026-05-18-v030-docs-cleanup-l3-audit-design.md` / `2026-05-19-issue-786-release-yml-phantom-run-fix-design.md` / `2026-05-19-issue-789-790-release-yml-doc-design.md` / `2026-05-19-v030-l3-detect-fps-retirement-reexamination-design.md`
- `2026-05-20-audit-prepare-tx-recovery-design.md` / `2026-05-20-audit-script-hardening-design.md` / `2026-05-26-vtuber-capture-region-detection-design.md` / `2026-05-28-vtuber-region-boundary-replan-design.md` / `2026-05-29-p1-robust-scorebar-localization-design.md`
- `2026-06-10-audit-remediation-design.md` / `2026-06-29-v030-l3-roadmap.md` / `2026-07-08-issue-481-areamap-poc-report.md` / `2026-07-14-per-use-case-model-routing-design.md`（[l2-workflow.md](l2-workflow.md) に再編済み） / `2026-07-17-vtuber-timeline-detection-poc-report.md` / `2026-07-30-862-w6-doc-resync-design.md` / `2026-08-05-v031-patch-design.md` / `2026-09-02-v032-patch-design.md` / `2026-11-12-l4-ko-assist-indicator-appearance.md`（実測記録。契約は [metadata-spec.md](metadata-spec.md) の `indicator_layout`）

## 検証

移行先が実在し、内容が空でないことは次の grep で機械確認できる（#1045）。

```bash
for pair in "capture_regions:docs/metadata-spec.md" "indicator_layout:docs/metadata-spec.md" \
            "highlights:docs/metadata-spec.md" "post_match:docs/metadata-spec.md" \
            "NVDEC:docs/video-processing.md" "fps filter:docs/video-processing.md" \
            "--rank:docs/cli-spec.md" "presence:docs/detection-map.md" \
            "check-version-consistency:docs/versioning.md"; do
  kw=${pair%%:*}; doc=${pair#*:}
  grep -qF -- "$kw" "$doc" || { echo "missing: $kw in $doc"; exit 1; }
done
```
