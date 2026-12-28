# Tasks

## 1. Inputs

- [x] 1.1 Remove extracted data and document local preparation.
- [x] 1.2 Separate default generators and gate shared terrain tables.
- [x] 1.3 Check generator selection and saved worlds. Keep offline parity checks.

## 2. Verification

- [x] 2.1 Run cargo check -p unastar_noise and cargo check -p unastar, then test missing and supplied inputs.
- [x] 2.2 Run cargo fmt --all -- --check, cargo clippy -p unastar -p unastar_noise -p parity --all-targets -- -D warnings, focused server tests, cargo test -p unastar_noise -p unastar_bedrock_codegen -p parity and cargo run -p parity -- check.
