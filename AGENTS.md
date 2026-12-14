# sync4k / apply4k — Agent Notes

## What this project is

`apply4k` is a Rust library + binary that applies Kubernetes manifests with explicit ordering, parallelism, and extensibility. It is intended as a more opinionated alternative to `kubectl apply -f`.

### Goals and features

- **Explicit ordering** — manifests are applied in file-name order; within a file they are applied top-to-bottom.
- **Controlled parallelism** — files/directories that share a configurable prefix can be applied concurrently.
- **Packages everywhere** — directories and archives (tar, zip) are treated as packages with the same semantics.
- **Executable manifests** — executable files in a package can generate manifests by writing YAML/JSON to stdout.
- **Lightweight state tracking** — instead of storing the full applied manifest in annotations (which breaks on large ConfigMaps), a `HashingPlugin` computes a content hash stored in `apply.sync4k/hash`, and a `SkipAlreadyAppliedPlugin` skips re-applying unchanged objects.
- **Client-side manifests** — the `WaitPlugin` and its `Wait` CRD (`client.sync4k/v1`) allow expressing wait conditions that are resolved client-side before continuing.
- **Planned output modes** — beautiful TUI logs and a JSON output mode for CI under a CLI option.
- **Extensible architecture** — every stage is a plugin point: package handlers, file plugins, manifest plugins. Archives, executables, and client-side manifests are all implemented through these extension points.

## Workspace layout

```
.
├── Cargo.toml                 # workspace manifest (profiles, lints, shared deps)
├── Cargo.lock
├── rust-toolchain.toml        # pinned stable Rust 1.100.1 (the only supported compiler)
├── clippy.toml                # lint thresholds (75-line functions, msrv 1.100)
├── .rustfmt.toml              # committed formatting policy: 2 spaces, 100 cols, style edition 2024
├── .cargo/config.toml         # musl target flags + `cargo dev-build` mold alias
├── flake.nix                  # Nix dev shells / package / flake checks
├── scripts/                   # gate.sh (full verification) + check-file-sizes.sh
├── .agents/                   # agent workflow docs (git workflow, integration testing)
├── apps/
│   ├── apply4k/
│   └── sync4k/
└── client-side-crds/          # build-script crate that regenerates the Wait CRD manifests
```

`apply4k` source layout:

```
apps/apply4k/src/
├── main.rs              # binary entry point
├── lib.rs               # re-exports for tests / library consumers
├── apply_context.rs     # ApplyContext / BaseApplyContext trait + impl
├── api_definitions.rs   # GVK -> (ApiResource, Scope) discovery cache
├── history.rs           # SkipMap of applied manifests by ResolvedPath
├── k8s_parse.rs         # YAML/JSON manifest parsing into KubeObject
├── k8s/mod.rs
├── package_path.rs      # ResolvedPath / RelativePath / PathBuilder
├── package/             # Package abstraction + FS impl
│   ├── api.rs
│   ├── content.rs
│   ├── fs_impl.rs
│   ├── handler.rs
│   ├── meta.rs
│   └── mod.rs
├── plugins/             # Plugin system
│   ├── configurable.rs  # Configurable / ImmutableConfigurable traits
│   ├── file/            # File plugins (manifest, executable)
│   ├── manifest/        # Manifest plugins (hashing, skip-applied, wait CRD)
│   └── package/         # Package handlers (tar, zip)
├── util/timeout.rs      # ISO8601 / human-readable Duration parser
└── tests/               # unit tests
```

## Development environment

The project uses Nix. Enter the dev shell with:

```bash
nix develop
```

The flake builds the toolchain declared in `rust-toolchain.toml` via `rust-overlay` and installs Rust tooling (`cargo-machete`, `cargo-shear`, `cargo-edit`), `mold`, `nixfmt`, `rsync`, and `valgrind`.

## Toolchain requirements

- The pinned stable toolchain declared in `rust-toolchain.toml` (Rust 1.100.1) is the only supported
  compiler; the workspace declares `rust-version = "1.100"`.
- No `#![feature(...)]` attributes, `-Z` rustc flags, cargo `cargo-features` or profile-scoped
  `rustflags` appear anywhere in the repository.
- Run all cargo and nix commands from the repository root inside `nix develop`; a plain
  rustup/cargo environment selects the same compiler from the toolchain file.

## Build / test / check

Inside the Nix dev shell, from the repository root:

```bash
# Build the whole workspace
cargo build --workspace

# Build release
cargo build --release

# Run unit tests
cargo test -p apply4k

# Check formatting
cargo fmt --all -- --check

# Clippy (the same flags the gate uses)
cargo clippy --workspace --all-targets --features integration-tests -- -D warnings

# File-size caps (75-line functions, 300/1000-line files)
bash scripts/check-file-sizes.sh .

# Find unused deps
cargo machete
cargo shear
```

### The gate

`scripts/gate.sh` runs every repository verification, fastest first, and stops at the first failure:

1. file sizes — `bash scripts/check-file-sizes.sh .`
2. rust formatting — `cargo fmt --all -- --check`
3. nix formatting — `nixfmt --check flake.nix`
4. clippy — `cargo clippy --workspace --all-targets --features integration-tests -- -D warnings`
5. unit tests — `cargo test -p apply4k`

Run the whole gate with:

```bash
nix develop -c bash scripts/gate.sh
```

### Integration tests

```bash
nix develop .#integration-tests -c cargo test -p apply4k --features integration-tests
```

### Flake checks

`nix flake check` runs the file-size, rustfmt, nixfmt, clippy and unit-test checks inside the Nix
sandbox. Nix sees tracked or staged files only, so `git add` new files before running it.

### Formatting policy

`.rustfmt.toml` is committed and is not changed casually: two-space indentation, 100 columns,
style edition 2024, stable rustfmt options only (the pinned toolchain ignores unstable options).
Format Rust with `cargo fmt --all`; `flake.nix` is formatted with `nixfmt`.

### Lint policy

The workspace denies rustc warnings and `unsafe_code`, the clippy `all`, `pedantic`, `nursery` and
`cargo` groups, and Cargo's unused-dependency lints (`unused_dependencies`,
`unused_workspace_dependencies`); clippy thresholds live in `clippy.toml`. Site exceptions are few
and justified inline — the `service.rs` file-level allow pending its refactor, and targeted
`#[expect]` attributes with reasons (e.g. the tuple-plugin table in `package/handler.rs`).
Elsewhere, fix the code; if a lint cannot be fixed without a bad change, stop and report. A stale
`#[expect]` is a build error.

### Dependency auditing

Unused dependencies are caught by Cargo's `unused_dependencies` / `unused_workspace_dependencies`
workspace lints (enforced by clippy in the gate) plus the standalone `cargo machete` and
`cargo shear` runs above.

### Profiles worth knowing

`Cargo.toml` defines custom profiles:
- `dev` — `debug = "line-directives-only"`, dependencies built at `opt-level = 2`; no mold and no
  extra rustflags. Link with mold via the `cargo dev-build` alias (`.cargo/config.toml` adds
  `-C link-arg=-fuse-ld=mold` for the Linux GNU targets).
- `puredev` — unoptimized, full debug info.
- `release` — `lto = true`, stripped deps but `apply4k` keeps line tables.

Use `cargo build --profile puredev` if you need full debug info while debugging `apply4k` itself.

## Kubernetes and dependencies

- Kubernetes server floor: **1.33** (`k8s-openapi` is built with the `v1_33` feature).
- Current dependency majors: kube 5.3, k8s-openapi 0.29, yaml_serde 0.10 (replacing the archived
  `serde_yaml`), jsonpath-rust 1.0, snafu 0.9, thiserror 2, schemars 1.

## Architecture

`apply4k` is built around three layered plugin traits. A `Service` walks a tree of packages and applies the pipeline to every file.

### Layers

1. **Package / ContentBasedHandler**
   - `Package` represents a directory or archive of files.
   - `FSPackage` is the concrete filesystem implementation.
   - `ContentBasedHandler` decides whether a file is itself a nested package (e.g. `.tar`, `.zip`).

2. **FilePlugin**
   - `can_apply(content) -> bool`
   - `apply(content) -> Vec<KubeObject>`
   - Implementations:
     - `ManifestFilePlugin` — parses `.yaml`, `.yml`, `.json`.
     - `ExecutableFilePlugin` — runs executable files, captures stdout, parses the output as YAML manifests. **Security note:** this executes files with the executable bit.

3. **ManifestPlugin**
   - `apply(KubeObject, ResolvedPath) -> Vec<KubeObject>`
   - Plugins are chained: the output of plugin A feeds into plugin B.
   - Implementations:
     - `HashingPlugin` — computes a content hash and stores it in the `apply.sync4k/hash` annotation.
     - `SkipAlreadyAppliedPlugin` — fetches existing object metadata from the cluster and skips re-applying if the hash (or configured labels/annotations) matches.
      - `WaitPlugin` — handles `Wait` custom resources (`client.sync4k/v1`). It is a no-config plugin that resolves `Wait` targets (resources or `PackageReference`s), groups them by `(GVK, namespace)` to share watchers, and waits concurrently under a single timeout.

### Configuration

Plugins implement `Configurable` (mutable) or `ImmutableConfigurable` (clone + patch). Config values come from `PackageMeta.options.extra_configuration`, which is a `serde_json::Value` object. Plugins use `optfield` to generate update structs that merge on top of defaults. Plugins that take no configuration implement `NoConfig` and gain `Configurable`/`ImmutableConfigurable` via blanket impls (e.g. `WaitPlugin`).

### Errors

The codebase is in the middle of an error-handling migration. You will see:
- `anyhow` in `main.rs` / service code.
- `thiserror` in many places.
- `snafu` used in `plugins/manifest/wait/mod.rs`.

`error-stack` is not currently a declared dependency. The project intent is to move
toward `snafu` and later `error-stack`; it will be re-added when that work starts. Keep new code
consistent with the file you are editing; do not introduce more `anyhow` in plugin internals unless
necessary.

## Important conventions

- The pinned stable toolchain is the only supported compiler: new code must compile with Rust 1.100.1 from `rust-toolchain.toml`, without unstable features.
- Plugin combination uses tuple impls (`(A, B)`) for `ContentBasedHandler`, `FilePlugin`, and `ManifestPlugin`. The first matching plugin wins.
- `PackageMeta` controls sorting and parallelism per package via regex extractors (`Extractor::Alphabetical`, `Extractor::Numeric`).
- `ResolvedPath` is built front-to-back with `PathBuilder` (uses `LinkedList` internally, reversed on `build`).
- Many features are intentionally explicit: every manifest is printed before apply, errors include package/file paths, etc.

## Strict guardrails

- **Never change code style, formatting or lint settings** (`.rustfmt.toml`, `clippy.toml`, the `[lints]` tables in `Cargo.toml`, `flake.nix`) unless the user explicitly asks for it.
- **Never commit intermediate LLM-generated files** such as context dumps, plans, specs, scratch notes, or prompt transcripts. These are useful only during implementation and only for the agent.
  - Keep transient files outside the repo, or use a [`git excludesFile`](https://git-scm.com/docs/gitignore#_includes) entry to ignore them locally.
  - If git tracking is genuinely required, initialize a separate git repository inside a directory that is itself ignored by the main repo.

## Tests

### Unit tests

Unit tests live in `apps/apply4k/src/tests/` and **strictly mirror** the structure of the non-test source tree. This is a Java-style test-root convention adapted to Rust.

- Treat `src/tests/` as a parallel source root.
- Test module paths should mirror the module they cover (e.g., tests for `util::timeout` live in `src/tests/util/timeout.rs`).
- Re-export test modules from `apps/apply4k/src/tests/mod.rs` behind `#[cfg(test)]`.
- Do **not** scatter tests inside individual source modules or create ad-hoc test directories.

Run with:

```bash
cargo test -p apply4k
```

Existing unit test modules:
- `cli` — CLI argument handling.
- `package_path` — parsing of relative paths.
- `history` — SkipMap path lookups.
- `package` — package config, filesystem package and meta handling.
- `plugins::manifest::skip_applied` — skip-already-applied decisions.
- `plugins::manifest::wait` — CRD parsing, target materialization, condition evaluation, watcher configuration, timeout orchestration.
- `plugins::package::null` — the null package handler.
- `util/timeout` — ISO8601 / human-readable duration parsing and display.
- `util/patience` — test timing scaled via `SYNC4K_TEST_WAIT_SCALE`.

### Integration tests

Integration tests use `envtest` (a real `kube-apiserver` + `etcd`) and are gated behind the `integration-tests` feature. They live in `apps/apply4k/src/tests/integration/` and **loosely mirror** the source structure.

**Always run the integration suite on any non-trivial change** (new or changed logic,
configuration, or dependencies) — this is a standing requirement, not an optional check. Run it
from the repository root with:

```bash
nix develop .#integration-tests -c cargo test -p apply4k --features integration-tests
```

Existing integration test modules:
- `smoke` — envtest control-plane sanity check.
- `apply` — end-to-end apply, idempotent re-apply and readable errors against a real API server.
- `plugins::manifest::wait` — end-to-end wait for presence, status conditions, JSONPath, timeouts, and `PackageReference`s.

Integration-test timing can be scaled with `SYNC4K_TEST_WAIT_SCALE` (parsed by `tests::util::patience::PatienceConfig`). `EnvTest::api_definitions()` returns a shared, lazily initialized `ApiDefinitions` cache with polling to avoid discovery races under parallel tests.

See `.agents/integration-testing.md` for how to write integration tests.

## Files agents should not touch

- `rustc-ice-*.txt` — compiler crash logs; ignored by git.
- `result` / `.pkgs` / `target` — build artifacts; ignored by git.

## Git / contribution notes

**Strict requirement:** follow the workflow described in `.agents/git-workflow.md` for every change.

Do not run `git commit`, `git push`, `git reset`, or `git rebase` unless explicitly asked. Stage and inspect changes before any commit the user requests.

## Quick checklist before finishing work

- [ ] Run the gate: `nix develop -c bash scripts/gate.sh` (file sizes, rustfmt, nixfmt, clippy, unit tests).
- [ ] On any non-trivial change, run the integration suite: `nix develop .#integration-tests -c cargo test -p apply4k --features integration-tests`.
- [ ] If you added or removed files, stage them and run `nix flake check`.
- [ ] If you changed a plugin config schema or added a dependency, consider whether this file needs updating.
