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
├── Cargo.toml                 # workspace manifest
├── Cargo.lock
├── flake.nix                  # Nix dev shells / package
├── .cargo/config.toml         # musl target flags
├── .rustfmt.toml              # uses default rustfmt
├── apps/
│   ├── apply4k/
│   └── sync4k/
└── client-side-crds/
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

The flake pins a nightly Rust toolchain via `rust-overlay` and installs Rust tooling, `mold`, and `valgrind`.

## Toolchain requirements

- Rust **nightly** (edition 2024).
- Unstable features used in `apply4k`:
  - `error_generic_member_access`
  - `backtrace_frames`
  - `never_type`
  - `duration_constructors`
  - `duration_constructors_lite`

Do not switch to stable without removing these features.

## Build / test / check

Inside the Nix dev shell:

```bash
# Build the whole workspace
cargo build

# Build release
cargo build --release

# Run tests
cargo test

# Check formatting
cargo fmt -- --check

# Clippy
cargo clippy --all-targets

# Find unused deps
cargo machete
cargo shear
cargo udeps
```

### Profiles worth knowing

`Cargo.toml` defines custom profiles:
- `dev` — uses `mold` via rustflags, `-Z threads=8`, `debug = line-directives-only`, dependencies built at `opt-level = 2`.
- `puredev` — unoptimized, full debug info.
- `release` — `lto = true`, stripped deps but `apply4k` keeps line tables.

Use `cargo build --profile puredev` if you need full debug info while debugging `apply4k` itself.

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
- `error-stack` declared as a dependency but not yet widely used.

The project intent (per `todo.md`) is to move toward `snafu` / `error-stack`. Keep new code consistent with the file you are editing; do not introduce more `anyhow` in plugin internals unless necessary.

## Important conventions

- The codebase uses unstable Rust features freely. When adding code, make sure it compiles with the current nightly toolchain from the flake.
- Plugin combination uses tuple impls (`(A, B)`) for `ContentBasedHandler`, `FilePlugin`, and `ManifestPlugin`. The first matching plugin wins.
- `PackageMeta` controls sorting and parallelism per package via regex extractors (`Extractor::Alphabetical`, `Extractor::Numeric`).
- `ResolvedPath` is built front-to-back with `PathBuilder` (uses `LinkedList` internally, reversed on `build`).
- Many features are intentionally explicit: every manifest is printed before apply, errors include package/file paths, etc.

## Strict guardrails

- **Never change code style or formatting settings** (`.rustfmt.toml`, rustfmt config in `flake.nix`, editorconfig, etc.) unless the user explicitly asks for it.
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
- `package_path` — parsing of relative paths.
- `history` — SkipMap path lookups.
- `util/timeout` — ISO8601 / human-readable duration parsing and display.
- `plugins::manifest::wait` — CRD parsing, target materialization, condition evaluation, watcher configuration, timeout orchestration.

### Integration tests

Integration tests use `envtest` (a real `kube-apiserver` + `etcd`) and are gated behind the `integration-tests` feature. They live in `apps/apply4k/src/tests/integration/` and **loosely mirror** the source structure.

Run them from the dedicated Nix dev shell:

```bash
nix develop .#integration-tests
cargo test -p apply4k --features integration-tests
```

Existing integration test modules:
- `smoke` — envtest control-plane sanity check.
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

- [ ] `cargo build` passes.
- [ ] `cargo test -p apply4k` passes.
- [ ] `cargo fmt -- --check` passes.
- [ ] If you changed a plugin config schema or added a dependency, consider whether `todo.md` or this file needs updating.
- [ ] If you introduced a new unstable feature, document why in code comments.
