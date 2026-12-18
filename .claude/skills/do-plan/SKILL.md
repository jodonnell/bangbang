---
name: do-plan
description: Work through a list of tasks the user names (plan tasks, backlog items, TODOs) one at a time, each implemented by a subagent, reviewed by a separate subagent, fixed until the review is clean, validated and committed. Use when the user says /do-plan or asks to "do each task in a subagent and review it".
---

# /do-plan

The user gives a list of tasks in the arguments: plan milestones or tasks from `docs/plan.md` (e.g. `M0`), backlog items (`docs/backlog.md`), TODOs or free text. Do them in the order given, one at a time, with this loop. You orchestrate; the subagents do the work.

## 0. Before starting

- Resolve every task to a concrete source: a task section in a plan doc, a backlog item, a "Remains" note in a progress table. If a task can't be found or is ambiguous, ask the user before spawning anything; don't guess.
- If a task is a backlog item, it gets moved into `docs/plan.md` as a task with acceptance criteria (and deleted from `docs/backlog.md`) as part of the work.
- If a task's main gate is human feel or hardware (Quest, tracked controllers), stop and ask before doing it. Desktop can't verify feel. Anything that talks to the headset over `adb` goes through the headset lock, shared with pfp.
- If a task has open design questions that are the user's to decide, ask first (one `AskUserQuestion`, with a recommendation).
- Size each task as **mechanical** or **subtle**, and say which in the status line. Mechanical: a move, rename, split or parameter change whose proof is built in and automatic (bit-exact golden digests and fixtures unchanged, or identical before/after output). Subtle: anything where "is this still the same behaviour?" takes reasoning, or new behaviour. When in doubt, it is subtle. The size picks the implementer's model (step 1) and the review (step 2); review subagents cost about as much as implementers and found nothing on mechanical tasks (user, 2026-10-26).
- Branching: one branch per task, stacked, unless the plan or user says otherwise. Work in a worktree (`make new-worktree NAME=x` from the main checkout, `~/programming/bangbang/main`, puts it in `../worktrees/x`); don't use Claude Code's built-in worktrees. Independent tasks may run in parallel, each in its own worktree; merge them back into the stack afterwards. Never rebase: when `main` moves, `git merge main` into the branch that needs it.

## 1. Implement (subagent)

Spawn an implementer (`general-purpose`), with `model: "sonnet"` for a mechanical task and the default model for a subtle one. Its prompt must be self-contained:
- the task text (or where it is), and "read `CLAUDE.md`, `README.md` and `docs/plan.md` first";
- follow CLAUDE.md: Rust first (game rules in `native/core` with no Godot types, Godot-facing code in `native/godot`, no per-frame GDScript in play), regression test first and confirm it fails, explicit tolerances, never loosen tolerances or goldens, deterministic integer state, commit `.uid` files, and note in `docs/plan.md` what was done, the commands run, check counts, mutations and what remains;
- use its own scratch subfolder (name it in the prompt) with `TMPDIR` set to an existing folder inside it, and delete only that folder at the end;
- keep the change small and say so: the user dislikes features that grow through review rounds;
- prove new tests can fail with mutations in a disposable `cp -cR` copy (APFS clone; never rsync, whose copies filled the disk) in that folder, with `android/`, `build/`, `.godot/`, `.git` and `native/target/` removed; run `godot --headless --path . --import` in the copy first; wrap every run in `timeout`; delete the copy afterwards;
- run `make validate` (unsandboxed if the sandbox causes cache/certificate errors);
- **do NOT commit**; hand back a summary: files changed, design decisions, tests added, mutations and which checks they failed, validate result, anything left undone.

After it returns, check `git log` and `git status`: implementers have committed against instructions before. If it did, put review fixes in a follow-up commit. Snapshot the uncommitted work to a private ref before the review (`refs/wip/<task>`, built with a temporary `GIT_INDEX_FILE`, `git add -A`, `write-tree`, `commit-tree`, `update-ref`; the working tree is untouched), so nothing is lost if the tree is damaged; delete the ref after the commit.

## 2. Review (separate subagent)

A mechanical task gets no review subagent: review the diff yourself. Read it whole, confirm its built-in proof held (digests and fixtures untouched, the before/after comparison identical), check that no tolerance, golden or allowlist moved, that nothing new lands on a per-frame or on-hit path (the plan's *Frame rate* section in `docs/plan.md` and pfp's `~/programming/pfp/main/docs/FRAME_DROPS.md`), and that the plan notes are true, then go to step 4. If the diff turns out to need reasoning after all, it is subtle: spawn the reviewer below.

For a subtle task, spawn a fresh reviewer (`general-purpose`), never the implementer. It must not edit or run anything in any worktree: it works on `git archive refs/wip/<task>` extracted into its own scratch subfolder. Ask it to:
- read the task and the diff (`git diff`, plus untracked files);
- check correctness, the task's acceptance criteria, CLAUDE.md rules (layering: rules in `native/core` free of Godot types; tunables in the tunables resource; fixed-point units; determinism; no per-frame GDScript in play; docs not claiming unverified feel), and the accuracy of the plan notes;
- flag any loosened tolerance or changed golden value;
- check performance against the 120 Hz, no-dropped-frames requirement: read the plan's *Frame rate* section in `docs/plan.md` and pfp's `~/programming/pfp/main/docs/FRAME_DROPS.md`, then check every per-frame, per-tick, on-hit and on-event path the diff touches against its mistakes (Label3D changes, rebuilds, whole-list scans and copies, slow work or long jobs on the main thread or the wrong pool, worker results not read on a set tick, first draws during play, GPU cost), say what should be on a thread and isn't, and ask for an interleaved old-against-new measurement where the diff claims or risks a cost;
- run its own mutations in its own disposable copy (same rules as above) to find surviving mutants and untested branches;
- mark as blocking only real bugs, data loss, rule violations, a test that passes while the behaviour is broken, untrue docs, or a new frame or hit path cost that those frame-rate notes already warn about, and not propose new mechanisms;
- return findings ranked by severity, each marked blocking or non-blocking, with evidence.

## 3. Fix and repeat

Send the findings back to the **same** implementer with `SendMessage` (it keeps its context). When it reports back, spawn a new reviewer on the updated diff. Repeat until a review has no blocking findings. Small, targeted fixes (a missing test case, a one-line guard) can be checked by you instead of another round. If a second round still finds blocking problems, or each fix uncovers the next edge case, or a finding is really a design decision, stop and bring the user the trade-off, usually with a simpler design (user, 2026-10-24).

## 4. Validate and commit (you)

- Run `make validate` yourself (unsandboxed if needed). Read both `build/logs/*.log` and `.out` in the worktree on a failure.
- Commit: imperative subject, body with what changed and why, measured results, deviations, mutations. Include the `.uid` files and the `docs/plan.md` update; record the commit hash there (a small follow-up commit is fine).
- Give the user a short status line, then move to the next task.

## 5. At the end

Report per task: commit(s), validate result and check count, review rounds and what they caught, and what remains (what hasn't been tried in the headset kept separate from automated completion, in plain words). Don't merge into `main` unless the user says so.
