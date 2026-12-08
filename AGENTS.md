# Agent instructions

## Find the code

- [`src/main.rs`](src/main.rs) handles native parsing, [legacy syntax](src/js_command_match/),
  and extension dispatch. [`src/commands/`](src/commands/) defines command arguments,
  prompts, and transaction construction.
- [`src/transaction_signature_options/`](src/transaction_signature_options/) handles
  signing and submission. [`src/config/`](src/config/) handles profiles and networks.
- [`tests/`](tests/) has examples of subprocess tests, mock RPCs, NEAR Sandbox,
  and wire fixtures. Start with the closest existing test.

## Preserve CLI contracts

- Preserve supported invocations and behavior for interactive and scripted use.
  For dispatch changes, exercise successful launches and argument forwarding
  as well as parse errors. For prompt changes, cover non-TTY input where relevant.
- Treat stdout, stderr, and exit status as separate interfaces. Check the affected
  modes, including `--quiet` or `--teach-me` when relevant. Report the outcome of the
  CLI operation, including refunds or failures after an RPC call succeeds.
- Use the selected network for lookups that determine what gets signed. Check
  transaction construction by asserting the decoded action and its fields. For
  encoding changes, use the [fixed wire fixtures](tests/fixtures/transaction_compatibility/).
- When command syntax or output changes, exercise the affected examples in
  [the README](README.md) and the [English](docs/GUIDE.en.md) and
  [Russian](docs/GUIDE.ru.md) guides.

## Verify changes

- Run the focused tests for the affected command. For process behavior, exercise
  the built `near` binary. Use a mock RPC for request and response behavior and
  NEAR Sandbox when the result depends on chain execution.
- Give each run a disposable config, credentials directory, and temp directory,
  even for preflight commands. See [the test setup](tests/common/mod.rs) for
  platform-specific config paths. Use synthetic inputs. An empty FT cache can
  trigger a NearBlocks lookup, and the `self-update` feature can start a version
  lookup. Control both when a test depends on network isolation.
- Use the commands in [code style CI](.github/workflows/code_style.yml) and
  [test CI](.github/workflows/test.yml) for formatting, Clippy, tests, and feature
  checks. Check staged paths for unrelated changes and nested worktrees.

## Pull request proof

Every PR description has a `## Proof` section, including docs, CI, and
refactor PRs. [The PR proof check](.github/workflows/pr_proof.yml) fails
when it is missing or empty. In it, give the tested revision, command or
scenario, observed result, and relevant test results. For regressions, show
the failure and corrected outcome on the base and PR revisions when practical.

Pick the evidence by what changed:

- **Visible CLI behavior** (prompts, menus, output, errors): attach a PNG of
  the decisive state, recorded from the binary built at the PR revision.
  Attach an MP4 as well when the flow is interactive. Record both with tcut
  as described below.
- **Internal behavior** such as RPC request construction or wire encoding:
  show the focused assertion or fixture and its test result.
- **Docs and CI**: show the rendered result, the workflow run, or the
  commands you ran against the changed examples.

Attach media with `gh pr create --attach proof.png --attach demo.mp4`, or
`gh pr edit <number> --attach ...` for an open PR (GitHub CLI 2.99 or later).
Keep recordings outside Git.

When you can't build, record, or upload, the Proof section says which step
was blocked and why, gives the command that reproduces the proof, and pastes
the terminal output you do have in a code block.

### Recording with tcut

Use the [tcut skill](https://github.com/AmanVarshney01/tcut/tree/main/skills/tcut).
Install tcut with `bun add -g termcut` if needed. MP4 export needs FFmpeg.

- Script the shortest complete flow. Synchronize on distinctive app output
  with `t.wait(pattern, { scope: "screen" })`. Take the PNG with
  `t.snapshot("proof.png")`.
- Use `scale: 2`, `fps: 30`, `JetBrainsMono Nerd Font Mono`, and an explicit theme.
  Enable `keys: true` for navigation. Allow about 300–500 ms after routine arrow
  steps, about a second at a decision, and 2–3 seconds on the result.
- Rehearse with `tcut test demo.video.ts` and record with
  `tcut demo.video.ts --force`. Review the result, glyphs, pacing, and visible
  data before attaching it.
