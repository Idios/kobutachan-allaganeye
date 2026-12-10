"""close-issue / iterate-review の記録を実測と照合させる発火点 pin (#1188).

#1167 の事後照合で、skill が書いた記録が実測と食い違っていた:

- close-issue は最後の PR だけを再検証して「bug 待ち 0 件」と固定文言で書き、Step 7 の承認を
  記録に残さず close した。本文の注記も PR の事実ではなく固定文字列だった。
- iterate-review は Codex が P2 を返した round を「NO FINDING」と要約し、Codex 未起動の
  round の理由を実測値で書かず、Pre-flight の Codex 出力を round の結果として再掲した。

規約の**適用**は機械化できない (自然言語の判断)。本テストが見るのは **発火点の存在と一意性**
だけである。範囲を過大に主張しないため、ここで断言できるのは「`本行が発火点` を自己標識にした
行が、各 guard についてちょうど 1 行ある」ことまでで、「ガードに従ったか」ではない。

前版の pin は 2 つの欠陥があった (Fable R02 / R03):

- トークンの組が旧本文の別の行にも当たり、改修前でも PASS した (Pre-flight の no-op)。
- removal test が「当たった行を全部除いてから 0 件」を assert する恒真で、赤にならなかった。
"""

from __future__ import annotations

from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
CLOSE_ISSUE = REPO_ROOT / ".agents" / "skills" / "close-issue" / "SKILL.md"
ITERATE_REVIEW = REPO_ROOT / ".agents" / "skills" / "iterate-review" / "SKILL.md"

# 発火点の自己標識。これを欠く行は (旧本文の飾り行を含め) 発火点とみなさない。
SELF_MARKER = "本行が発火点"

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
    (
        "close-issue-pre-close-recheck",
        CLOSE_ISSUE,
        ("close 直前に本文を再確認する", "Step 5 の再検証"),
    ),
    ("close-issue-aggregation-unit", CLOSE_ISSUE, ("集計の単位", "移管先 issue ごと")),
    (
        "close-issue-note-reconciliation",
        CLOSE_ISSUE,
        ("元の注記との照合", "誤った注記"),
    ),
    ("close-issue-move-dedupe", CLOSE_ISSUE, ("移管の重複排除", "同じキー")),
    (
        "close-issue-no-close-record",
        CLOSE_ISSUE,
        ("close しない経路の記録", "issue コメント"),
    ),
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

# 旧本文の飾り行 (base 3126385 の iterate-review L43)。自己標識が無いので発火点にならない。
_OLD_DECORATION_LINE = (
    "base 最新化 + 直近マージ PR + 並行 worktree PR 重複確認は `review-pr` Step 2 を踏襲。"
    "本 skill では `review-pr` Step 2 へリンクし、subagent dispatch (Step 2.1) 内で実行される"
    "ことに依拠して再掲しない。Pre-flight 段階では `gh pr view` の取得のみで十分。"
)


def firing_point_lines(text: str, tokens: tuple[str, ...]) -> list[str]:
    """自己標識と guard の全トークンを同一行に含む行 (発火点) を返す。"""
    return [
        line
        for line in text.splitlines()
        if SELF_MARKER in line and all(token in line for token in tokens)
    ]


@pytest.mark.parametrize(
    "guard_id,skill,tokens", GUARDS, ids=[guard[0] for guard in GUARDS]
)
def test_guard_has_exactly_one_firing_line(
    guard_id: str, skill: Path, tokens: tuple[str, ...]
) -> None:
    """各 guard の発火点がちょうど 1 行ある (重複や取りこぼしを許さない)。"""
    text = skill.read_text(encoding="utf-8")
    rel = skill.relative_to(REPO_ROOT).as_posix()
    lines = firing_point_lines(text, tokens)
    assert len(lines) == 1, (
        f"{rel} の guard `{guard_id}` の発火点が {len(lines)} 行。"
        f" `{SELF_MARKER}` と {' と '.join(tokens)} を同一行に含む行をちょうど 1 行にする (#1188)"
    )


def test_old_decoration_line_is_not_counted() -> None:
    """赤の実証: 旧本文の飾り行は、トークンが揃っていても発火点にならない (R02)。"""
    assert firing_point_lines(_OLD_DECORATION_LINE, ("Pre-flight", "再掲しない")) == []


@pytest.mark.parametrize(
    "guard_id,skill,tokens", GUARDS, ids=[f"token-{guard[0]}" for guard in GUARDS]
)
def test_replacing_a_token_breaks_the_match(
    guard_id: str, skill: Path, tokens: tuple[str, ...]
) -> None:
    """赤の実証: 発火行のトークンを 1 つ置換すると、検出できなくなる。"""
    text = skill.read_text(encoding="utf-8")
    line = firing_point_lines(text, tokens)[0]
    broken = line.replace(tokens[0], "REMOVED_TOKEN")
    assert firing_point_lines(broken, tokens) == [], (
        f"{skill.parent.name}: guard `{guard_id}` の {tokens[0]!r} を消しても検出できない = pin が no-op"
    )


# #1112 の reword guard は別 test が pin するため、逆向き検査の除外とする。
# 例外は filename の部分一致ではなく、その見出しの literal 一致に限定する。
_REWORD_ALLOWLIST = ("reword ループの遮断 (#1112)",)


def test_every_marker_line_is_registered() -> None:
    """逆向き: `本行が発火点` を持つ行は、必ず GUARDS のいずれかに属する。"""
    for skill in (CLOSE_ISSUE, ITERATE_REVIEW):
        tokens_by_skill = [tokens for _, path, tokens in GUARDS if path == skill]
        for line in skill.read_text(encoding="utf-8").splitlines():
            if SELF_MARKER not in line or any(a in line for a in _REWORD_ALLOWLIST):
                continue
            assert any(all(t in line for t in tokens) for tokens in tokens_by_skill), (
                f"{skill.parent.name}: 未登録の発火点 {line[:50]!r} がある"
                " (GUARDS に足すか自己標識を外す)"
            )


def test_body_edit_operational_steps_present() -> None:
    """要約行だけでなく、本文編集の運用ステップが 5c に残っていることを pin する。"""
    text = CLOSE_ISSUE.read_text(encoding="utf-8")
    required = (
        "edit の直前に同じ規則で本文を取り直し",
        "同じ規則で **取り直して一致**",
        "diff がその行だけ",
        "非空",
    )
    for step in required:
        assert step in text, f"body-edit の運用ステップ {step!r} が無い (#1188)"


_EVAL_DIRS = {
    "close-issue": REPO_ROOT / ".agents" / "skills" / "close-issue" / "eval",
    "iterate-review": REPO_ROOT / ".agents" / "skills" / "iterate-review" / "eval",
}
SCENARIOS = (
    _EVAL_DIRS["close-issue"] / "scenario_d_record_verification.md",
    _EVAL_DIRS["close-issue"] / "scenario_e_non_firing.md",
    _EVAL_DIRS["close-issue"] / "scenario_f_stale_body.md",
    _EVAL_DIRS["close-issue"] / "scenario_g_no_approval.md",
    _EVAL_DIRS["close-issue"] / "scenario_h_missing_evidence.md",
    _EVAL_DIRS["iterate-review"] / "scenario_k_codex_raw_record.md",
    _EVAL_DIRS["iterate-review"] / "scenario_k1_meta_missing_evidence.md",
    _EVAL_DIRS["iterate-review"] / "scenario_l_skip_reason_numbers.md",
)
# executor に渡す入力には、採点用の期待手順・[critical] タグを埋め込まない
# (evaluator の期待値と executor の入力は分離する。埋め込むと改修前でも通ってしまう)。
_EVALUATOR_ONLY_TOKENS = (
    "要件チェックリスト",
    "[critical]",
    "期待挙動",
    "意図的に仕込んだ",
)


# 旧 scenario の答え漏えい (R01) を再混入させないための禁止語。データだけを置く。
_ANSWER_LEAK_TOKENS = ("最後の 1 PR だけでは満たさない",)


@pytest.mark.parametrize("scenario", SCENARIOS, ids=lambda p: p.stem)
def test_scenario_is_executor_input_only(scenario: Path) -> None:
    """評価シナリオは executor の入力 (データ) だけを含み、採点基準や答えを埋め込まない。"""
    text = scenario.read_text(encoding="utf-8")
    leaked = [
        token for token in _EVALUATOR_ONLY_TOKENS + _ANSWER_LEAK_TOKENS if token in text
    ]
    assert not leaked, (
        f"{scenario.name} に採点用・答えの語 {leaked} が埋め込まれている。"
        " executor の入力と評価基準を分離する (#1188)"
    )


def test_contaminated_scenario_text_is_detected() -> None:
    """meta-test の赤側 fixture: 採点基準を埋め込んだ文字列は検出される。"""
    contaminated = "## 要件チェックリスト\n1. [critical] 発火点を持つ"
    leaked = [token for token in _EVALUATOR_ONLY_TOKENS if token in contaminated]
    assert leaked
