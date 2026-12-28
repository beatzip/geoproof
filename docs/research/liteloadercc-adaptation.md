# LiteLoaderCC: selected ideas for GeoProof

**Status:** design review / no runtime changes  
**Date:** 2026-12-28  
**Source reviewed:** [LiteLoaderCC](https://github.com/LiteLoaderCC/LiteloaderCC), `main` at `0980ccd470d7cb14f876a949422c12908f3b0067`  
**Target reviewed:** GeoProof `main` at `ca61861f270c3cfaf9fd5274bed25c862f9651c7`

## Executive decision

Do not merge LiteLoaderCC into GeoProof as a codebase or add Electron/Node, application binary injection, ASAR patching, or a general-purpose native plugin runtime.

The projects have different responsibilities and technology stacks:

- LiteLoaderCC is an Electron-based loader and plugin host for Claude Desktop, with a set of Claude-specific plugins and installer logic.
- GeoProof is a Rust/Windows utility with an existing provider abstraction, a tray UI, and a crash-aware snapshot/restore workflow.

There are, however, useful engineering ideas to adapt: explain data collection clearly, make privacy-related behavior explicit and user-controlled, mutate user configuration conservatively, isolate optional extensions behind narrow interfaces, and test failure paths. GeoProof already has some of the necessary foundations; avoid duplicating them.

## Source ideas and applicability

| LiteLoaderCC idea | GeoProof fit | Decision |
| --- | --- | --- |
| A home/settings surface that exposes plugin state and privacy switches | Useful as a future GeoProof diagnostics/privacy page, but there is no embedded web UI today | Adapt the UX concept, not the implementation |
| Claude Code privacy switches implemented by narrowly editing `settings.json` | The preservation principle is useful; the Claude-specific environment variables are not | Adapt only the safe configuration-mutation pattern if GeoProof adds settings |
| Plugin manifest, enable/disable state, RPC and renderer scripts | GeoProof has no plugin ecosystem or untrusted extension boundary | Defer; do not add a plugin framework pre-emptively |
| Plugin loader and Electron preload/IPC bridge | Electron-specific and unrelated to the Rust architecture | Reject |
| ASAR patching, process injection, application restoration | Unrelated to GeoProof's purpose and materially increases update and integrity risk | Reject |
| Anti-check / device inspection and anti-detection focus | Could encourage fingerprinting or evasion rather than transparency | Do not port |
| Privacy and risk documentation, data-flow analysis, failure logging | Directly useful | Adopt |
| Isolated plugin failure handling | Relevant only if a real extension system is later justified | Keep as a future design constraint |

## GeoProof baseline

The current repository already provides several compatible primitives:

- `crates/watcher`: `IpProvider` is a `Send + Sync` async trait; providers are explicit sources of external-IP data.
- `crates/geo`: `GeoProvider` is an explicit IP-to-region lookup boundary.
- `crates/snapshot`: original system settings are persisted for restoration, with a versioned snapshot and lock/heartbeat model.
- `crates/apply`: system mutations are separated behind appliers and registry/service abstractions, with rollback behavior.
- `crates/app`: tray status, logging and orchestration form the current user-facing control surface.

These boundaries are preferable to adding a generic plugin host. A future feature should extend the narrowest existing interface that matches its responsibility.

## Proposed design principles

### 1. Privacy and data-flow transparency

Add a diagnostics/privacy view only when the UI is being expanded. It should report facts about the current build and configuration, not make claims that cannot be verified.

It should clearly distinguish:

- **Read locally:** the external IP used for region detection and the Windows settings that GeoProof must inspect to save/restore the original state.
- **Sent over the network:** only the external-IP echo requests and the geo lookup requests already configured by GeoProof. Document provider hostnames, request purpose, timeout and fallback behavior.
- **Stored locally:** the original-settings snapshot, process lock/heartbeat and application logs under the existing application data directory.
- **Not collected:** no account credentials, browser history, hardware identifiers, device fingerprint, input activity, or general usage telemetry.

The list above is a target disclosure contract. Before presenting it as a guarantee, verify it against all production code paths and dependencies.

No telemetry should be introduced by this adaptation. Any future diagnostics export must be an explicit user action, preview the exported contents, and redact machine-specific or sensitive values by default.

### 2. Conservative configuration writes

If GeoProof later gains a user-editable config file or privacy preferences, use a dedicated configuration-store module with these invariants:

1. Parse and validate the complete document before changing anything.
2. If the file is malformed or has an unsupported schema, do not overwrite it; surface a clear error and preserve the original bytes.
3. Change only keys owned by GeoProof. Preserve unrelated user keys.
4. Write to a temporary file in the same directory, flush as appropriate, then atomically replace the target using platform-correct semantics.
5. Preserve file permissions where applicable; do not follow or replace an unexpected symlink without an explicit policy.
6. Never log secrets or entire configuration documents.
7. Add a schema version and tested migration path before changing the format.

The current `snapshot.json` store is not a general user-preferences store. Keep those concerns separate. Its crash-safety and restore semantics must not be weakened to reuse a generic config writer.

### 3. Keep extension points narrow

Do not introduce dynamic native plugins now. The existing `IpProvider` and `GeoProvider` traits already provide explicit, compile-time extension points for network providers.

If a concrete requirement later emerges for optional components, first define:

- the exact capability required;
- the data the component can read;
- whether it can write system state;
- its network access and timeout policy;
- its lifecycle and failure isolation;
- how it is disabled and removed;
- compatibility and signing/version policy.

Do not expose a general RPC method that can execute commands or read/write arbitrary files. Do not load arbitrary native code into the elevated process.

### 4. Auditable operations and error handling

For every operation that changes Windows state, diagnostics should make the operation understandable without exposing unnecessary machine-specific data:

- which setting category is being changed;
- the intended country/locale/timezone at a coarse level;
- whether the operation succeeded, partially succeeded, rolled back, or awaits retry;
- whether the original snapshot remains available.

Avoid logging raw external IP addresses by default. A country code and provider outcome are usually enough for operational diagnosis. Never log access tokens, credentials, or full request headers.

## Staged implementation plan

### Stage A — documentation only

- Keep this design note.
- Audit the actual production network endpoints and local reads.
- Add a concise data-flow section to the main README based on verified code, not assumptions.

**Exit criteria:** every disclosed network request and persisted data item is traceable to a code path.

### Stage B — tests around existing safety guarantees

- Test malformed and unsupported snapshot documents are preserved.
- Test failed writes do not destroy the last valid snapshot.
- Test partial apply/restore failures leave enough state for retry.
- Test that logs do not contain raw credentials or full configuration values.
- Test provider failures and timeouts do not trigger unrelated data collection.

**Exit criteria:** the tests demonstrate preservation of the current restore and least-privilege invariants.

### Stage C — user-facing privacy/diagnostics surface (only if justified)

- Expose current provider configuration, last provider outcome, current detection state and snapshot/restore state.
- Explain locally read data, network requests and persisted files.
- Keep any optional diagnostics export user-initiated and previewable.
- Do not introduce usage telemetry.

**Exit criteria:** UI values are read from actual runtime state and cannot silently change system settings.

### Stage D — revisit optional extensions only against a concrete requirement

Prefer compile-time Rust traits and explicit configuration. Re-open the plugin question only when there is a real third-party extension use case that cannot be served by the existing provider interfaces.

## Test checklist

- [ ] Malformed snapshot/config is not silently replaced.
- [ ] Unsupported schema is rejected without destroying the original file.
- [ ] Failed temporary write leaves the previous valid file intact.
- [ ] Atomic replacement behavior is tested on supported Windows filesystems.
- [ ] Symlink/reparse-point behavior is explicit and tested before general config writes are introduced.
- [ ] Provider endpoint list matches the privacy disclosure.
- [ ] No telemetry or additional network endpoint is added.
- [ ] Logs exclude raw IPs by default and never contain credentials.
- [ ] Apply/rollback/restore invariants remain unchanged.
- [ ] A provider failure does not stop restoration or erase the recovery snapshot.

## Out of scope

- Claude Desktop/Claude Code integration.
- Electron, Node.js, ASAR modification or app injection.
- Anti-detection, telemetry spoofing, account/device identity changes, or service-policy evasion.
- Hardware fingerprint collection.
- Arbitrary native plugin loading or privileged plugin RPC.
- New telemetry, analytics, or silent diagnostics upload.

## References

- [LiteLoaderCC repository](https://github.com/LiteLoaderCC/LiteloaderCC)
- [LiteLoaderCC plugin-host documentation](https://github.com/LiteLoaderCC/LiteloaderCC/blob/main/loader/plugin-host/README.md)
- [LiteLoaderCC privacy guide](https://github.com/LiteLoaderCC/LiteloaderCC/blob/main/docs/desktop-privacy-guide.md)
- [GeoProof repository](https://github.com/beatzip/geoproof)
