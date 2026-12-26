# scripts/codegen/（廃止予定）

本ディレクトリ配下の旧生成器は廃止予定であり、`PR 3-8f` で削除される予定である。

TypeScript 型定義（[`gui/src/types/metadata.generated.ts`](../../gui/src/types/metadata.generated.ts)）の生成には、[`schemas/metadata.schema.json`](../../schemas/metadata.schema.json) を元データとする `gui/scripts/generate-ts.mjs` を使用する。

```bash
cd gui && npm run generate-types
```

編集ワークフローの詳細は [`docs/metadata-spec.md`](../../docs/metadata-spec.md) および [`docs/l2-workflow.md`](../../docs/l2-workflow.md) §schema 編集ワークフロー を参照する。
