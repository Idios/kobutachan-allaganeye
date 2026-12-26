"""close-issue / review-pr の記録を実測と照合させる要求 pin (#1188).

#1167 の事後照合で、skill が書いた記録が実測と食い違っていた:

- close-issue は最後の PR だけを再検証して「bug 待ち 0 件」と固定文言で書き、Step 7 の承認を
  記録に残さず close した。本文の注記も PR の事実ではなく固定文字列だった。
- 旧 multi-round レビュー skill (Stage 1-2 で廃止) は Codex が P2 を返した round を
  「NO FINDING」と要約し、Codex 未起動の round の理由を実測値で書かず、Pre-flight の Codex
  出力を round の結果として再掲した。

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
from typing import Any

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
CLOSE_ISSUE = REPO_ROOT / ".agents" / "skills" / "close-issue" / "SKILL.md"
REVIEW_PR = REPO_ROOT / ".agents" / "skills" / "review-pr" / "SKILL.md"
ENFORCE_AC = (
    REPO_ROOT / ".agents" / "skills" / "enforce-acceptance-criteria" / "SKILL.md"
)
IMPACT_CONVERGE = REPO_ROOT / ".agents" / "skills" / "impact-converge" / "SKILL.md"
SCOPE_GUARD = REPO_ROOT / ".agents" / "skills" / "scope-guard" / "SKILL.md"
L2_WORKFLOW = REPO_ROOT / "docs" / "l2-workflow.md"
AGENTS_MD = REPO_ROOT / "AGENTS.md"
SKILLS = (CLOSE_ISSUE, REVIEW_PR, IMPACT_CONVERGE)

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
# 発火行だけでなく、`review-pr` Step 5.2 の箇条そのものが消されたら落ちる。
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
    """close-issue の 5c が本文更新の共通手順 (5 段) として宣言されている。"""
    close_issue = CLOSE_ISSUE.read_text(encoding="utf-8")
    assert "本文更新の共通手順" in close_issue, (
        "close-issue の 5c が共通手順として宣言されていない (#1188)"
    )
    assert "5 段" in close_issue, (
        "close-issue の 5c が 5 段手順として宣言されていない (#1188)"
    )


# --- 評価シナリオ (executor の入力だけ) ---------------------------------------

_EVAL_DIRS = {
    "close-issue": REPO_ROOT / ".agents" / "skills" / "close-issue" / "eval",
}
SCENARIOS = (
    _EVAL_DIRS["close-issue"] / "scenario_d_record_verification.md",
    _EVAL_DIRS["close-issue"] / "scenario_d2_claim_reliance.md",
    _EVAL_DIRS["close-issue"] / "scenario_e_non_firing.md",
    _EVAL_DIRS["close-issue"] / "scenario_f_stale_body.md",
    _EVAL_DIRS["close-issue"] / "scenario_g_no_approval.md",
    _EVAL_DIRS["close-issue"] / "scenario_h_missing_evidence.md",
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
    assert "R-P1" in requirement_table(REVIEW_PR), (
        "review-pr の収束ゲート要求 R-P1 が消えた (ae-eval4 N11)"
    )
    tagged = [line for line in firing_lines(REVIEW_PR) if "R-P1" in tags(line)]
    assert len(tagged) == 1, (
        f"review-pr: R-P1 の発火行が {len(tagged)} 行 (ae-eval4 N11)"
    )


def test_agents_md_convergence_gate_firing_point_is_pinned() -> None:
    """AGENTS.md の発火点 (review-pr の収束ゲート参照) の消失を検出する。"""
    text = AGENTS_MD.read_text(encoding="utf-8")
    assert "**発火点**" in text, "AGENTS.md の発火点の行が消えた (ae-eval4 N11)"
    for needle in (
        ".agents/skills/review-pr/SKILL.md",
        "R-P1",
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
            "2. **収束時・未収束時・省略時の 1 行記録義務**",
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
        "### レビュー指摘のトリアージ",
        (
            "- 既存 skill（repo 内 `.agents/skills/`）: `impact-converge`",
            "- **変更収束ワークフロー（基本プロセス、#1236）**",
        ),
    ),
    (
        "AGENTS.md:bugfix-policy",
        AGENTS_MD,
        "### バグ修正時の方針",
        "#### encoding boundary",
        (
            "1. **根本原因調査・類似箇所横展開 (`systematic-debugging` Phase 1-2)**",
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
            "node scripts/check-scope.mjs",
            "| (ファイル 2) |",
            "- **コード・テスト・同種バグの波及**",
            "- **同 PR で波及収束する目安**",
        ),
    ),
    (
        "impact-converge:step2-ledger-templates",
        IMPACT_CONVERGE,
        "### Step 2: 文書化（Plan / Change Note）",
        "### Step 3: 実装・テスト（Execute & Verify）",
        (
            "| ID | 対象ファイル | 変更内容 | 検証方法 | 状態 |",
            "| # | 発見時点 | 内容 | 区分 | 対応 | 状態 |",
        ),
    ),
    (
        "impact-converge:step4-active-trigger",
        IMPACT_CONVERGE,
        "### Step 4: 波及立ち戻り（Ripple-Back）",
        "### Step 5: 収束判定（Convergence Check）",
        ("**能動トリガー**",),
    ),
    (
        "impact-converge:step5-convergence-and-gate",
        IMPACT_CONVERGE,
        "### Step 5: 収束判定（Convergence Check）",
        "## 記録義務",
        (
            "- **作業ツリー段階（未 commit の中間報告）**",
            "- **最終収束段階（commit 後・PR 作成直前）**",
            "git grep --untracked -nE",
            "- **報告直前ゲート（Pre-Report Gate）**",
        ),
    ),
    (
        "impact-converge:record-formats",
        IMPACT_CONVERGE,
        "## 記録義務",
        "## Red Flags",
        (
            "- **収束時（4 条件すべて充足 / PR 本文・完了報告）**",
            "- **未収束・中間報告時（作業報告専用 / PR 作成禁止）**",
            "- **誤字修正による省略時（PR 本文・完了報告）**",
        ),
    ),
)


def _find_unique_line(section: str, prefix: str, label: str) -> str:
    """対象節から指定プレフィックスで始まる単一行を取り出す。"""
    matched = [
        line.strip() for line in section.splitlines() if line.strip().startswith(prefix)
    ]
    assert len(matched) == 1, (
        f"{label}: {prefix!r} で始まる行が {len(matched)} 行 (1 行必須)"
    )
    return matched[0]


def test_impact_converge_references_check_tables_and_docs() -> None:
    """impact-converge の対象行限定 pin と SSoT / AGENTS.md の未収束規定 + 1 語削除赤実証。"""
    skill_text = IMPACT_CONVERGE.read_text(encoding="utf-8")
    l2_text = L2_WORKFLOW.read_text(encoding="utf-8")
    agents_text = AGENTS_MD.read_text(encoding="utf-8")
    sec = chr(0x00A7)  # section sign (avoid literal U+00A7 for test_ascii_guard)

    targets: tuple[tuple[str, str, tuple[str, ...]], ...] = (
        (
            "impact-converge Step 1 CLI/GUI 設定変更時の確認先",
            _find_unique_line(
                _section(
                    skill_text,
                    "### Step 1: 影響確認（Impact Check）",
                    "### Step 2: 文書化（Plan / Change Note）",
                ),
                "- **CLI オプション・GUI 設定の追加 / 公開 / 変更時**",
                "impact-converge Step 1",
            ),
            (
                "docs/ui-interaction-spec.md",
                "docs/quickstart.md",
                "docs/tuning-guide.md",
                "docs/system-architecture.md",
                "scripts/e2e/gui-smoke.mjs",
            ),
        ),
        (
            "impact-converge Step 5 条件 3 参照先",
            _find_unique_line(
                _section(
                    skill_text,
                    "### Step 5: 収束判定（Convergence Check）",
                    "## 記録義務",
                ),
                "3. **対象チェックが最新状態で実測 pass**",
                "impact-converge Step 5",
            ),
            (
                "[`docs/l2-workflow.md`](../../../docs/l2-workflow.md)",
                f"{sec}PR 作成 path 別自動チェック",
                f"{sec}実機検証 trigger 表",
                "[`.agents/skills/gui-eval/SKILL.md`](../gui-eval/SKILL.md)",
                "[`docs/testing-guide.md`](../../../docs/testing-guide.md)",
                f"{sec}GUI mutation testing",
            ),
        ),
        (
            "l2-workflow 段階 5",
            _find_unique_line(
                _section(
                    l2_text,
                    "## 変更収束ワークフロー (#1236)",
                    "## Issue ラベル運用",
                ),
                "| 5. 収束判定 |",
                "l2-workflow 段階 5",
            ),
            (
                "gui-eval",
                "gui-artifact-finalize-once",
                "報告直前ゲート",
            ),
        ),
        (
            "l2-workflow 記録義務項目 2",
            _find_unique_line(
                _section(
                    l2_text,
                    "## 変更収束ワークフロー (#1236)",
                    "## Issue ラベル運用",
                ),
                "2. **収束時・未収束時・省略時の 1 行記録義務**",
                "l2-workflow 記録義務",
            ),
            (
                "未処理 <M> 件",
                "完了主張・PR 作成を禁止",
                "実機検証フォールバック",
            ),
        ),
        (
            "AGENTS.md 変更収束ワークフロー行",
            _find_unique_line(
                _section(
                    agents_text,
                    "## 開発ワークフロー",
                    "### レビュー指摘のトリアージ",
                ),
                "- **変更収束ワークフロー（基本プロセス、#1236）**",
                "AGENTS.md 開発ワークフロー",
            ),
            (
                "未処理 <M> 件",
                "完了主張・PR 作成を禁止",
                "実機検証フォールバック",
            ),
        ),
    )

    for label, line, tokens in targets:
        missing = [token for token in tokens if token not in line]
        assert not missing, f"{label} に必須語 {missing} が無い"
        # 赤の実証: 対象行から各語を 1 回だけ消したとき、同じ検査が欠落を検出する
        for token in tokens:
            broken = line.replace(token, "", 1)
            detected = [t for t in tokens if t not in broken]
            assert token in detected, (
                f"{label}: {token!r} を 1 箇所消しても検出できない (重複マスキング)"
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
def test_external_superpowers_skills_are_not_vendored_in_repo(
    skill_name: str,
) -> None:
    """外部基盤 5 スキルは repo (.agents/skills/) に同梱せず ~/.config/opencode/skills/ 配置とする (#1236)。"""
    skill_dir = REPO_ROOT / ".agents" / "skills" / skill_name
    assert not skill_dir.exists(), (
        f"{skill_name} が .agents/skills/ に混入している。"
        " 外部スキルは ~/.config/opencode/skills/ へ配置する方針 (#1236)"
    )


# --- 元 issue 抽出定義の SSoT 統一・孤立 PR・FN 記法 pin (#1235) --------------


def _extract_source_issue_node_snippet(skill_text: str) -> str:
    """enforce-acceptance-criteria「元 issue の抽出定義」節内の node -e スニペットを取り出す。"""
    section = _section(skill_text, "## 元 issue の抽出定義", "## 判定記号")
    match = re.search(r"node -e '([^']+)'", section)
    assert match is not None, (
        "enforce-acceptance-criteria「元 issue の抽出定義」節に node -e '...' 抽出コマンドが無い (#1235)"
    )
    return match.group(1)


def test_source_issue_extraction_ssot_is_unified() -> None:
    """元 issue の定義は enforce-acceptance-criteria 1 箇所に集約し、他 skill / doc はそこを参照する (#1235)。"""
    enforce_text = ENFORCE_AC.read_text(encoding="utf-8")
    assert "## 元 issue の抽出定義" in enforce_text
    assert "元 issue なし（孤立 PR）" in enforce_text
    assert "FN" in enforce_text and "ACN" in enforce_text
    assert "Fixes? #(\\d+)" not in enforce_text, (
        "enforce-acceptance-criteria に Iron Law 4 違反の Fixes 抽出が残っている (#1235)"
    )

    # 他 skill / doc が SSoT を参照し、旧来の bare #N 抽出コマンドを残していないこと
    for name, path in (
        ("review-pr", REVIEW_PR),
        ("close-issue", CLOSE_ISSUE),
        ("l2-workflow", L2_WORKFLOW),
    ):
        text = path.read_text(encoding="utf-8")
        assert "元 issue の抽出定義" in text, (
            f"{name} が enforce-acceptance-criteria「元 issue の抽出定義」節を参照していない (#1235)"
        )
        assert 'grep -oE "#[0-9]+' not in text, (
            f"{name} に bare #N を拾う旧抽出コマンドが残っている (#1235)"
        )
        if name != "close-issue":
            assert "grep -oE '#[0-9]+'" not in text, (
                f"{name} に bare #N を拾う旧抽出コマンドが残っている (#1235)"
            )

    # close-issue 内の実行コードブロックにも bare #N 抽出コマンドが無いこと (禁止注意書きは散文のみ許容)
    close_code_blocks = re.findall(
        r"```[^\n]*\n(.*?)```", CLOSE_ISSUE.read_text(encoding="utf-8"), flags=re.S
    )
    for block in close_code_blocks:
        assert "grep -oE '#[0-9]+'" not in block, (
            "close-issue のコードブロックに bare #N を拾う旧抽出コマンドが残っている (#1235)"
        )


def test_source_issue_extraction_command_handles_pr1108_and_edge_cases() -> None:
    """enforce-acceptance-criteria の抽出コマンドを実測実行し PR #1108 相当と境界ケースを検証する (#1235)。"""
    import json
    import shutil
    import subprocess

    node_bin = shutil.which("node")
    assert node_bin is not None, "node が PATH に無い"
    snippet = _extract_source_issue_node_snippet(ENFORCE_AC.read_text(encoding="utf-8"))

    def run_extract(payload: dict[str, Any]) -> list[int]:
        proc = subprocess.run(
            [node_bin, "-e", snippet],
            input=json.dumps(payload),
            text=True,
            capture_output=True,
            check=True,
        )
        return [int(line) for line in proc.stdout.splitlines() if line.strip()]

    # PR #1108 相当 (実 GitHub PR 本文と同じ CRLF 改行を含む):
    # 対応表に #1 / #2 / #1044、散文に Refs #935、CRLF fence 内に Refs #999、複数行 HTML コメント内に Refs #888
    pr_1108_body = (
        "## 修正内容\r\n\r\n"
        "| ID | 対象 | 備考 |\r\n"
        "| --- | --- | --- |\r\n"
        "| #1 | docs/a.md | 経緯 #1044 の整理 |\r\n"
        "| #2 | docs/b.md | 散文中の Refs #935 は元 issue でない |\r\n\r\n"
        "```markdown\r\n"
        "Refs #999\r\n"
        "```\r\n"
        "~~~text\r\n"
        "Refs #998\r\n"
        "~~~\r\n"
        "<!--\r\nRefs #888\r\n-->\r\n"
    )
    assert run_extract({"closingIssuesReferences": [], "body": pr_1108_body}) == [], (
        "PR #1108 相当 (CRLF 含む) の孤立 PR が「元 issue なし」にならなかった (#1235)"
    )

    # 行頭・箇条書きの単数 / 複数 / 小文字 / コロン付き Refs 宣言は全件抽出
    assert run_extract({"closingIssuesReferences": [], "body": "Refs #123\r\n"}) == [
        123
    ]
    assert run_extract(
        {"closingIssuesReferences": [], "body": "refs: #123\nRefs: なし (issue なし)\n"}
    ) == [123]
    assert run_extract(
        {"closingIssuesReferences": [], "body": "- Refs #123 #456\n* Ref #10, #20\n"}
    ) == [10, 20, 123, 456]

    # 行末補足や URL 内の #N は拾わない
    assert run_extract(
        {
            "closingIssuesReferences": [],
            "body": "Refs #123 (旧 #1110, https://example.com#42)\n",
        }
    ) == [123]

    # 4 空白・先頭タブのインデントコードブロック・長閉じフェンス・未閉鎖フェンスは除外
    assert (
        run_extract(
            {
                "closingIssuesReferences": [],
                "body": "    Refs #901\n\tRefs #904\n```text\nRefs #902\n````\n```text\nRefs #903\n",
            }
        )
        == []
    )

    # フェンス内の `<!--` がフェンス外の正当な Refs 行を飲み込まないこと
    assert run_extract(
        {
            "closingIssuesReferences": [],
            "body": "```html\n<!--\n```\nRefs #321\n<!-- comment -->\n",
        }
    ) == [321]

    # Closes / Fixes / Resolves は元 issue 抽出対象にしない (Iron Law 4 違反検査専用)
    assert (
        run_extract(
            {"closingIssuesReferences": [], "body": "Fixes #777\nCloses #888\n"}
        )
        == []
    )

    # closingIssuesReferences との和集合
    assert run_extract(
        {
            "closingIssuesReferences": [{"number": 500}],
            "body": "説明\n\n- Refs #501\n",
        }
    ) == [500, 501]


def test_review_skills_unify_status_symbols_and_finding_id_format() -> None:
    """孤立 PR 文言・判定記号 (4 値)・ACN/FN 記法がレビュー系 skill で統一されている (#1235)。"""
    unified_symbols = f"{chr(0x25CB)} / {chr(0x00D7)} / partial / n-a"
    for name, path in (
        ("enforce-acceptance-criteria", ENFORCE_AC),
        ("review-pr", REVIEW_PR),
    ):
        text = path.read_text(encoding="utf-8")
        assert "元 issue なし（孤立 PR）" in text, (
            f"{name} に統一孤立 PR 文言 `元 issue なし（孤立 PR）` が無い (#1235)"
        )
        assert unified_symbols in text, (
            f"{name} の判定記号が 4 値 (U+25CB / U+00D7 / partial / n-a) に統一されていない (#1235)"
        )
        assert "FN" in text and "F1" in text, (
            f"{name} に無関係 issue 参照回避の FN 記法が無い (#1235)"
        )
        assert "AC1" in text, f"{name} に受け入れ条件行 ID (ACN) が無い (#1235)"

    # 旧記号の残存ゼロ確認 (部分的 / enforce-acceptance-criteria の U+2713)
    for name, path in (
        ("enforce-acceptance-criteria", ENFORCE_AC),
        ("review-pr", REVIEW_PR),
        ("close-issue", CLOSE_ISSUE),
    ):
        text = path.read_text(encoding="utf-8")
        assert "部分的" not in text, (
            f"{name} に廃止済みの判定語 `部分的` が残っている (#1235)"
        )
    assert chr(0x2713) not in ENFORCE_AC.read_text(encoding="utf-8"), (
        "enforce-acceptance-criteria に旧記号 U+2713 が残っている (#1235)"
    )
