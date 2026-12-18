# Release checklist

This checklist applies to every workspace release and works on any machine with the pinned Rust toolchain.

## 1. Prepare

1. Confirm the working tree contains only intended changes.
2. Choose the next semantic version.
3. Update `workspace.package.version` and every internal path entry in `workspace.dependencies` in the root `Cargo.toml`.
4. Run `cargo check --workspace --all-features` and refresh `Cargo.lock`.

## 2. Verify

Run every gate before publishing:

```text
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo build --workspace --all-features --release --locked
cargo nextest run --workspace --all-features --locked
cargo package --workspace --locked --no-verify
```

Check that every packaged archive contains the expected source files, license text is present, and no excluded development files were packaged.

## 3. Publish

1. Publish crates in dependency order: leaf crates first, then engine layers, then facade crates. `workspace.dependencies` lists the internal order.
2. For each crate run `cargo publish --locked -p <crate> --dry-run` and then `cargo publish --locked -p <crate>`.
3. Wait until the published version is visible in the registry before publishing a crate that depends on it.

## 4. Tag and archive

1. Tag the verified commit with `v<major>.<minor>.<patch>`.
2. Push the commit and tag to the public repository.
3. Publish release notes covering user-visible changes and any platform capability changes.

## Artifact checks

- Release builds succeed on Windows, macOS and Linux.
- The test matrix passes on Windows, macOS and Linux with software Vulkan available on Linux.
- `cargo package --workspace --locked --no-verify` succeeds for every crate.
- No machine-local absolute paths, credentials or development-only files appear in published sources.
- The tag matches the version in the root manifest and in every crate package.
