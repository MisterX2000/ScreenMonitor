set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

# List available tasks
default:
    @just --list

# --- Lifecycle -------------------------------------------------------------

# Run locally in debug mode (forwards extra arguments)
dev *args:
    cargo run -- {{args}}

# Run locally in release mode (forwards extra arguments)
prod *args:
    cargo run --release -- {{args}}

# Build optimized release binary
build:
    cargo build --release

# --- Quality ---------------------------------------------------------------

# Run Clippy linter (treat all warnings as errors)
lint:
    cargo clippy --all-targets -- -D warnings

# Auto-fix Clippy lint issues
lint-fix:
    cargo clippy --all-targets --fix --allow-dirty --allow-staged

# Format Rust code
format:
    cargo fmt --all

# Verify Rust code formatting
format-check:
    cargo fmt --all -- --check

# Run Cargo test suite
test:
    cargo test

# Run all mandatory built-in quality checks
check: format-check lint test

# Auto-fix lint and formatting issues
fix: lint-fix format

# --- Maintenance (optional cargo-* subcommands) ----------------------------

# Audit dependencies for known security advisories (requires `cargo-audit`)
audit:
    cargo audit

# Check for outdated direct dependencies (requires `cargo-outdated`)
outdated:
    cargo outdated --root-deps-only

# Bump version, update CHANGELOG.md & Cargo.lock, and tag (requires `cargo-release`)
bump level="patch":
    cargo release {{level}} --execute

# --- Packaging -------------------------------------------------------------

# Build macOS .dmg bundle (requires `cargo-packager`)
package-dmg:
    cargo packager --release --formats dmg

# Build Linux .AppImage bundle (requires `cargo-packager`)
package-appimage:
    cargo packager --release --formats appimage
