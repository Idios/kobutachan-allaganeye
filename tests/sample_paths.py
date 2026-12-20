"""Shared resolver for the local ``test-data/`` video set.

``test-data/`` is a gitignored directory in the repo root that holds copies of
the videos used by the slow / GT tests (see docs/testing-guide.md
"samples" section).  The directory exists only on the Windows-side clone;
WSL2 agents never have it and therefore skip these tests.
"""

from __future__ import annotations

import os
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
TEST_DATA_DIR = REPO_ROOT / "test-data"


def sample_dir(env_var: str) -> Path:
    """Return the directory for *env_var*, defaulting to the repo ``test-data/``."""
    value = os.environ.get(env_var, "")
    return Path(value) if value else TEST_DATA_DIR
