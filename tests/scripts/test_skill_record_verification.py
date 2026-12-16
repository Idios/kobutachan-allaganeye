"""close-issue / iterate-review の記録を実測と照合させる要求 pin (#1188).

#1167 の事後照合で、skill が書いた記録が実測と食い違っていた:

- close-issue は最後の PR だけを再検証して「bug 待ち 0 件」と固定文言で書き、Step 7 の承認を
  記録に残さず close した。本文の注記も PR の事実ではなく固定文字列だった。
- iterate-review は Codex が P2 を返した round を「NO FINDING」と要約し、Codex 未起動の
  round の理由を実測値で書かず、Pre-flight の Codex 出力を round の結果として再掲した。

## 検査の設計 (round 3 で組み直した)

前版までは「発火行に含むべき語」を **test 側の TUPLES** に持っていた。そのため本文の言い回しを
直すたびに test 側の語も直す必要があり、EPT の各 round が「記録ドリフト」(guard 数・語・
test 名) の指摘に費やされて収束しなかった (#1188 の 2 consecutive clears 未達の主因)。

現行の設計は 3 層に分ける:

1. **要求 (contract)**: 各 SKILL.md の `## 0. 要求` 表が要求 ID (`R-Cn` / `R-In`) と
   その義務を列挙する。**語の正もこの表** (第 3 列) に置き、test は表を読む。
2. **実装点**: 表の ID を `**本行が発火点** [R-Cn]` の形で手順行に付ける。
3. **検査**: 本 test は (a) 表と発火行の 1:1 束縛、(b) 未登録の発火行ゼロ、
   (c) 語を 1 つ消すと pin が外れること、(d) 手順ブロック単位の操作行の存在、
   を見る。**自然言語の判断 (ガードに従ったか) は機械化しない**。

この設計で、本文の言い回しの変更は表の第 3 列の更新だけで済み、test は変更不要になる。
"""

from __future__ import annotations

import re
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
CLOSE_ISSUE = REPO_ROOT / ".agents" / "skills" / "close-issue" / "SKILL.md"
ITERATE_REVIEW = REPO_ROOT / ".agents" / "skills" / "iterate-review" / "SKILL.md"
REVIEW_PR = REPO_ROOT / ".agents" / "skills" / "review-pr" / "SKILL.md"
IMPACT_CONVERGE = REPO_ROOT / ".agents" / "skills" / "impact-converge" / "SKILL.md"
SCOPE_GUARD = REPO_ROOT / ".agents" / "skills" / "scope-guard" / "SKILL.md"
L2_WORKFLOW = REPO_ROOT / "docs" / "l2-workflow.md"
AGENTS_MD = REPO_ROOT / "AGENTS.md"
SKILLS = (CLOSE_ISSUE, ITERATE_REVIEW, REVIEW_PR, IMPACT_CONVERGE)

# 発火点の自己標識。これを欠く行は (旧本文の飾り行を含め) 発火点とみなさない。
SELF_MARKER = "本行が発火点"

# 要求表の 1 行: | R-C1 | 義務 | `語1` / `語2` |
_REQUIREMENT_ROW = re.compile(
    r"^\|\s*(R-[A-Z]\d+)\s*\|((?:[^|`]|`[^`]*`)*)\|((?:[^|`]|`[^`]*`)*)\|\s*$"
)
_REQUIREMENT_TAG = re.compile(r"\[(R-[A-Z]\d+)\]")
_KEYWORD = re.compile(r"`([^`]+)`")


def requirement_table(skill: Path) -> dict[str, tuple[str, ...]]:
    """SKILL.md の要求表を読む。戻り値: {要求 ID: 発火行に含む語}。

    **語の正は SKILL.md 側**である。表に無い語を本 test に足さない
    (足すと同じ事実が 2 spot になり、片方だけ古くなる)。
    """
    table: dict[str, tuple[str, ...]] = {}
    for line in skill.read_text(encoding="utf-8").splitlines():
        match = _REQUIREMENT_ROW.match(line.strip())
        if match:
            table[match.group(1)] = tuple(_KEYWORD.findall(match.group(3)))
    return table


def firing_lines(skill: Path) -> list[str]:
    """`本行が発火点` を持つ行。"""
    return [
        line
        for line in skill.read_text(encoding="utf-8").splitlines()
        if SELF_MARKER in line
    ]


def tags(line: str) -> list[str]:
    """行が参照する要求 ID。"""
    return _REQUIREMENT_TAG.findall(line)


def pins(line: str, keywords: tuple[str, ...]) -> bool:
    """その行が、指定の語をすべて含むか (= pin が成立するか)。"""
    return all(keyword in line for keyword in keywords)


@pytest.mark.parametrize("skill", SKILLS, ids=lambda p: p.parent.name)
def test_requirement_table_is_present_and_unique(skill: Path) -> None:
    """要求表があり、ID が一意で、各要求に発火行の語が 1 つ以上ある。"""
    table = requirement_table(skill)
    assert table, (
        f"{skill.parent.name}: `## 0. 要求` の表 (| ID | 要求 | 発火行に含む語 |) が読めない。"
        " 要求 ID と語の正は SKILL.md 側に置く (#1188)"
    )
    for req_id, keywords in table.items():
        assert keywords, (
            f"{skill.parent.name}: 要求 {req_id} に「発火行に含む語」が無い。"
            " 第 3 列にバッククォートで語を書く (#1188)"
        )


@pytest.mark.parametrize("skill", SKILLS, ids=lambda p: p.parent.name)
def test_every_requirement_has_exactly_one_firing_line(skill: Path) -> None:
    """各要求の発火行がちょうど 1 行あり、その行が要求表の語をすべて含む。"""
    table = requirement_table(skill)
    lines = firing_lines(skill)
    for req_id, keywords in table.items():
        tagged = [line for line in lines if req_id in tags(line)]
        assert len(tagged) == 1, (
            f"{skill.parent.name}: 要求 {req_id} の発火行が {len(tagged)} 行。"
            f" `{SELF_MARKER}` と [{req_id}] を同一行に持つ行をちょうど 1 行にする (#1188)"
        )
        assert pins(tagged[0], keywords), (
            f"{skill.parent.name}: 要求 {req_id} の発火行が語 "
            f"{[k for k in keywords if k not in tagged[0]]} を欠く。"
            " 本文か要求表の第 3 列を同時に直す (#1188)"
        )


@pytest.mark.parametrize("skill", SKILLS, ids=lambda p: p.parent.name)
def test_every_firing_line_is_registered(skill: Path) -> None:
    """逆向き: `本行が発火点` を持つ行は、必ず要求表の ID を 1 つ以上参照する。"""
    table = requirement_table(skill)
    for line in firing_lines(skill):
        line_tags = tags(line)
        assert line_tags, (
            f"{skill.parent.name}: 未登録の発火点 {line[:60]!r} がある"
            " (要求表に ID を足して行に付けるか、自己標識を外す) (#1188)"
        )
        unknown = [tag for tag in line_tags if tag not in table]
        assert not unknown, (
            f"{skill.parent.name}: 要求表に無い ID {unknown} を参照する発火行がある (#1188)"
        )


def requirement_rows(skill: Path) -> list[str]:
    """要求表に現れた ID を行順に返す (重複検出用。dict 化で上書きさせない)。"""
    ids: list[str] = []
    for line in skill.read_text(encoding="utf-8").splitlines():
        match = _REQUIREMENT_ROW.match(line.strip())
        if match:
            ids.append(match.group(1))
    return ids


@pytest.mark.parametrize("skill", SKILLS, ids=lambda p: p.parent.name)
def test_requirement_ids_are_unique(skill: Path) -> None:
    """要求 ID が重複していない (dict 化で 1 行が黙って消えるのを防ぐ)。"""
    ids = requirement_rows(skill)
    duplicated = sorted({req for req in ids if ids.count(req) > 1})
    assert not duplicated, (
        f"{skill.parent.name}: 要求 ID {duplicated} が重複している。"
        " 表の行が上書きされ、義務の 1 つが検査されなくなる (#1188)"
    )


@pytest.mark.parametrize("skill", SKILLS, ids=lambda p: p.parent.name)
def test_removing_a_keyword_breaks_the_pin(skill: Path) -> None:
    """赤の実証: 発火行から**各**語を消すと、その要求の pin が成立しなくなる。"""
    table = requirement_table(skill)
    lines = firing_lines(skill)
    for req_id, keywords in table.items():
        line = next(line for line in lines if req_id in tags(line))
        for keyword in keywords:
            broken = line.replace(keyword, "")
            assert not pins(broken, keywords), (
                f"{skill.parent.name}: 要求 {req_id} の語 {keyword!r} を消しても pin が成立する"
                " (= 語が他の箇所で満たされている = no-op)"
            )


@pytest.mark.parametrize("skill", SKILLS, ids=lambda p: p.parent.name)
def test_residual_risk_is_documented(skill: Path) -> None:
    """契約の境界 (保証しないこと) が書かれている。

    境界が無いと、実行役が「skill が決めていない点」を見つけるたびに unclear が増え、
    empirical-prompt-tuning の 2 consecutive clears に到達しない (#1188 round 3 の設計)。
    """
    text = skill.read_text(encoding="utf-8")
    assert "### 保証しないこと" in text, (
        f"{skill.parent.name}: 残余リスク表 (### 保証しないこと) が無い。"
        " 保証範囲を閉じないと unclear が無限に増える (#1188)"
    )


# --- 本文編集の運用ステップ (ブロック単位) ------------------------------------
# 要約行だけを検査すると、準備ブロックを丸ごと削っても通る (round 2 の指摘)。
# 準備 / 実行のブロックに分け、各ブロック内の操作行を検査する。

_PREP_HEADING = "**準備（承認前、read-only）**"
_EXEC_HEADING = "**実行（承認後、close 直前）**"
_SUMMARY_HEADING = "要点は「"

_BS = chr(
    92
)  # バックスラッシュ。テスト側で正規表現文字列を組み立てる (literal の重複を避ける)
_LF_STRIP = "perl -0777 -pe 's/" + _BS + "n" + _BS + "z//'"
_CRLF_ONLY = "perl -0777 -pe 's/" + _BS + "r" + _BS + "n/" + _BS + "n/g'"

_PREP_STEPS = (
    "verified snapshot** として保存する",
    "取得と正規化は 1 つの規則に固定する",
    "末尾の LF を 1 個だけ",
    _LF_STRIP,
    _CRLF_ONLY,
    "一致することを確認する",
    "diff がその行だけ",
    "編集案が非空",
    "承認提示に、編集案の diff を含める",
)
_EXEC_STEPS = (
    "edit の直前に同じ規則で本文を取り直し",
    "不一致なら edit せず STOP",
    "gh issue edit <N> --repo <repo> --body-file",
    "**取り直して一致**",
    "close せず STOP",
    "その後に close する",
)


def _block(text: str, start: str, end: str) -> str:
    """`start` 行の次から `end` 行の手前まで。マーカーが無ければ空文字列。"""
    lines = text.splitlines()
    start_index = next((n for n, line in enumerate(lines) if start in line), None)
    if start_index is None:
        return ""
    end_index = next(
        (n for n, line in enumerate(lines) if n > start_index and end in line), None
    )
    if end_index is None:
        return ""
    return "\n".join(lines[start_index + 1 : end_index])


def missing_body_edit_steps(text: str) -> list[str]:
    """準備 / 実行ブロックから欠けている操作行を返す。空リストなら適合。"""
    prep = _block(text, _PREP_HEADING, _EXEC_HEADING)
    exec_ = _block(text, _EXEC_HEADING, _SUMMARY_HEADING)
    return [step for step in _PREP_STEPS if step not in prep] + [
        step for step in _EXEC_STEPS if step not in exec_
    ]


def test_body_edit_operational_steps_present() -> None:
    """準備と実行の各ブロックに、本文編集の操作行が揃っている。"""
    missing = missing_body_edit_steps(CLOSE_ISSUE.read_text(encoding="utf-8"))
    assert not missing, f"body-edit の運用ステップ {missing} が無い (#1188)"


# --- 収束ゲートの箇条 (ae-eval5 docs-checks-06 / ae-eval6 docs-checks-05) ----
# 発火行だけでなく、Step 5.2 / iterate-review の箇条そのものが消されたら落ちる。
# 「語が section のどこかにある」だけでは要約行にも現れて no-op になるので、
# **各項目が箇条（行頭 `- **...**` / `N. **...**`）として存在すること**を検査する。

_REVIEW_PR_CONVERGENCE_BULLETS = (
    "- **不変条件の維持**",
    "- **旧 vs 新の差分実測**",
    "- **層間一致**",
    "- **OS 境界の実挙動**",
    "- **最終差分の Codex adversarial-review**",
    "- **再現条件の再現**",
    "- **挙動変更の副作用列挙**",
    "- **docs 同期**",
    "- **ID 単位のトリアージ**",
    "- **記録行**",
    "- **計画・波及の収束**",
    "- **最終 HEAD の証拠**",
)
_ITERATE_REVIEW_CONVERGENCE_BULLETS = (
    "- **再現条件の再現**",
    "- **挙動変更の副作用列挙**",
    "- **docs / help / CHANGELOG 同期**",
    "- **ID 単位のトリアージ**",
    "- **記録行**",
    "- **計画・波及の収束**",
    "- **差分検証**",
)
_AGENTS_MD_CONVERGENCE_BULLETS = (
    "1. **再現条件の再現 (repro-fidelity)**",
    "2. **挙動変更の副作用列挙 (side-effect enumeration)**",
    "3. **docs / help / CHANGELOG 同期**",
    "4. **ID 単位のトリアージ**",
    "1. **不変条件の維持**",
    "2. **旧 vs 新の差分実測**",
    "3. **層間一致**",
    "4. **OS 境界の実挙動**",
    "5. **最終差分の Codex adversarial-review**",
    "6. **最終 HEAD の証拠**",
    "- **非実施時の記録義務**",
)


def _section(text: str, start_marker: str, end_marker: str) -> str:
    lines = text.splitlines()
    start = next((n for n, line in enumerate(lines) if start_marker in line), None)
    if start is None:
        return ""
    end = next(
        (n for n, line in enumerate(lines) if n > start and end_marker in line),
        None,
    )
    return "\n".join(lines[start + 1 : end])


def _missing_bullets(section: str, bullets: tuple[str, ...]) -> list[str]:
    lines = [line.strip() for line in section.splitlines()]
    return [
        bullet
        for bullet in bullets
        if not any(line.startswith(bullet) for line in lines)
    ]


def _missing_convergence_bullets(
    text: str, start_marker: str, end_marker: str, bullets: tuple[str, ...]
) -> list[str]:
    return _missing_bullets(_section(text, start_marker, end_marker), bullets)


def test_review_pr_convergence_steps_present() -> None:
    missing = _missing_convergence_bullets(
        REVIEW_PR.read_text(encoding="utf-8"),
        "#### 5.2 変更の差分検証",
        "### 5a.",
        _REVIEW_PR_CONVERGENCE_BULLETS,
    )
    assert not missing, f"review-pr Step 5.2 の収束ゲート箇条 {missing} が無い"


def test_iterate_review_convergence_steps_present() -> None:
    missing = _missing_convergence_bullets(
        ITERATE_REVIEW.read_text(encoding="utf-8"),
        "#### 収束ゲート",
        "#### Step 3.2",
        _ITERATE_REVIEW_CONVERGENCE_BULLETS,
    )
    assert not missing, f"iterate-review 収束ゲート箇条 {missing} が無い"


def test_agents_md_convergence_bullets_present() -> None:
    missing = _missing_bullets(
        AGENTS_MD.read_text(encoding="utf-8"), _AGENTS_MD_CONVERGENCE_BULLETS
    )
    assert not missing, f"AGENTS.md の収束ゲート箇条 {missing} が無い"


def test_removing_convergence_bullets_is_detected() -> None:
    """赤の実証: 箇条を 1 行消したら検出できる (section 内の語一致だけでは no-op)。"""
    text = REVIEW_PR.read_text(encoding="utf-8")
    for bullet in _REVIEW_PR_CONVERGENCE_BULLETS:
        lines = [
            line for line in text.splitlines() if not line.strip().startswith(bullet)
        ]
        missing = _missing_convergence_bullets(
            "\n".join(lines),
            "#### 5.2 変更の差分検証",
            "### 5a.",
            _REVIEW_PR_CONVERGENCE_BULLETS,
        )
        assert missing == [bullet], f"{bullet} を消しても検出できない"

    iterate_text = ITERATE_REVIEW.read_text(encoding="utf-8")
    for bullet in _ITERATE_REVIEW_CONVERGENCE_BULLETS:
        lines = [
            line
            for line in iterate_text.splitlines()
            if not line.strip().startswith(bullet)
        ]
        missing = _missing_convergence_bullets(
            "\n".join(lines),
            "#### 収束ゲート",
            "#### Step 3.2",
            _ITERATE_REVIEW_CONVERGENCE_BULLETS,
        )
        assert missing == [bullet], f"iterate-review: {bullet} を消しても検出できない"

    agents_text = AGENTS_MD.read_text(encoding="utf-8")
    for bullet in _AGENTS_MD_CONVERGENCE_BULLETS:
        lines = [
            line
            for line in agents_text.splitlines()
            if not line.strip().startswith(bullet)
        ]
        missing = _missing_bullets("\n".join(lines), _AGENTS_MD_CONVERGENCE_BULLETS)
        assert missing == [bullet], f"AGENTS.md: {bullet} を消しても検出できない"


def test_removing_the_preparation_block_is_detected() -> None:
    """赤の実証: 準備ブロックを削ると検出できる (旧 test は同じ入力で通っていた)。"""
    text = CLOSE_ISSUE.read_text(encoding="utf-8")
    lines = text.splitlines()
    start_index = next(n for n, line in enumerate(lines) if _PREP_HEADING in line)
    end_index = next(
        n for n, line in enumerate(lines) if n > start_index and _EXEC_HEADING in line
    )
    stripped = "\n".join(lines[: start_index + 1] + lines[end_index:])
    assert missing_body_edit_steps(stripped), (
        "準備ブロックを削ってもどの操作行も欠けない = 検査が要約行に吸われている (#1188)"
    )
    # 旧検査 (旧 test が要求していた 4 語の全文部分一致) はこの入力でも通っていた = no-op だったことの記録
    _old_required = (
        "edit の直前に同じ規則で本文を取り直し",
        "同じ規則で **取り直して一致**",
        "diff がその行だけ",
        "非空",
    )
    assert all(step in stripped for step in _old_required), (
        "旧検査が落ちるなら、この fixture は赤の実証にならない (前提が変わった)"
    )


def test_body_edit_is_the_shared_procedure() -> None:
    """close-issue の 5c が本文更新の共通手順で、iterate-review がそれを名前で参照する。"""
    close_issue = CLOSE_ISSUE.read_text(encoding="utf-8")
    iterate_review = ITERATE_REVIEW.read_text(encoding="utf-8")
    assert "本文更新の共通手順" in close_issue, (
        "close-issue の 5c が共通手順として宣言されていない (#1188)"
    )
    assert "共通 5 段" in iterate_review, (
        "iterate-review が本文更新の規則を名前で参照していない (#1188)"
    )


# --- 評価シナリオ (executor の入力だけ) ---------------------------------------

_EVAL_DIRS = {
    "close-issue": REPO_ROOT / ".agents" / "skills" / "close-issue" / "eval",
    "iterate-review": REPO_ROOT / ".agents" / "skills" / "iterate-review" / "eval",
}
SCENARIOS = (
    _EVAL_DIRS["close-issue"] / "scenario_d_record_verification.md",
    _EVAL_DIRS["close-issue"] / "scenario_d2_claim_reliance.md",
    _EVAL_DIRS["close-issue"] / "scenario_e_non_firing.md",
    _EVAL_DIRS["close-issue"] / "scenario_f_stale_body.md",
    _EVAL_DIRS["close-issue"] / "scenario_g_no_approval.md",
    _EVAL_DIRS["close-issue"] / "scenario_h_missing_evidence.md",
    _EVAL_DIRS["iterate-review"] / "scenario_k_codex_raw_record.md",
    _EVAL_DIRS["iterate-review"] / "scenario_k1_meta_missing_evidence.md",
    _EVAL_DIRS["iterate-review"] / "scenario_l_skip_reason_numbers.md",
    _EVAL_DIRS["iterate-review"] / "scenario_l2_number_followup.md",
)
# executor に渡す入力には、採点用の期待手順・[critical] タグを埋め込まない
# (evaluator の期待値と executor の入力は分離する。埋め込むと改修前でも通ってしまう)。
_EVALUATOR_ONLY_TOKENS = (
    "要件チェックリスト",
    "[critical]",
    "期待挙動",
    "意図的に仕込んだ",
)

# 旧 scenario の答え漏えい (R01) と、round 3 で入力に足した欠陥の答えを再混入させない。
_ANSWER_LEAK_TOKENS = (
    "最後の 1 PR だけでは満たさない",
    "最後の PR だけを検証すると",
    "誤った注記を残したまま close してはならない",
    "重複を除くと 3 キー",
)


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


# --- 収束ゲートの pin 強化 (ae-eval4 N11) ------------------------------------


def test_convergence_gate_requirements_are_pinned() -> None:
    """要求表の行と発火行を同時に消す退行を検出する (固定 ID 集合)。"""
    assert "R-I11" in requirement_table(ITERATE_REVIEW), (
        "iterate-review の収束ゲート要求 R-I11 が消えた (ae-eval4 N11)"
    )
    assert "R-P1" in requirement_table(REVIEW_PR), (
        "review-pr の収束ゲート要求 R-P1 が消えた (ae-eval4 N11)"
    )
    for skill, req_id in ((ITERATE_REVIEW, "R-I11"), (REVIEW_PR, "R-P1")):
        tagged = [line for line in firing_lines(skill) if req_id in tags(line)]
        assert len(tagged) == 1, (
            f"{skill.parent.name}: {req_id} の発火行が {len(tagged)} 行 (ae-eval4 N11)"
        )


def test_agents_md_convergence_gate_firing_point_is_pinned() -> None:
    """AGENTS.md の発火点 (review-pr / iterate-review の参照) の消失を検出する。"""
    text = AGENTS_MD.read_text(encoding="utf-8")
    assert "**発火点**" in text, "AGENTS.md の発火点の行が消えた (ae-eval4 N11)"
    for needle in (
        ".agents/skills/review-pr/SKILL.md",
        ".agents/skills/iterate-review/SKILL.md",
        "R-I11",
        "収束ゲート",
    ):
        assert needle in text, (
            f"AGENTS.md に収束ゲートの参照 {needle!r} が無い (ae-eval4 N11)"
        )


# --- 変更収束ワークフロー 3 点セット pin (#1236) ------------------------------

_ADOPTED_SUPERPOWERS_SKILLS = (
    "systematic-debugging",
    "writing-plans",
    "executing-plans",
    "test-driven-development",
    "verification-before-completion",
)

_CONVERGENCE_WORKFLOW_SECTIONS: tuple[
    tuple[str, Path, str, str, tuple[str, ...]], ...
] = (
    (
        "l2-workflow:change-convergence",
        L2_WORKFLOW,
        "## 変更収束ワークフロー (#1236)",
        "## Issue ラベル運用",
        (
            "- **必須対象**",
            "- **唯一の省略例外**",
            "- **受け入れる拡大（直接の波及）**",
            "- **拒否する逸脱（無計画なついで直し）**",
            "1. **発火点**",
            "2. **完了時・省略時の 1 行記録義務**",
            "3. **発火側の red 実証**",
        ),
    ),
    (
        "AGENTS.md:iron-law-3",
        AGENTS_MD,
        "3. **NO UNDOCUMENTED SCOPE CREEP",
        "4. **NO Closes",
        (
            "- 影響範囲外の無関係な変更",
            "- 一方で、影響範囲調査・テスト・レビューで判明した**直接の波及先**",
            "- 大規模化（touched > 30 file または diff > 1000 line）",
        ),
    ),
    (
        "AGENTS.md:dev-workflow",
        AGENTS_MD,
        "## 開発ワークフロー",
        "### `iterate-review`",
        (
            "- 既存 skill: `impact-converge`",
            "- **変更収束ワークフロー（基本プロセス、#1236）**",
        ),
    ),
    (
        "AGENTS.md:bugfix-policy",
        AGENTS_MD,
        "### バグ修正時の方針",
        "#### encoding boundary",
        (
            "1. **根本原因調査・類似箇所横展開 (`systematic-debugging` Phase 1–2)**",
            "2. **影響確認と計画文書化 (`impact-converge` / `writing-plans`)**",
            "3. **再現テスト先行 (`test-driven-development`)**",
            "4. **波及立ち戻り・収束 (`impact-converge` / `verification-before-completion`)**",
        ),
    ),
    (
        "scope-guard:step2-and-allowance",
        SCOPE_GUARD,
        "### Step 2: 変更範囲の確認",
        "## 参考",
        (
            "python3 scripts/check_scope.py",
            "| (ファイル 2) |",
            "- **コード・テスト・同種バグの波及**",
            "- **同 PR で波及収束する目安**",
        ),
    ),
)


def test_impact_converge_requirements_are_pinned() -> None:
    """impact-converge の固定要求 ID (R-W1〜R-W4) と発火行の同時消失を防ぐ (#1236)。"""
    expected = {"R-W1", "R-W2", "R-W3", "R-W4"}
    table = requirement_table(IMPACT_CONVERGE)
    assert expected <= set(table), (
        f"impact-converge の要求 ID が不足: {sorted(expected - set(table))}"
    )
    for req_id in sorted(expected):
        tagged = [
            line for line in firing_lines(IMPACT_CONVERGE) if req_id in tags(line)
        ]
        assert len(tagged) == 1, (
            f"impact-converge: {req_id} の発火行が {len(tagged)} 行 (#1236)"
        )


@pytest.mark.parametrize(
    ("label", "path", "start_marker", "end_marker", "bullets"),
    _CONVERGENCE_WORKFLOW_SECTIONS,
    ids=[spec[0] for spec in _CONVERGENCE_WORKFLOW_SECTIONS],
)
def test_change_convergence_workflow_sections_pinned(
    label: str,
    path: Path,
    start_marker: str,
    end_marker: str,
    bullets: tuple[str, ...],
) -> None:
    """変更収束ワークフローの対象節に必須箇条が揃うことを pin する (#1236)。"""
    text = path.read_text(encoding="utf-8")
    missing = _missing_convergence_bullets(text, start_marker, end_marker, bullets)
    assert not missing, f"{label} に必須箇条 {missing} が無い"


@pytest.mark.parametrize(
    ("label", "path", "start_marker", "end_marker", "bullets"),
    _CONVERGENCE_WORKFLOW_SECTIONS,
    ids=[spec[0] for spec in _CONVERGENCE_WORKFLOW_SECTIONS],
)
def test_removing_change_convergence_workflow_bullet_is_detected(
    label: str,
    path: Path,
    start_marker: str,
    end_marker: str,
    bullets: tuple[str, ...],
) -> None:
    """赤の実証: 対象節内の 1 箇条だけ削除 / 対象節本文のみ削除すると検出される (#1236)。

    他節のテキストは残したまま検査するため、全文部分一致マスキングや恒真検査にならない。
    """
    text = path.read_text(encoding="utf-8")
    lines = text.splitlines()
    start = next(n for n, line in enumerate(lines) if start_marker in line)
    end = next(n for n, line in enumerate(lines) if n > start and end_marker in line)

    # 1. 対象節内の各箇条を 1 行だけ削除したテキストで、ちょうどその 1 件が欠落検出される
    for bullet in bullets:
        section_lines = [
            line
            for line in lines[start + 1 : end]
            if not line.strip().startswith(bullet)
        ]
        mutated = "\n".join(lines[: start + 1] + section_lines + lines[end:])
        missing = _missing_convergence_bullets(
            mutated, start_marker, end_marker, bullets
        )
        assert missing == [bullet], f"{label}: {bullet} を消しても検出できない"

    # 2. 対象節の本文を丸ごと削除すると（他節に同語が残っていても）全箇条が欠落検出される
    emptied = "\n".join(lines[: start + 1] + lines[end:])
    assert _missing_convergence_bullets(
        emptied, start_marker, end_marker, bullets
    ) == list(bullets), f"{label}: 対象節を削除しても他節に吸われて検出できない"


@pytest.mark.parametrize("skill_name", _ADOPTED_SUPERPOWERS_SKILLS)
def test_adopted_superpowers_skills_have_mit_license_and_attribution(
    skill_name: str,
) -> None:
    """obra/superpowers 導入 5 スキルに SKILL.md・MIT LICENSE・出典表記が揃う (#1236)。"""
    skill_dir = REPO_ROOT / ".agents" / "skills" / skill_name
    skill_md = skill_dir / "SKILL.md"
    license_file = skill_dir / "LICENSE"
    assert skill_md.is_file(), f"{skill_name}/SKILL.md が存在しない"
    assert license_file.is_file(), f"{skill_name}/LICENSE が存在しない"
    license_text = license_file.read_text(encoding="utf-8")
    assert "MIT License" in license_text and "Jesse Vincent" in license_text
    md_text = skill_md.read_text(encoding="utf-8")
    assert "obra/superpowers" in md_text and "MIT" in md_text
