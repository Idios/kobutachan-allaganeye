---
name: writing-plans
description: Use when you have a spec or requirements for a multi-step task, before touching code
license: MIT
---

# Writing Plans

> **Upstream attribution**: Adapted from [`obra/superpowers`](https://github.com/obra/superpowers/tree/522986dabe61efd8bee711a6ffe30df679cf6195/skills/writing-plans) (`v7.1.0`, MIT License; see `LICENSE` in this directory). Adapted for Allagan Eye to use bare skill names, include an impact/ripple log (`impact-converge`), and align handoff with `executing-plans`.

## Overview

Write implementation plans for an engineer who has not seen this codebase or this spec. Assume they write idiomatic code in the project's language once they know the exact interface and the exact test, and that they will make a reasonable choice wherever the plan leaves one open. What they cannot know is what you decided: which files, which names and signatures, which values from the spec, which tests prove each task. Document those. Give them the whole plan as bite-sized tasks. DRY. YAGNI. TDD. Frequent commits.

**Announce at start:** "I'm using the writing-plans skill to create the implementation plan."

**Context:** Work on a dedicated feature branch or git worktree off the active `develop-x.x.x` branch (never directly on `main`). For small single-issue fixes, a minimum 5-line change note is allowed under `impact-converge`; for multi-step tasks, write a full plan document.

**Save plans to:** `docs/superpowers/plans/YYYY-MM-DD-<feature-name>.md`

- User preferences for plan location override this default.

## Scope & Impact Check

1. If the spec covers multiple independent subsystems, break it into separate plans or phases — one per deliverable PR (`docs/refactor-pattern.md`). Each plan should produce working, testable software on its own.
2. List the impact scope upfront across code, tests, CI workflows, documentation, and mechanical guards (`scripts/check_declarations.py`, `scripts/check_agent_migration_sweep.py`, `scripts/check_doc_code_refs.py`, `scripts/check_scope.py`, `scripts/check-markdownlint.sh`, etc.) per `impact-converge`.

## File Structure

Before defining tasks, map out which files will be created or modified and what each one is responsible for. This is where decomposition decisions get locked in.

- Design units with clear boundaries and well-defined interfaces. Each file should have one clear responsibility.
- You reason best about code you can hold in context at once, and your edits are more reliable when files are focused. Prefer smaller, focused files over large ones that do too much.
- Files that change together should live together. Split by responsibility, not by technical layer.
- In existing codebases, follow established patterns. If the codebase uses large files, don't unilaterally restructure - but if a file you're modifying has grown unwieldy, including a split in the plan is reasonable.

This structure informs the task decomposition. Each task should produce self-contained changes that make sense independently.

## Task Right-Sizing

A task is the smallest unit that carries its own test cycle and is worth a fresh reviewer's gate. When drawing task boundaries: fold setup, configuration, scaffolding, and documentation steps into the task whose deliverable needs them; split only where a reviewer could meaningfully reject one task while approving its neighbor. Each task ends with an independently testable deliverable.

## Step Granularity

**Each step is one action with a checkable result:**

- "Write the failing test" - step
- "Run it to make sure it fails" - step
- "Implement the minimal code to make the test pass" - step
- "Run the tests and make sure they pass" - step
- "Commit" - step

## Plan Document Header

**Every plan MUST start with this header:**

```markdown
# [Feature Name] Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `impact-converge` and `executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. When implementation or testing reveals ripples, return to this plan's Ripple Log and update the task ledger before editing affected files.

**Goal:** [One sentence describing what this builds]

**Architecture:** [2-3 sentences about approach]

**Tech Stack:** [Key technologies/libraries]

**Spec:** [path to the spec/design doc this plan implements — if applicable]

## Global Constraints

[Project-wide requirements — version floors, dependency limits, naming and copy rules, platform requirements, Iron Laws — one line each.]

## Review Focus

[Up to five input classes or failure modes the spec implies that are most likely to bite a person using this software — one line each, naming the input or condition and the expected behavior. For each line, add the test that pins it to the owning task.]

## Ripple Log (波及・追加修正ログ)

| Date | Origin | Discovered Ripple | Ledger Update / Action | Status |
| --- | --- | --- | --- | --- |
| YYYY-MM-DD | Pre-flight | (initial impact notes) | (task IDs) | `open` |

---
```

## Task Structure

````markdown
### Task N: [Component Name]

**Files:**

- Create: `path/to/<module>.py`
- Modify: `path/to/<existing>.py`
- Test: `tests/<module>/test_<feature>.py`

**Interfaces:**

- Consumes: [what this task uses from earlier tasks — exact signatures]
- Produces: [what later tasks rely on — exact function names, parameter and return types]

- [ ] **Step 1: Write the failing test**

```python
def test_specific_behavior():
    result = function(input_value)
    assert result == expected
```

- [ ] **Step 2: Run test to verify it fails**

Run: `pytest tests/<module>/test_<feature>.py::test_specific_behavior -v`
Expected: FAIL with "function not defined"

- [ ] **Step 3: Implement `function(input_value: InputType) -> ResultType` in `path/to/<module>.py`**

One line on the approach when the signature and the test leave a choice (which library call, which data structure); a code block only for an algorithm they do not determine.

- [ ] **Step 4: Run test to verify it passes**

Run: `pytest tests/<module>/test_<feature>.py::test_specific_behavior -v`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add tests/<module>/test_<feature>.py path/to/<module>.py
git commit -m "feat: add specific feature (Refs #<issue>) [<session-id>]"
```
````

## What a Step Contains

A step is done when the implementer can write exactly one reasonable thing from it. That is the whole requirement: unambiguous, not complete. Each kind of step carries what makes it unambiguous and nothing more:

- **A test step:** the test's name and its assertions, as code, with the spec's exact values in them.
- **A code step:** the exact signature (name, parameters, return type), the file it lives in, and the specific values the spec pins. The implementer writes the body. A body appears only for an algorithm the signature and tests do not determine, or for exact copy the spec fixes.
- **A verification step:** the command to run and the output that means it passed.
- **A reference to another task:** that task's Interfaces block says what to use; the plan does not repeat that task's code.

A plan is the set of decisions the implementer cannot make alone. A plan longer than the code it describes has written the code instead. Lines that decide nothing ("TBD", "handle edge cases", "add appropriate validation", "write tests for the above", a type or function no task defines) are the opposite failure, and the self-review catches both.

## Self-Review

After writing the complete plan, look at the spec with fresh eyes and check the plan against it. This is a checklist you run yourself — not a subagent dispatch.

1. **Spec coverage:** Skim each section/requirement in the spec. Can you point to a task that implements it? List any gaps.
2. **Step scan:** Every step must let the implementer write exactly one reasonable thing, and no step may carry more than that: a line that decides nothing is a gap, a function body the signature and tests already determine is a transcript. Fix both.
3. **Type consistency:** Do the types, method signatures, and property names you used in later tasks match what you defined in earlier tasks?
4. **Review Focus:** For each input class or failure mode the spec implies, is there a task whose tests exercise it? An empty section means you checked and found none, not that you skipped the check.
5. **Impact & mechanical guards:** Did you list all affected docs, CI workflows, declaration catalog entries, and pin tests in the plan?
6. **Proportion:** Compare the plan's length to the spec's. If code blocks are most of the document, replace bodies with signatures, test names, and assertions.

If you find issues, fix them inline. If you find a spec requirement with no task, add the task.

## Execution Handoff

After saving and self-reviewing the plan, link it for your human partner to read and confirm it captures what they want before implementation:

- Ask the partner to review the plan and confirm any ambiguous decision points (Iron Law 5).
- Once approved, execute the plan with `impact-converge` + `executing-plans` (or in a fresh session pointing to the saved plan file path).
- **REQUIRED SUB-SKILLS at execution time:** `impact-converge`, `executing-plans`, `test-driven-development`, `verification-before-completion`.
