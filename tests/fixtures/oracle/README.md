# Layer 1 Oracle Golden Fixtures

Python Oracle（`allaganeye/`）から生成する黄金フィクスチャを格納します。Phase 3（`PR 3-1`〜`PR 3-5`）で各ドメインの生成器を `scripts/oracle/generate_golden.py` の `GENERATOR_REGISTRY` へ登録し、`<domain>.json` を追加します。

## 許容誤差

数値比較の基準は [`docs/superpowers/specs/2026-12-20-rust-core-cli-unification-design.md`](../../../docs/superpowers/specs/2026-12-20-rust-core-cli-unification-design.md) §3.2 および `scripts/oracle/common.py` の `ORACLE_TOLERANCES` に定義されています。

## コマンド

```bash
python3 scripts/oracle/generate_golden.py --list
python3 scripts/oracle/generate_golden.py --domain <domain>
python3 scripts/oracle/generate_golden.py --domain <domain> --check
```
