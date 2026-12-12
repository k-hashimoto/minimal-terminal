# src/github/

English | [日本語](README.ja.md)

GitHub Issues screens, using the `gh` CLI. No GUI types here; `workspace.rs` draws them. Spec: `docs/issues-spec.md`.

| File | Role |
|---|---|
| `gh_issues.rs` | Runs `gh` and parses its JSON into typed values |
| `gh_repos.rs` | Candidate repositories and the selected one |
| `issues_screen.rs` | State of the Issue list screen |
| `issue_detail.rs` | State and save steps of the detail / edit screen |
