# Research: OpenCode 2.3 session-message usage samples

- Query: Derive a sanitized fixture and safe cursor strategy after the user explicitly generated OpenCode usage for this repair.
- Scope: internal, read-only local usage metadata and JSON structural keys; no prompt/response text or tool inputs/outputs printed or persisted.
- Date: 2026-11-14

## Findings

### Evidence changed after initial diagnosis

The initial source schema inspection found empty v2 session tables. After the user generated usage, a new read-only probe found:

- Installed npm package `@opencode/cli` version `2.3.0`; native executable launched by the PowerShell wrapper. The installed package exposes no TypeScript source.
- `session_message`: 20 rows: assistant 14, idle 2, synthetic 2, user 2.
- `session_v2`: 1 row.
- `session_part`: 0 rows.
- All 14 assistant rows have numeric `data.time.completed`.
- Assistant `data` fields include `agent`, `content`, `cost`, `finish`, `model`, `rawFinish`, `snapshot`, `time`, `tokens`.
- `tokens` structurally matches legacy: numeric input/output/reasoning and cache.read/cache.write.
- `model` is now an object with `id`, `providerID`, `variant`; legacy reader assumes a string/modelID and would lose the actual model.
- `time` has created/firstToken/streamed/completed. Table time_updated followed completion by only a few ms in this finished sample; this does not prove all future updates behave identically.
- Message role comes from `session_message.type`.

### Actual usage-only totals

Read-only sum across the 14 assistant JSON payloads:

| Channel | Sum |
| --- | ---: |
| input | 31,830 |
| output | 2,419 |
| reasoning | 2,228 |
| cache read | 285,184 |
| cache write | 0 |
| total under existing llmusage OpenCode contract | 319,433 |

The session_v2 cached counters differ: input 31,914; output 2,422; reasoning 2,249; cache read 285,568; cache write 0. Therefore per-session cached counters are not a valid event-import oracle and must not be imported as additional usage. Some message rows have reasoning > output; shape alone does not prove whether the channels are disjoint. Preserve the existing OpenCode accounting contract unless primary upstream semantics establish otherwise.

### Inline tools

Assistant content entries had these structural types/counts:

- reasoning: 11; keys native/text/time/type.
- text: 2; keys text/type.
- tool: 19; keys executed/id/name/state/time/type.

All observed tool states were `completed`; state object keys were content/input/metadata/status. Tool time keys were completed/created/ran. All 19 entries had `executed=false` despite completed state. **Do not filter tool ingestion on executed**.

No tool arguments, outputs, text, paths, actual ids, or names were emitted by these probes. Use source `name` as the equivalent of legacy tool `tool`, and source `id` for stable identity, with parent message/session columns for association. Existing `opencode_tool_evidence` (`src/parsers/behavior.rs:234`) expects type=tool, tool=name, state.input; a narrow adapted value or a separate schema-specific projection can reuse classification. There are no session_part rows to rely on for these 19 calls.

### Sanitized synthetic fixture derived from observed structure

All ids, times, model/provider names, token values, and tool arguments below are replaced. Text/reasoning content, session title, project directory, snapshot, tool output, native reasoning and raw provider output were omitted. This is a minimal shape fixture, not a literal copied conversation.

```json
{
  "row": {
    "id": "fixture-message-1",
    "session_id": "fixture-session-1",
    "type": "assistant",
    "seq": 1,
    "time_created": 1000,
    "time_updated": 1201
  },
  "data": {
    "model": {"id":"fixture-model","providerID":"fixture-provider","variant":"max"},
    "time": {"created":1000,"firstToken":1050,"streamed":1190,"completed":1200},
    "tokens": {"input":100,"output":30,"reasoning":7,"cache":{"read":20,"write":40}},
    "cost": 0,
    "finish": "stop",
    "content": [
      {
        "type":"tool",
        "id":"fixture-tool-1",
        "name":"read",
        "executed":false,
        "state":{"status":"completed","input":{},"metadata":{},"content":[]},
        "time":{"created":1100,"ran":1110,"completed":1150}
      }
    ]
  }
}
```

Expected legacy-contract normalized channels: input=100, output=30, reasoning=7, cache_read=20, cache_creation=40, total=190. Model=`fixture-model`; event timestamp=completed; message/session association comes from row columns. Inline tool count=1. An incomplete fixture removes completed and finish while retaining partial token counters; it must not finalize an immutable imported event prematurely.

### Safe pagination options

The existing OpenCode reader uses time_created high water (`src/parsers/opencode.rs:168`) and immutable inserted event keys. V2 assistant rows mutate while streaming. Importing partial tokens and advancing a created-time cursor can permanently freeze an incomplete event because later finalization changes the same event key.

Recommended semantic boundary: only assistant rows with numeric JSON `time.completed` produce finalized usage. Existing ZCode code already documents completion-time visibility semantics (`src/parsers/zcode.rs:18`, `src/store/mod.rs:126`).

Two technical options:

1. **Completion-time watermark**: sort/filter on numeric JSON time.completed and id. This directly models finalization visibility and avoids reliance on every unrelated message update advancing time_updated. Preserve real table time_created separately for raw archive and recent-window behavior. Tradeoff: SQLite JSON expression has no dedicated upstream index, so sorting/scanning may cost more.
2. **Updated-time watermark**: sort/filter on table time_updated/id, restricted to finalized assistant rows. This is more index-friendly when the upstream schema indexes updated time, but correctness requires evidence that finalization always advances this column. The observed completed rows are consistent, but not lifecycle proof.

For either option, initialize each resumed scan at the entire high-water timestamp boundary (id empty), then skip ids already persisted at that timestamp. Starting at max saved id can miss a lower-id message that finalizes later in the same millisecond. Within a run, ordinary `(watermark,id)` keyset pages remain bounded.

Keep schema/cursor identity explicit. A legacy created-time cursor cannot silently become a v2 completed/updated-time cursor. Reset scan high waters safely on schema transition; preserve imported usage and stable event keys. The existing `inode` field is currently documented as identity fingerprint, while sqlite_status is diagnostics. Use an existing field only with an explicit documented schema-tag decision, or a narrow persisted metadata marker, rather than overloading numeric semantics invisibly.

Legacy part high water must not suppress inline v2 tools. V2 content tools should be committed with their parent finalized message and stable ids; repeated sync must deduplicate them.

### Focused regression cases

- V2 finalized assistant payload normalizes model.id, completed time and six token fields accurately.
- User/idle/synthetic rows do not become usage events.
- Incomplete assistant row is not finalized, later completion imports correct final counters even after a newer-created message already imported.
- Two messages complete with equal timestamp and lower-id one becomes visible later; later sync imports it.
- Legacy cursor transitions to v2 without losing prior usage or suppressing tools.
- 19 observed real inline tool calls motivate a structural tool fixture; `executed=false` with completed state still imports the fact.
- A second sync is idempotent; raw archive on/off and recent-days cursor invariants remain intact.

## Files Found

- `src/parsers/opencode.rs`: current legacy page/anchor/normalization/tool-reader pipeline.
- `src/parsers/behavior.rs:234`: existing OpenCode tool evidence classifier.
- `src/parsers/zcode.rs:18`: completion-watermark lifecycle rationale already used in this repository.
- `src/store/mod.rs:105`: OpenCode cursor fields and their current meaning.
- `docs/agents/passive-parser-onboarding.md`: sample and token-semantics gate.
- `C:/home/lyh/.npm-global/node_modules/@opencode/cli/package.json`: installed version and repository metadata; no copied user config.

## Related Specs

- `.trellis/spec/llmusage/backend/token-accounting-contracts.md`.
- `.trellis/spec/llmusage/backend/source-sync-contracts.md`.
- `docs/agents/passive-parser-onboarding.md`.

## External References

No external source used in this research. Package metadata points to `anomalyco/opencode`; parent owns upstream verification.

## Caveats / Not Found

- Only finalized real assistant rows observed; interrupted/in-progress fixture is synthetic until a lifecycle sample or upstream proof is available.
- Metadata reads never printed actual text/tool inputs/tool outputs/session titles or ids.
- No product edits, user database writes, or git operations performed.
- Prior schema-only recommendation against new parsing was based on empty tables and is superseded by this user-supplied real usage evidence. Remaining semantics and lifecycle constraints above still apply.
