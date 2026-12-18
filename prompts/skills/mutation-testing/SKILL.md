---
name: mutation-testing
description: Run and interpret Stryker.NET mutation testing on C#/.NET projects (xUnit, NUnit, MSTest). Use when the user mentions mutation testing, mutation score, surviving mutants, Stryker, dotnet-stryker, or asks whether their .NET tests actually catch bugs despite high code coverage.
---

# .NET Mutation Testing (Stryker.NET)

Mutation testing changes the code under test in small ways (mutants) and re-runs the tests. A mutant that no test fails on has **survived**, which means a missing or weak assertion. Use it to find tests that execute code without verifying it.

Never mutate the whole repo by default. Runs are slow because the test suite runs against many mutants. Scope to one module or the changed files.

## Workflow

### 1. Detect the project layout
- Find `*.sln` / `*.slnx` and `*.csproj` files.
- Identify the **test project**: it references `xunit`, `NUnit` or `MSTest`.
- Identify the **project under test**: the non-test project the test project references.
- Ask the user which module matters most (pricing, auth, parsing, validation, state machines) if it is not obvious. Prefer business logic over DTOs, startup code and generated code.

### 2. Check prerequisites
- Stryker.NET needs the **.NET 8 runtime or newer** installed. The app under test does not need to target it.
- Check for the tool: `dotnet tool list` and `dotnet tool list -g`.
- If missing, prefer a **local tool** so the version is pinned and shared with the team:
  ```bash
  dotnet new tool-manifest        # only if .config/dotnet-tools.json does not exist
  dotnet tool install dotnet-stryker
  ```
  Teammates and CI then run `dotnet tool restore`. A global install (`dotnet tool install -g dotnet-stryker`) also works.
- .NET Framework projects additionally need `nuget.exe` on the PATH.

### 3. Baseline: confirm tests are green first
Run `dotnet test` on the test project. Do not continue if tests fail or are flaky. Failing tests make every mutant look "killed" and give a falsely high score. Fix or report the failures first.

Record the baseline mutation score for the target module after the first Stryker run, so you can show before/after.

### 4. Run Stryker
Run from the **test project directory**:
```bash
cd tests/MyApp.Tests
dotnet stryker
```
For most projects no configuration is needed. Scope the run for speed:

```bash
# Only specific files (globs, repeatable; "!" excludes)
dotnet stryker -m "**/Pricing/*.cs" -m "!**/*.Generated.cs"

# Only code changed since a git target (fast, good for PRs)
dotnet stryker --since:main

# Pick the project under test explicitly if Stryker can't infer it
dotnet stryker --project MyApp.csproj
```
Notes:
- `--since` uses git diff information, so the repo must be a git checkout with the target ref available.
- In CI use `--reporter` multiple times for several reporters, e.g. `--reporter html --reporter progress`.
- Run `dotnet stryker --help` to confirm option names for the installed version. Options were renamed between major versions.
- If the solution has many projects, use `--solution` and `--project`, and keep the working directory sensible.
- Use `--configuration Release` if the test run needs it.

### 5. Read the report
Stryker writes an HTML report under `StrykerOutput/<timestamp>/reports/`. Add the `json` reporter if you want to parse results programmatically.

Mutant statuses:
| Status | Meaning | Action |
|---|---|---|
| Killed | A test failed | Good |
| Survived | All tests passed | Investigate, usually a missing assertion |
| Timeout | Mutant caused a hang | Counts as detected |
| NoCoverage | No test executes this code | Write a test |
| Ignored | Excluded by config | Review the exclusion is justified |

### 6. Triage survivors
Prioritise by risk: survivors in business logic first.

| Survivor pattern | Likely cause | Fix |
|---|---|---|
| `>` ↔ `>=`, `<` ↔ `<=` | No boundary test | Add tests at the exact boundary value and one either side |
| `&&` ↔ `\|\|` | Conditions never tested independently | Add cases where each condition is false in turn |
| Removed statement / return value changed | Result never asserted | Assert on the returned value or the side effect |
| `null` checks / `??` changes | Null path untested | Add a null-input test |
| LINQ changes (`First`↔`Last`, `Any`↔`All`, removed `Where`) | Test data too uniform | Use data where order and filters matter |
| String mutations (`""` ↔ `"Stryker was here!"`) | Message or key never asserted | Assert the string only if it is behaviour, not a log message |
| Arithmetic (`+` ↔ `-`, `*` ↔ `/`) | Expected value coincides by accident (e.g. 0, 1, 2+2) | Use non-trivial inputs |

**Equivalent mutants** change code without changing behaviour, so no test can kill them (log messages, `ToString`, performance-only code). Do not write contrived tests for them. Exclude them instead with `ignore-methods` (e.g. `"*Log*"`), `ignore-mutations`, or `// Stryker disable once <mutator>` comments, and tell the user what was excluded and why.

### 7. Kill survivors, then re-run
- Write targeted tests with precise assertions. Avoid snapshot or "assert anything" tests just to raise the score.
- Re-run the same scoped command and compare with the baseline.
- Stop when remaining survivors are equivalent or low-value. A 100% score is not the goal.

### 8. Configure for the team and CI
Create `stryker-config.json` in the test project folder. The section must be named `stryker-config`:
```json
{
  "stryker-config": {
    "project": "MyApp.csproj",
    "mutate": ["**/*.cs", "!**/Migrations/*", "!**/*.Designer.cs", "!**/*.Generated.cs"],
    "reporters": ["html", "progress"],
    "thresholds": { "high": 90, "low": 70, "break": 60 },
    "ignore-methods": ["*Log*"]
  }
}
```
- `thresholds.break`: Stryker exits with code 1 when the score is below it, which fails the CI job. Choose a value slightly below the current baseline, then raise it over time.
- `high` / `low` only colour the report.
- YAML (`stryker-config.yaml`) is also supported.
- In CI, run `dotnet tool restore`, then `dotnet stryker --since:<target branch>` for PRs, or a full scheduled run (nightly or weekly) for the whole module.

## Reporting back to the user
Keep it short:
- Baseline score → new score for the scoped module.
- Number of survivors killed, and what kinds of gaps they exposed.
- Survivors deliberately left, with the reason (equivalent or low-value).
- The exact command to reproduce the run.

## Pitfalls
- Running Stryker from the solution root instead of the test project directory (unless using solution mode deliberately).
- Skipping the baseline, which gives a misleadingly good score.
- Mutating generated code, migrations and Program/Startup files, which creates noise.
- Raising `break` above what the team can sustain, which makes the gate get disabled.
- Chasing the score with weak tests instead of meaningful assertions.
