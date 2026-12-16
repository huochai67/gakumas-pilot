# Gakumas Pilot architecture

Keep new activities cheap to write. A new event that uses existing game operations should need **one Lua module**, not a Rust command, a C# workflow, or a React page. Start with the smallest layer that owns the change.

## Where changes belong

| Change | Owner | Boundary |
| --- | --- | --- |
| Which items to buy, task order, event rules, recovery decisions | `scripts/daily/`, `scripts/events/`, `scripts/produce/` | Lua owns policy and orchestration. Keep decisions independent of the desktop UI. |
| Repeated navigation, waits, dialogs, and receipt checks | `scripts/lib/` | Reuse `nav`, `ui`, `dialog`, `shop`, and `exchange`. Keep one-off logic local until another task needs it. |
| Script discovery, configuration, live bindings, offline evaluation | `crates/pilot-lua/` | Expose reusable capabilities through `require("pilot")`. Do not register individual activities in Rust. |
| Session, state reduction, safety, cancellation, tracing, native solvers | `crates/pilot-core/` | Route game operations through `PilotEngine`. Keep expensive search and simulation out of Lua and the UI. |
| Wire messages, snapshots, and local control DTOs | `crates/pilot-protocol/` | Define data contracts, not game or UI logic. |
| Unity objects, game model reads, guarded inputs | `plugin/GakumasPilotBridge/` | Access Unity on the main thread via `MainThreadPump` and `BridgeDispatch`. Return data, never live Unity handles. |
| CLI, desktop commands, and presentation | `crates/pilot-cli/`, `crates/pilot-tauri/`, `ui/src/` | Share the engine and Lua runner. The CLI normally attaches to the running GUI session. Do not create a competing automation loop. |

## Adding an activity

1. Check existing scripts first. For an ordinary event shop, configure `scripts/events/exchange.lua` rather than copying its purchase loop. Keep time-limited events out of `scripts/daily/run_all.lua` unless explicitly requested.
2. For a new workflow, return a module with a stable dotted `id`, `name`, and `run(ctx)`. Add `description` and `configSchema` as needed. Discovery evaluates modules offline: **no game calls, writes, or task execution at module load**, including in imported helpers.
3. Use `pilot.config.from_schema(M.id, M.configSchema, ctx.args)` for configurable tasks. The namespace defaults to the task ID. Precedence is run arguments over saved values over schema defaults. Never persist transient overrides. Validate spending limits before acting, even when the form constrains them.
4. Separate planning from execution. A planner takes a snapshot and options and returns data; it must work without a game connection or config writes. See `scripts/lib/exchange.lua` and `scripts/produce/preview.lua`.
5. Use the generated configuration form first. Add a React view only for interaction the schema cannot express. Read the same manifest and config, invoke the same task, and display its verified result. Do not reintroduce Lua UI trees or duplicate defaults and purchasing policy in TypeScript.

## Game operations and safety

- Prefer a typed game read or action to matching text, paths, or coordinates. A new bridge method should expose a reusable observation or one guarded operation, not an entire activity. Keep the per-frame snapshot small; fetch detailed lists on demand.
- `SafetyGuard` evaluates the payload that reaches the backend. Only side-effect-free methods belong in `READ_METHODS` in `crates/pilot-core/src/guard.rs`. Never disguise a write as a read, elevate `confirm_danger` in a script, or use a generic click to work around a rejected action.
- Use `lib.ui.wait_until` with a deadline and a fresh predicate. Events wake the wait; they do not prove success. Propagate cancellation. Do not substitute fixed sleeps or unbounded retries for an observable condition.
- Bind confirmations to `expectedLayer` and the intended target. Re-resolve the foreground model in the bridge immediately before input. Reject unknown or stale dialogs, disabled controls, and changed offers. Only dismiss known receipts; cancel must never fall through to purchase confirmation.
- For spending, Lua chooses the exact quantity from a fresh quote. The bridge checks identity, currency, unit price, quantity, stock, total cost, and any reserve. If it moves a counter, read back both the control and the bound order. Never trust the game's preset or silently change the requested quantity.
- Distinguish transport delivery from business success. `not_started` means no input ran; `dispatched` means it may have run. An action status of `requested` is not a receipt. After uncertain delivery, re-read state and stop if the outcome is unclear. Never replay a purchase, draw, or claim to find out whether it succeeded.
- Verify the business result before reporting success or moving to the next item. For example, buying two units at 4,500 requires both `exchangedCount + 2` and `balance - 9000` for the same offer and wallet. Preserve the original rejection reason in the trace and task error.

## Changing a contract

- Keep method names and event kinds in English `snake_case`, JSON payload fields in `camelCase`, and user-facing labels consistent with the Chinese UI. Use English Conventional Commit subjects and bodies.
- Update the producer and all consumers together. For a bridge capability, check `plugin/GakumasPilotBridge/BridgeDispatch.cs`, the Rust guard and protocol, `crates/pilot-lua/src/host.rs`, and `scripts/types/pilot.lua`. Update `ui/src/api.ts` when the desktop DTO changes. Do not add a parallel registry.
- For snapshot changes, update both full reads and event reduction in `crates/pilot-core/src/state.rs`. Missing observations are not `false`; readiness belongs to the current layer only.
- Coordinate incompatible wire changes through the protocol handshake. If an older bridge cannot enforce a required guard, reject the operation before submitting it rather than silently degrading.

## Verification

Run the checks for the changed layer and its callers. See `README.md` for build prerequisites and deployment.

- Exercise Lua workflows with deterministic scenarios, e.g. `cargo test -p pilot-lua --test exchange` or `cargo test -p pilot-lua --test daily`. Cover changed limits, wrong targets, delayed receipts, and no duplicate submissions where relevant.
- For guard, state, or wire changes, run the affected `pilot-core` or `pilot-protocol` tests. For a bridge change, build `plugin/GakumasPilotBridge/GakumasPilotBridge.csproj` against the target installation's generated interop assemblies.
- For desktop changes, run `npm --prefix ui run build` and inspect the affected view. Keep CLI and GUI behavior consistent for the same task and configuration.
- Use captured snapshots and offline tests first. Do not spend live resources or deploy to a game installation without explicit authorization. Keep local settings, traces, game data, and build outputs out of commits.
