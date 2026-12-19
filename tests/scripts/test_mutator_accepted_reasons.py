"""gui/mutator.accepted.json の reason にソース行番号を書かない規約の検査 (#S1-3 / Refs #1199)。

accept の `reason` にソース行番号を書くと、行の増減で参照先が必ず腐る (#1199)。
`reason` は関数名・条件式・シンボル名で書き、行番号は書かない。
`where` は mutator が自動生成する位置情報なので検査対象外とする。
"""

from __future__ import annotations

import json
import re
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
ACCEPTED_PATH = REPO_ROOT / "gui" / "mutator.accepted.json"

# file:line / 単独の :123 (:123-456, :12:34 を含む) / line 123 / lines 123-456
_LINE_REF_RE = re.compile(
    r"""
    [\w/.-]+\.(?:tsx?|md|json):\d+   # Foo.tsx:123 / Foo.ts:12:34
    | (?<![\w:#])[:：]\d+            # :123 / :123-456 / :12:34
    | \blines?\s+\d+                 # line 123 / lines 123-456
    """,
    re.VERBOSE | re.IGNORECASE,
)


def test_reason_has_no_line_number_reference() -> None:
    """全 entry の reason が行番号を含まない (関数名・条件式で書く)。"""
    entries = json.loads(ACCEPTED_PATH.read_text(encoding="utf-8"))
    assert entries, "mutator.accepted.json が空"
    offenders: list[str] = []
    for key, entry in entries.items():
        reason = entry.get("reason", "")
        assert reason, f"{key}: reason が空"
        match = _LINE_REF_RE.search(reason)
        if match:
            offenders.append(f"{key}: {match.group(0)!r} ({reason})")
    assert not offenders, (
        "reason にソース行番号が含まれている。行番号はソース変更で腐るため、"
        "関数名・条件式・シンボル名で書き直すこと:\n" + "\n".join(offenders)
    )
