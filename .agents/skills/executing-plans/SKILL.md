---
name: executing-plans
description: Use when executing an implementation plan task-by-task in the current session, with TDD, plan ripple-back on discovered impacts, and fresh verification before completion
license: MIT
---

# Executing Plans

> **Upstream attribution**: Adapted from [`obra/superpowers`](https://github.com/obra/superpowers/tree/522986dabe61efd8bee711a6ffe30df679cf6195/skills/executing-plans) (`v7.1.0`, MIT License; see `LICENSE` in this directory). Adapted for Allagan Eye: removed external bash helper dependencies (`sdd-workspace` / `task-start` / `task-done` / `review-package`), replaced silent `Ruling:` ledger overrides with `impact-converge` plan ripple-back, and integrated with `review-pr` / `iterate-review`.

Execute an approved implementation plan task by task in the current session: follow TDD per task, return to the plan document whenever ripples or discrepancies appear, verify every step with fresh command output, and conclude with an independent whole-branch review.

**Core principle:** The plan captures the design and impact scope. Execute it faithfully, prove each step with a test you watched fail and then pass, update the plan whenever ripples emerge, and leave verifiable evidence on the final HEAD.

**Never on main or develop:** If `git branch --show-current` prints `main`, `master`, or `develop-*`, create a dedicated feature branch (or git worktree) off the active `develop-x.x.x` branch before touching any file (per `docs/l2-workflow.md` §PR 規約).

**Stop conditions:** Stop and ask the user (`AskUserQuestion`) when encountering:

- An irreversible or destructive operation
- A security-sensitive action or bulk operation (≥ 3 items, Iron Law 2)
- An ambiguous design choice (Iron Law 5)
- Scope expansion beyond direct ripples (unrelated improvements or > 30 files / > 1000 lines requiring Phase split — `scope-guard`)
- A plan so broken that every path forward is a guess

## When to Use

- You have an approved plan document (`docs/superpowers/plans/YYYY-MM-DD-*.md` from `writing-plans`) or a minimum 5-line change note (`impact-converge`).
- You are executing tasks inline in the current session (with optional fresh subagent review at the end).

## The Process

```dot
digraph process {
    rankdir=TB;

    subgraph cluster_per_task {
        label="Per Task";
        "Read task spec and interfaces from plan" [shape=box];
        "Work steps in order: TDD (RED -> GREEN -> REFACTOR)" [shape=box];
        "Output matches Expected and no new ripples?" [shape=diamond];
        "Code wrong -> systematic-debugging" [shape=box];
        "Ripple or plan gap -> return to plan doc & update ledger (impact-converge)" [shape=box];
        "Run task tests & verify output (verification-before-completion)" [shape=box];
        "Mark task done in plan ledger & commit" [shape=box];
    }

    "Setup: verify branch off develop-x.x.x, read plan + spec" [shape=box];
    "More tasks or open ripples remain?" [shape=diamond];
    "Run full path-based checks + independent whole-branch review" [shape=box];
    "Review findings -> ripple-back to plan, fix with TDD, re-verify" [shape=box];
    "All checks green & ripples converged -> Pre-flight & PR" [shape=box style=filled fillcolor=lightgreen];

    "Setup: verify branch off develop-x.x.x, read plan + spec" -> "Read task spec and interfaces from plan";
    "Read task spec and interfaces from plan" -> "Work steps in order: TDD (RED -> GREEN -> REFACTOR)";
    "Work steps in order: TDD (RED -> GREEN -> REFACTOR)" -> "Output matches Expected and no new ripples?";
    "Output matches Expected and no new ripples?" -> "Code wrong -> systematic-debugging" [label="code bug"];
    "Output matches Expected and no new ripples?" -> "Ripple or plan gap -> return to plan doc & update ledger (impact-converge)" [label="ripple / gap"];
    "Code wrong -> systematic-debugging" -> "Work steps in order: TDD (RED -> GREEN -> REFACTOR)";
    "Ripple or plan gap -> return to plan doc & update ledger (impact-converge)" -> "Work steps in order: TDD (RED -> GREEN -> REFACTOR)";
    "Output matches Expected and no new ripples?" -> "Run task tests & verify output (verification-before-completion)" [label="yes"];
    "Run task tests & verify output (verification-before-completion)" -> "Mark task done in plan ledger & commit";
    "Mark task done in plan ledger & commit" -> "More tasks or open ripples remain?";
    "More tasks or open ripples remain?" -> "Read task spec and interfaces from plan" [label="yes"];
    "More tasks or open ripples remain?" -> "Run full path-based checks + independent whole-branch review" [label="no"];
    "Run full path-based checks + independent whole-branch review" -> "Review findings -> ripple-back to plan, fix with TDD, re-verify" [label="findings > 0"];
    "Review findings -> ripple-back to plan, fix with TDD, re-verify" -> "More tasks or open ripples remain?";
    "Run full path-based checks + independent whole-branch review" -> "All checks green & ripples converged -> Pre-flight & PR" [label="clean"];
}
```

## Setup

1. **Verify branch:** Run `git branch --show-current`. Ensure you are on a dedicated feature branch off `develop-x.x.x` (not `main`, `master`, or `develop-*` directly).
2. **Read the plan completely:** Read the plan document (and referenced spec, if any) before editing any file. Note Global Constraints, Review Focus, task interfaces, and existing Ripple Log entries.
3. **Load core sub-skills:**
   - `impact-converge` governs ripple-back and convergence.
   - `test-driven-development` governs every implementation step.
   - `verification-before-completion` governs every verification claim.
4. **Pre-flight interface check:** Check whether tasks that share interfaces agree on names, signatures, and file paths. If a conflict exists, update the plan document before starting Task 1.

## The Task Loop

### 1. Start the Task

- Re-read the exact task section in the plan document (do not rely on memory).
- Confirm all prerequisite tasks are marked `done`.

### 2. Work the Steps

Follow the task's steps in RED → GREEN → REFACTOR order (`test-driven-development`):

- Write the failing test first and watch it fail for the expected reason.
- Write minimal code to pass.
- Compare every command's real output against the expected result. Three outcomes:
  - **Matches:** Proceed to the next step.
  - **Code is wrong:** Use `systematic-debugging` to find and fix the root cause; never patch symptoms.
  - **Ripple or plan gap discovered:** Stop editing code immediately. Follow `impact-converge` Step 4: return to the plan document, record the ripple and affected files/tests in the Ripple Log and task ledger, verify scope alignment with `scope-guard`, and then execute the updated plan steps.

### 3. The Completion Contract

Before marking a task `done`, verify all of the following with fresh evidence in this session (`verification-before-completion`):

- Every test required by the task exists, ran after the latest edit, and passed (exit 0).
- Neighboring tests and mechanical guards affected by the changed paths ran and passed.
- Any ripple discovered during the task is recorded in the plan document and either completed or added as an open task in the ledger.

### 4. Record Progress & Commit

- Update the task status in the plan document ledger (`done`) and Ripple Log.
- Commit with `[<session-id>]` and `Refs #<issue>` (never `Closes` / `Fixes` / `Resolves`, Iron Law 4).

## Final Whole-Branch Verification & Review

After all tasks and ripple items are `done`:

1. **Run full path-based checks** per `docs/l2-workflow.md` §PR 作成 path 別自動チェック (Python / GUI / Shell / Markdown / declaration catalog / migration sweep / doc-code refs).
2. **Cross-repo grep check:** Search for stale references, renamed identifiers, or old section headers to confirm zero leftovers (`impact-converge` Step 5).
3. **Independent whole-branch review:**
   - Dispatch a fresh independent reviewer (or `codex review` + [`docs/overview-review-guide.md`](../../../docs/overview-review-guide.md)) against the full branch diff (`origin/<base>...HEAD`).
   - Do not skip fresh review by relying solely on your own reading of the diff.
4. **Fix review findings via the same loop:**
   - Record findings in the plan document's Ripple Log.
   - Fix each finding with TDD (failing test first when applicable), re-run all checks on the final HEAD, and confirm convergence.
5. **Proceed to PR creation & post-PR loop:**
   - Execute Iron Law 6 Pre-flight (`docs/l2-workflow.md` §PR 作成 Pre-flight).
   - After PR creation, run `review-pr` / `iterate-review` until converged.

## Common Rationalizations

| Excuse | Reality |
| --- | --- |
| "I remember what Task N says" | You remember a summary. Re-read the plan section for exact names and constraints. |
| "The plan's code is right, skip watching the test fail" | A test you never saw fail proves nothing. Run it first. |
| "I'll just fix this ripple quickly and update the plan later" | Unrecorded ripple fixes break traceability and miss downstream impacts. Return to the plan document first (`impact-converge`). |
| "Tests should pass, the change was trivial" | "Should" is not evidence. Run the command and read the output (`verification-before-completion`). |
| "I read my own diff carefully; independent review is redundant" | Same author, same blind spots. Always run independent review before PR / merge. |
