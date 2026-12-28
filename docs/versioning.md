# バージョニング

## セマンティックバージョニング

`MAJOR.MINOR.PATCH` 形式を採用。

| 種別 | 条件 | 例 |
| --- | --- | --- |
| MAJOR | 破壊的変更（CLI引数の変更、出力形式の変更） | 1.0.0 → 2.0.0 |
| MINOR | 新機能追加（新コマンド、新検知方式） | 0.1.0 → 0.2.0 |
| PATCH | バグ修正、ドキュメント更新 | 0.1.0 → 0.1.1 |

## バージョン管理場所

以下のとおり。`release` のバージョンバンプはこれらをまとめて更新する。
`gui/package-lock.json` のように **1 ファイルが複数フィールドを持つ**箇所があるので、
ファイル単位で数えて満足しないこと (片方だけが古びる drift が実在する)。

この一覧の**機械可読な正**は [`scripts/check-version-consistency.mjs`](../scripts/check-version-consistency.mjs) の
`VERSION_LOCATIONS` 定数 ([`docs/coding-conventions.md`](coding-conventions.md) §ドキュメント SSoT 規約 の
「管轄が重なる場合は実装を canonical」)。本表と定数の乖離は
`scripts/tests/check-version-consistency.test.mjs` が検知する。

| ファイル | フィールド | 消費経路 |
| --- | --- | --- |
| `gui/src-tauri/tauri.conf.json` | `version` | Tauri bundle metadata / exe ファイルバージョン |
| `Cargo.toml` | `workspace.package.version` | `env!("CARGO_PKG_VERSION")` 経由で `allaganeye-gui` / `allaganeye-core` / `allaganeye-cli` / `allaganeye-obs-core` のバージョン表示 |
| `gui/package.json` | `version` | npm package metadata |
| `gui/package-lock.json` | `version` と `packages[""].version` の**両方** | npm が `package.json` から同期 |
| `Cargo.lock` | `package[name=allaganeye-gui].version` / `package[name=allaganeye-core].version` / `package[name=allaganeye-cli].version` / `package[name=allaganeye-obs-core].version` | cargo が workspace `Cargo.toml` から同期 |
| `obs-plugin/data/manifest.json` | `version` | OBS Studio 33+ プラグイン manifest |
| `obs-plugin/installer/allaganeye-obs.iss` | `MyAppVersion` | OBS プラグイン Inno Setup インストーラ |
| `README.md` | `https://clip.allaganeye.cc/downloads/allaganeye-v<version>-windows.zip` / `https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v<version>-windows-installer.exe` / `https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v<version>-windows.zip` | トップページの本体 ZIP・OBS プラグインダウンロードリンク |
| `docs/quickstart.md` | `https://clip.allaganeye.cc/downloads/allaganeye-v<version>-windows.zip` | Quick Start Guide の配布 ZIP ダウンロードリンク |
| `docs/obs-plugin-guide.md` | `https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v<version>-windows-installer.exe` / `https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v<version>-windows.zip` | OBS プラグイン導入ガイドのダウンロードリンク |
| `_layouts/default.html` | `https://clip.allaganeye.cc/downloads/allaganeye-v<version>-windows.zip` | サイト共通ヘッダー・フッターの配布 ZIP ダウンロードリンク |

タグ push 時は [`.github/workflows/release-build.yml`](../.github/workflows/release-build.yml) の `version-check` job が
全箇所と tag の一致を検証し、1 つでも不一致なら fail する (#911)。

## リリースフロー

1. `release [patch|minor|major]` でバージョンバンプ PR を作成
2. メンテナ (Idios) がレビュー・マージ
3. main ブランチに git tag を作成: `v<バージョン>`

> **リリース直後の一時的な 404**: バージョンバンプ PR が `main` へマージされてからタグ push による `release-publish.yml` が完了するまでの間、新バージョンの `https://clip.allaganeye.cc/downloads/` URL（本体 ZIP・OBS プラグイン `.zip` / `-installer.exe`）は一時的に `404` が返されます。その間は併記している GitHub Releases ミラーから取得できます。
