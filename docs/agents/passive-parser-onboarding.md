# Passive parser onboarding gate

Use this checklist before adding any passive reader source. A passive reader does not install hooks or write third-party config; it only reads existing local artifacts.

## Required evidence

- Real local samples for normal, empty, and interrupted/error sessions.
- Sanitization note explaining whether prompts/responses are present and what was removed.
- Artifact discovery rule: path pattern, DB path, or log source.
- Cursor strategy: file fingerprint/offset, DB row id/timestamp, or cumulative snapshot delta.
- Token semantics: input, cache read, cache creation, output, reasoning, and total.
- Quality label: `precise`, `total_only`, or `estimated`.
- Privacy boundary: fields read, fields persisted, and whether raw archive is allowed.

## Required tests

- Fixture parse test from sample artifact to normalized `UsageEvent`.
- Sync-twice integration test: second sync inserts no duplicate events.
- Cursor regression for truncation/rotation/deleted file or DB rebuild.
- Rebuild/source-file guard test when the source uses file artifacts.
- Status/probe test for `passive_ready`, `passive_no_data`, `degraded_*`, or `estimated`.

## Stop rule

If samples or token semantics are missing, do not write a parser. Add only a descriptor/candidate note and mark the source blocked. The experimental tier below is the only exception.

## Experimental tier

Status: confirmed by the maintainer on 2027-01-01 for 2.3.0. Not implemented yet.

A source without local samples may have a parser when a maintained open-source implementation documents its paths and token channels and ships test fixtures for them. Such a source must:

- Be off by default and never turn on through an upgrade or an "all sources" selection.
- Show "not verified against real samples" wherever its status or totals appear, and use the `estimated` quality label.
- Cite the upstream repository, commit and license, and state which fields are inferred.
- Pass every test listed above, using fixtures rebuilt from the documented structure.

Real samples with an independent total are still required to leave this tier. Sources that need credentials, a network request or transcript text do not qualify.
