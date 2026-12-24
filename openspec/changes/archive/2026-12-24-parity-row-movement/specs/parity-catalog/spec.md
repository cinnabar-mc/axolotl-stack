## ADDED Requirements

### Requirement: Row movement report
`parity diff [<rev>]` SHALL compare the working tree's status files with those at the merge base of `<rev>` (default `origin/main`) and `HEAD`, and print Markdown: per domain, the rows grouped by old and new status and the number edited without a status change; then every row that was removed or lost status, a test or evidence. It MUST NOT write files, and MUST fail when git does or there is no merge base.

#### Scenario: A merge lowers a row
- **WHEN** a row was `verified` at the merge base and is `done` without evidence in the working tree
- **THEN** it is listed under "Weaker than before" as "verified → done, evidence removed"

#### Scenario: Only other branches moved rows
- **WHEN** `<rev>` has moved rows since this branch left it and the branch has moved none
- **THEN** the report says no parity rows changed

Evidence: crates/parity/src/diff.rs (`run`, `render`, `loss`, `movements_are_grouped_and_losses_are_listed_one_by_one`, `a_git_failure_is_an_error_not_an_empty_file`, `no_change_says_so`)

## MODIFIED Requirements

### Requirement: Status entry schema
A status entry SHALL have a `status` of `missing`, `partial`, `done`, `verified` or `not_applicable`, and only the optional fields `owner`, `tests` (list), `evidence`, `gaps`, `provisional` (list) and `notes`. Any other field or status value MUST fail to parse, and a status file that fails to parse MUST fail both commands.

#### Scenario: Unknown field
- **WHEN** an entry contains a field outside the schema
- **THEN** loading the status file fails with a parse error naming the file

Evidence: crates/parity/src/status.rs (`Status`, `Entry`, `load`, `unknown_fields_are_rejected`)

### Requirement: Status-specific required fields
`check` SHALL require `gaps` for `partial`, `owner` and at least one `tests` reference for `done` and `verified`, `notes` for `not_applicable`, and for `verified` an `evidence` value other than empty or `none` that exists under the repository root and is tracked by git. `missing` MUST require nothing. `provisional` lists values of ours that stand in for unmeasured vanilla ones: `check` MUST reject it on `missing`, `verified` and `not_applicable` entries, and MUST reject a blank item.

#### Scenario: Verified without evidence
- **WHEN** a `verified` entry has `evidence = "none"`
- **THEN** `check` reports "`verified` needs native `evidence`"

#### Scenario: Evidence path does not exist
- **WHEN** a `verified` entry's `evidence` is not a path in the repository
- **THEN** `check` reports "evidence `<path>` is not a path in the repository"

#### Scenario: Provisional value on a verified row
- **WHEN** a `verified` entry has `provisional = ["the 4-block search radius is ours"]`
- **THEN** `check` reports "`verified` cannot have `provisional` values"

Evidence: crates/parity/src/check.rs (`validate_entry`, `validate_entry_requires_each_status_fields`, `provisional_values_fit_only_partial_and_done_rows`)
Verified by: `cargo run -p parity -- check` (.github/workflows/test.yml, "Vanilla parity catalog")

### Requirement: Engine internals are rejected in free text
`check` SHALL reject an entry whose `gaps`, `provisional`, `notes` or `evidence`, or a claim whose `area` or `owner`, contains (case-insensitively) `fun_`, `0x14`, `decompil`, `disassembl` or `rva `, so catalog text describes behaviour, not engine internals (decision 0016).

#### Scenario: Recovered function name in gaps
- **WHEN** a row's `gaps` mentions `FUN_1400abcd`
- **THEN** `check` reports that `gaps` contains `fun_` and asks to describe behaviour instead

Evidence: crates/parity/src/check.rs (`forbidden_provenance`, `validate_entry`, `forbidden_provenance_flags_engine_internals_case_insensitively`), crates/parity/src/claims.rs (`validate`), docs/decisions/0016-describe-behaviour-never-engine-internals.md

### Requirement: Status files are kept in canonical form
`generate` SHALL rewrite each status file in canonical form: a generated header, a `# <family> (<count>)` comment before each family, and one inline table per row in catalog order with fields in the order `status`, `owner`, `tests`, `evidence`, `gaps`, `provisional`, `notes`, empty fields omitted and the row label as a trailing comment. `check` MUST fail when a complete status file differs from that form, ignoring only CRLF/LF differences.

#### Scenario: Hand-reordered file
- **WHEN** a contributor moves an entry out of catalog order or writes fields in another order
- **THEN** `check` reports "docs/parity/<domain>.toml is not in canonical form; run `parity generate`"

Evidence: crates/parity/src/status.rs (`render`, `render_line`, `render_writes_families_in_catalog_order_with_one_inline_table_per_row`, `rendered_files_load_back_to_the_same_entries`), crates/parity/src/main.rs (`check`, `same_text`)

### Requirement: PARITY.md is generated and checked for staleness
`PARITY.md` SHALL be rendered only by `generate`, from the rows, status files and claims. When no other problem exists, `check` MUST fail if the committed file differs from a fresh render (CRLF/LF ignored). Done+verified MUST be (done + verified) / (rows - not_applicable), shown as `n/a` when no row applies; the items headline MUST be its behaviour sub-rows, every other domain's its top-level rows.

#### Scenario: Status edited without regenerating
- **WHEN** a row's status changes and `PARITY.md` is not regenerated
- **THEN** `check` reports "docs/parity/PARITY.md is stale; run `parity generate`"

#### Scenario: Item headline
- **WHEN** an item has a `done` registry row and a `partial` behaviour sub-row
- **THEN** the items summary lists the behaviour sub-rows first, labels the registry line "registered", and the family table counts only the sub-row

#### Scenario: Two rows share a provisional value
- **WHEN** two blocks rows have the same `provisional` item
- **THEN** the Blocks section lists it once, naming both rows

Evidence: crates/parity/src/report.rs (`render`, `Counts::percent`, `render_provisional`, `provisional_values_are_listed_once_with_the_rows_that_use_them`, `where_to_help_splits_open_rows_into_free_families_and_claims`, `item_registration_rows_are_labelled_and_behaviour_sub_rows_are_the_headline`), crates/parity/src/catalog.rs (`Domain::headline`), crates/parity/src/main.rs (`check`)
