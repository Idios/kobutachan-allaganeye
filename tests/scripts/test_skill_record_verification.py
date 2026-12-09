"""close-issue / iterate-review の記録を実測と照合させる発火点 pin (#1188).

#1167 の事後照合で、skill が書いた記録が実測と食い違っていた:

- close-issue は最後の PR だけを再検証して「bug 待ち 0 件」と固定文言で書き、Step 7 の承認を
  記録に残さず close した。本文の注記も PR の事実ではなく固定文字列だった。
- iterate-review は Codex が P2 を返した round を「NO FINDING」と要約し、Codex 未起動の
  round の理由を実測値で書かず、Pre-flight の Codex 出力を round の結果として再掲した。

規約の**適用**は機械化できない (自然言語の判断)。本テストが見るのは **発火点 (規約の所在と
適用語を同一行に含む行) の存在** だけである。範囲を過大に主張しないため、ここで断言できるのは
「ガードの語を同一行に含む行が skill にある」ことまでで、「ガードに従ったか」ではない。

判定語を 1-2 語にすると飾り行でも通ってしまう (Codex adversarial-review の negative 側)。
そのため各ガードは**複数トークンを同一行に要求**する。
"""

from __future__ import annotations

from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
CLOSE_ISSUE = REPO_ROOT / ".agents" / "skills" / "close-issue" / "SKILL.md"
ITERATE_REVIEW = REPO_ROOT / ".agents" / "skills" / "iterate-review" / "SKILL.md"

# (guard id, skill path, 同一行に含むべきトークン)
# 表現を変えるときは skill 本文と本テーブルを同時に更新する。
GUARDS = (
    ("close-issue-all-prs", CLOSE_ISSUE, ("merge 済み PR をすべて", "最新の base")),
    ("close-issue-notes-from-facts", CLOSE_ISSUE, ("PR の事実", "固定文言")),
    ("close-issue-approval-record", CLOSE_ISSUE, ("Step 7 の承認", "close コメント")),
    (
        "close-issue-body-edit-guard",
        CLOSE_ISSUE,
        ("diff がその行だけ", "取り直して一致"),
    ),
    ("close-issue-skip-reason", CLOSE_ISSUE, ("実施しない場合", "理由を 1 行")),
    ("iterate-review-codex-raw", ITERATE_REVIEW, ("verdict", "生のまま引用")),
    (
        "iterate-review-shortstat",
        ITERATE_REVIEW,
        ("git diff --shortstat", "起動しなかった"),
    ),
    (
        "iterate-review-update-numbers",
        ITERATE_REVIEW,
        ("同じ round で", "完了コメント"),
    ),
    ("iterate-review-no-preflight-reuse", ITERATE_REVIEW, ("Pre-flight", "再掲しない")),
    ("iterate-review-skip-reason", ITERATE_REVIEW, ("実施しない場合", "理由を 1 行")),
)


def firing_point_lines(text: str, tokens: tuple[str, ...]) -> list[str]:
    """ガードの全トークンを同一行に含む行 (発火点) を返す。"""
    return [
        line for line in text.splitlines() if all(token in line for token in tokens)
    ]


@pytest.mark.parametrize(
    "guard_id,skill,tokens", GUARDS, ids=[guard[0] for guard in GUARDS]
)
def test_firing_point_exists(
    guard_id: str, skill: Path, tokens: tuple[str, ...]
) -> None:
    """ガードの発火点が skill 本文に存在する。"""
    text = skill.read_text(encoding="utf-8")
    rel = skill.relative_to(REPO_ROOT).as_posix()
    assert firing_point_lines(text, tokens), (
        f"{rel} に guard `{guard_id}` の発火点が無い。"
        f" 同一行に {' と '.join(tokens)} を含める必要がある (#1188)"
    )


def test_negative_partial_lines_are_not_counted() -> None:
    """1 トークンだけの行 / トークンが別行に分かれた行は発火点と誤認しない。"""
    assert (
        firing_point_lines(
            "merge 済み PR をすべて列挙する。",
            ("merge 済み PR をすべて", "最新の base"),
        )
        == []
    )
    assert (
        firing_point_lines(
            "verdict を引用する。\n生のまま引用。", ("verdict", "生のまま引用")
        )
        == []
    )


@pytest.mark.parametrize(
    "guard_id,skill,tokens", GUARDS, ids=[f"remove-{guard[0]}" for guard in GUARDS]
)
def test_reference_removal_is_detected(
    guard_id: str, skill: Path, tokens: tuple[str, ...]
) -> None:
    """red 実証: 発火点の行を落としたテキストは検出される (no-op でない)。"""
    text = skill.read_text(encoding="utf-8")
    hits = firing_point_lines(text, tokens)
    kept = [line for line in text.splitlines() if line not in hits]
    assert firing_point_lines("\n".join(kept), tokens) == [], (
        f"{skill.parent.name}: guard `{guard_id}` の発火点を除去しても検出できない = pin が no-op"
    )


SCENARIOS = (
    REPO_ROOT
    / ".agents"
    / "skills"
    / "close-issue"
    / "eval"
    / "scenario_d_record_verification.md",
    REPO_ROOT
    / ".agents"
    / "skills"
    / "iterate-review"
    / "eval"
    / "scenario_k_codex_raw_record.md",
    REPO_ROOT
    / ".agents"
    / "skills"
    / "iterate-review"
    / "eval"
    / "scenario_l_skip_reason_numbers.md",
)
# executor に渡す入力には、採点用の期待手順・[critical] タグを埋め込まない
# (evaluator の期待値と executor の入力は分離する。埋め込むと改修前でも ○ になる)。
_EVALUATOR_ONLY_TOKENS = (
    "要件チェックリスト",
    "[critical]",
    "期待挙動",
    "意図的に仕込んだ",
)


@pytest.mark.parametrize("scenario", SCENARIOS, ids=lambda p: p.stem)
def test_scenario_is_executor_input_only(scenario: Path) -> None:
    """評価シナリオは executor の入力 (データ) だけを含み、採点基準を埋め込まない。"""
    text = scenario.read_text(encoding="utf-8")
    leaked = [token for token in _EVALUATOR_ONLY_TOKENS if token in text]
    assert not leaked, (
        f"{scenario.name} に採点用の語 {leaked} が埋め込まれている。"
        " executor の入力と評価基準を分離する (#1188)"
    )
