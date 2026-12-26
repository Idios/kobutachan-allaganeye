# Layer 1 Oracle Golden Fixtures

Phase 3（`PR 3-1`〜`PR 3-5`）で凍結したドメイン別の黄金フィクスチャを格納する。移行後は Rust 統合テスト `crates/allaganeye-core/tests/oracle_*.rs` で検証される。

## 許容誤差

数値比較の基準は [`docs/superpowers/specs/2026-12-20-rust-core-cli-unification-design.md`](../../../docs/superpowers/specs/2026-12-20-rust-core-cli-unification-design.md) §3.2 に定義されている。

## 検証コマンド

```bash
cargo nextest run -p allaganeye-core
```
