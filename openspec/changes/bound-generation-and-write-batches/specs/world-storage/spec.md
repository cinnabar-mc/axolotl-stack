## ADDED Requirements

### Requirement: Continuous BlazeDB saves make progress

The worker MUST bound queued and batched saves and flush at the batch limit or the first pending save's deadline.

#### Scenario: Saves arrive faster than the interval
- **WHEN** a save arrives every 25 ms with a 100 ms flush interval
- **THEN** the data file grows before saves stop or an explicit flush arrives
