# Agent instructions

## Pull request proof

Include a **Proof** section in every PR. Show the result the reviewer needs to
verify. For user-visible CLI changes, use [tcut](https://github.com/AmanVarshney01/tcut)
to exercise the changed behavior and attach a PNG of the decisive screen. Also
attach a short MP4 when keystrokes, prompts, or a transition matter. For changes
without terminal behavior to show, include the relevant test or other direct
evidence and its result.

For a regression fix, run the same scenario against the base and PR builds
when practical. Show the failure and the corrected outcome.

### Record the CLI with tcut

1. Use the [tcut skill](https://github.com/AmanVarshney01/tcut/tree/main/skills/tcut).
   Install the CLI with `bun add -g termcut` if needed. MP4 export requires
   FFmpeg. Build and invoke the `near` binary from the PR revision by path.
2. Run `near` with a disposable profile and temporary directory, including for
   preflight commands that may initialize or migrate configuration. Use
   synthetic inputs and a local fixture or mock RPC where applicable.
3. Script the shortest complete flow in TypeScript. After each action, wait
   for distinctive application output with `t.wait(pattern, { scope: "screen" })`
   so the echoed command cannot satisfy the check. Check the expected result
   before taking the still with `t.snapshot("proof.png")`.
4. Set `scale: 2`, `fps: 30`, an explicit theme such as `catppuccin-mocha`,
   and the installed `JetBrainsMono Nerd Font Mono` font. Fit the grid to the
   output so reviewers can read it in the PR. Set `keys: true` when navigation
   matters. Keep ordinary arrow steps about 300–500 ms apart once the screen
   updates. Hold a decision screen for about a second and the result for
   2–3 seconds.
5. Rehearse with `tcut test demo.video.ts` and record with
   `tcut demo.video.ts --force` to capture a fresh run. Open the PNG and watch
   the MP4 before uploading. Check the glyphs, pacing, result, and any private
   data visible in the capture. Keep the recording files and casts out of Git.

Attach the media directly to the PR. In **Proof**, give the tested revision, the
command or scenario, and what to look for. Add a timestamp when it helps the
reviewer find the result. Run the relevant tests and report their results. If
you cannot capture proof, say which step was blocked and give a reproduction
command.
