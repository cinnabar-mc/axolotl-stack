## ADDED Requirements

### Requirement: Limits of our own are kept apart
`limits` SHALL list limits and storage rules of our own server, which are no question for BDS. `check` MUST reject it on `missing` and `not_applicable` entries, and MUST reject a blank item and a text that is also in `provisional`.

#### Scenario: One text in both lists
- **WHEN** a row has the same text in `provisional` and in `limits`
- **THEN** `check` reports that it is one or the other

Evidence: crates/parity/src/check.rs (`validate_entry`, `limits_fit_every_row_with_behaviour_and_are_no_provisional_values`)

### Requirement: A reason for having no recording is proven
`check` SHALL accept `no_recording` only on `done` rows and only when its claim holds. `java_edition` MUST be a `java/` worldgen row whose `evidence` is a tracked file of Java Edition 1.21.11 that a test of the row reads.

#### Scenario: Java row without frames
- **WHEN** a `done` `java/` row without `evidence` has `no_recording = "java_edition"`
- **THEN** `check` asks for committed frames of Java Edition 1.21.11

Evidence: crates/parity/src/recording.rs (`validate`, `only_done_rows_need_a_reason`, `java_rows_need_committed_frames_of_java_edition`), docs/decisions/0138-count-a-row-as-finished-only-when-it-was-checked.md

### Requirement: An ungiven item has no known source
`ungiven` SHALL hold only for an items row whose item the measured item table lists as not given, which belongs to no block, and which no creative entry, recipe, measured block drop, actor pick or signed book yields.

#### Scenario: An item that its block drops
- **WHEN** `minecraft:element_0`, which `/give` does not know but its block drops, has `no_recording = "ungiven"`
- **THEN** `check` reports that the reason is not proven

#### Scenario: An item of a block
- **WHEN** an item that `/give` does not know has the name of a block, or that name after `item.`
- **THEN** it is not ungiven, because what picking the placed block gives is not measured

Evidence: crates/parity/src/recording.rs (`unobtainable`, `an_item_counts_as_ungiven_only_while_no_table_shows_a_way_to_it`, `ungiven_covers_the_item_and_its_sub_rows_and_no_other_domain`)

### Requirement: Evidence is read by a test of the row
`check` SHALL reject `verified` evidence that no test of the row reads. A test reads it when a string literal in the code of its file, or of a module that file uses, names the file, or names its folder and its stem (or the part of the stem before or after a `-`). A folder MUST be named with its parent. Comments and attributes MUST NOT count.

#### Scenario: Evidence nobody opens
- **WHEN** a `verified` row cites a capture that only a comment of its test mentions
- **THEN** `check` reports "no test of the row reads evidence `<path>`"

#### Scenario: A helper opens the file
- **WHEN** the test calls `crate::command::exec::evidence::Replay` and that module names the capture
- **THEN** the evidence counts as read

Evidence: crates/parity/src/citation.rs (`Citations::read`, `only_code_names_a_file`, `a_name_put_together_needs_the_folder_and_the_part`, `a_folder_is_named_with_its_parent`, `a_module_the_test_uses_may_read_the_file`), crates/parity/src/check.rs (`verified_evidence_must_be_tracked_by_git`)

### Requirement: Checked rows are counted beside done ones
Every count table of `PARITY.md` SHALL show the checked rows and their share of the rows that apply. A row is checked when it is `verified`, or `done` with `no_recording` and without `provisional`.

#### Scenario: Done is not checked
- **WHEN** a domain has one `verified` row, one `done` row with an accepted reason and one `done` row without
- **THEN** its summary line shows 100% done+verified, 2 checked and 66.7% checked

Evidence: crates/parity/src/status.rs (`Entry::is_checked`, `done_is_checked_only_with_a_reason_and_no_open_value`), crates/parity/src/report.rs (`Counts::checked`, `checked_counts_verified_rows_and_those_that_need_no_recording`)

### Requirement: Row movement report covers reasons and limits
`parity diff` SHALL list the rows that newly claim a `no_recording` reason and count those whose `limits` changed. A row that lost a limit, or its reason without becoming `verified`, MUST be listed as weaker.

#### Scenario: A recording replaces the reason
- **WHEN** a `done` row with `no_recording` becomes `verified` without it
- **THEN** it is not listed as weaker

Evidence: crates/parity/src/diff.rs (`render`, `loss`, `reasons_and_limits_are_reported_and_their_loss_is_a_loss`)

## MODIFIED Requirements

### Requirement: Status entry schema
A status entry SHALL have a `status` of `missing`, `partial`, `done`, `verified` or `not_applicable`, and only the optional fields `owner`, `tests` (list), `evidence`, `gaps`, `provisional` (list), `notes`, `limits` (list) and `no_recording` (`ungiven` or `java_edition`). Any other field, status or reason MUST fail to parse, and a status file that fails to parse MUST fail both commands.

#### Scenario: Unknown field
- **WHEN** an entry contains a field outside the schema
- **THEN** loading the status file fails with a parse error naming the file

Evidence: crates/parity/src/status.rs (`Status`, `Entry`, `load`, `unknown_fields_are_rejected`, `a_reason_nobody_can_prove_is_rejected`)

### Requirement: Engine internals are rejected in free text
`check` SHALL reject an entry whose `gaps`, `provisional`, `limits`, `notes` or `evidence`, or a claim whose `area` or `owner`, contains (case-insensitively) `fun_`, `0x14`, `decompil`, `disassembl` or `rva `, so catalog text describes behaviour, not engine internals (decision 0016).

#### Scenario: Recovered function name in gaps
- **WHEN** a row's `gaps` mentions `FUN_1400abcd`
- **THEN** `check` reports that `gaps` contains `fun_` and asks to describe behaviour instead

Evidence: crates/parity/src/check.rs (`forbidden_provenance`, `validate_entry`, `forbidden_provenance_flags_engine_internals_case_insensitively`), crates/parity/src/claims.rs (`validate`), docs/decisions/0016-describe-behaviour-never-engine-internals.md

### Requirement: Status files are kept in canonical form
`generate` SHALL rewrite each status file in canonical form: a generated header, a `# <family> (<count>)` comment before each family, and one inline table per row in catalog order with fields in the order `status`, `owner`, `tests`, `evidence`, `gaps`, `provisional`, `notes`, `limits`, `no_recording`, empty fields omitted and the row label as a trailing comment. `check` MUST fail when a complete status file differs from that form, ignoring only CRLF/LF differences.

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

Evidence: crates/parity/src/report.rs (`render`, `Counts::percent`, `render_items`, `provisional_values_are_listed_once_with_the_rows_that_use_them`, `where_to_help_splits_open_rows_into_free_families_and_claims`, `item_registration_rows_are_labelled_and_behaviour_sub_rows_are_the_headline`), crates/parity/src/catalog.rs (`Domain::headline`), crates/parity/src/main.rs (`check`)
