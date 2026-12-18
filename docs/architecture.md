# Asset system architecture

M0 establishes the crate boundaries. The following design targets
[runtime AS1](https://github.com/razedproduction/pragma.component-assets/issues/1)
and the [M1 editor slice](roadmap.md). Names illustrate the contract. The
[decision log](../DECISIONS.md) governs implementation.

## Ownership and dependencies

| Layer | Crate | Responsibility |
|---|---|---|
| 0 | `pragma_assets_core` | Paths, request IDs, handles, errors, limits and shared loader interfaces |
| 1 | `pragma_assets_vfs` | Mount resolution and source operations |
| 2 | `pragma_assets_server` | Request state, registry, scheduling, completion queues and watcher |
| 2 | `pragma_assets_formats` | Built-in loaders and validated, renderer-independent output types |
| 3 | `pragma_assets` | Public facade and registration of built-in loaders |

The two layer 2 crates are peers. Core defines the loader trait and the narrow dependency
interface of `LoadCx`. The server supplies that interface over the VFS. Formats can therefore
request dependencies without importing the server. Audio can register loaders from outside
this workspace. The engine's `pragma_engine_assets` owns frame integration and conversion
for consumers. GPU upload, font parsing, audio codecs and ECS storage stay outside assets.

## From request to visible data

1. On the caller thread, `load::<T>` validates the virtual path and type. Invalid requests
   return a typed error immediately. Each accepted call receives a monotonically increasing
   `RequestId` and returns a strong `Handle<T>` without waiting for I/O.
2. The normalized path identifies the asset in M1. Compatible duplicate requests share one
   slot and in-flight job. Each ID still gets one completion, including cache hits. Cloning
   a handle preserves its ID. Reject a conflicting type for an occupied path.
3. The server schedules bounded reads on the pragma.core executor's blocking pool and CPU
   work on the core pool. Workers return immutable candidates or typed failures to the
   server. Only the caller drives state transitions. Assets creates no threads.
4. Once per frame, `poll_completed` drains ready results without waiting, ordered by ID
   within the batch. Each record carries the ID, path, outcome and hash information.
   The engine queues the batch for the next frame through `FrameInput`. Only application
   at that boundary makes the new version visible through `get(&handle)`.

A slot starts pending. First publication makes it ready or failed. A strong handle retains
the slot across reloads. A weak handle adds no strong reference and can upgrade only while
the slot is live. Readers holding an old immutable version can finish using it after a swap.
M2 adds eviction after the last strong reference, grace periods, budgets and cancellation.
Stable identity across renames belongs to M3.

## VFS and loader contract

Use absolute virtual paths such as `/models/crate.gltf`. Resolve relative references against
the referring virtual directory. Validate decoded references by the same rules as top-level
paths. Reject traversal, OS path prefixes and escapes through links. Directory sources must
enforce containment at access time, including on Windows. A string prefix check is insufficient.

For read, list and metadata, consider matching mounts in descending priority with a stable
registration order for ties. Fall through on absence only. Merge listings by visible name
and sort them. Memory and directory sources share these semantics. Keep filesystem work,
including metadata checks, off the caller thread.

Select a loader by requested type: a single loader whose magic bytes match the first
32 bytes wins, otherwise a single loader listing the extension. Report ambiguous or
incompatible input as a typed error. A loader works in two synchronous stages separated by
asynchronous reads (DECISIONS #13): `dependencies(bytes, cx)` names the required inputs,
the server reads them within the limits, and `decode(bytes, cx)` receives them through
`LoadCx::inputs`. Loaders return a `Stage`; the server attaches the requested path and the
failing input to the `AssetError`. A single worker therefore never waits on another job. Texture references can carry independent
handles. Preserve document order for dependency requests and keep worker scheduling out of
the caller's ID sequence.

Apply `ServerConfig` limits to every loader, including dependency reads. Bound file and buffer
sizes, image dimensions and pixels, vertices, indices, nesting, reference depth and cumulative
decoded bytes per request. Check arithmetic, offsets and ranges before allocation or access.
Reject cycles and over-budget inputs with an `AssetError` carrying path and stage (read,
decode or validate). Publish only validated images, scene trees with meshes and materials,
or bounded font bytes.

## Skins and clips (DECISIONS #14)

Keep the document's node indices throughout `GltfScene`. A name is an optional label.
`Node.matrix` is local and column-major. For TRS nodes keep `Node.trs` as well, including
defaults (zero translation, identity rotation and unit scale). This preserves signed scale.
An explicit matrix and TRS are mutually exclusive.

- `Node.skin` binds a mesh instance to an entry of `skins`. A skin lists distinct joint nodes
  with a common ancestor. Its optional `skeleton` must be a common ancestor or the root joint
  itself. Keep one column-major inverse bind matrix per joint in palette order. Use identity
  matrices when the accessor is absent.
- Each skinned primitive has four indices and weights per vertex. Decode unsigned bytes or
  shorts to palette indices and floats or normalized unsigned bytes or shorts to weights.
  Check the indices against every skin using the mesh and the weight sum against one.
- `animations` and their tracks follow document order. A clip can also animate a node outside
  a skin. Allow each TRS property once per node per clip. Times are finite, non-negative,
  strictly increasing seconds. Translation (metres) and scale are float triples. Rotation is
  xyzw, float or normalized integer, decoded to float. Step and linear tracks have one value
  per key. Cubic splines have at least two keys, each with incoming derivative per second,
  value and outgoing derivative per second. Check unit length on rotation values only.
- Reject matrix targets, morph weight tracks and additional influence sets. Charge each
  decoded palette and track against the mesh decode budget, even for shared accessors.

The engine passes this data to Choreia (its architecture §5). Sorting the skeleton, remapping
the palette, sampling and root motion belong there. Static scenes have empty lists.

## Reload and replay

At a configurable interval a bounded watcher scans loaded sources for size or modification
time changes on the blocking pool. Coalesce changes per slot and discard stale candidates
by generation. `poll_reloads` reports results without blocking. Apply successful replacements
at a frame boundary. On failure report the error and retain the previous version. Cascading
reload of dependants waits for M2.

The engine records the application frame, ordered IDs, paths, outcomes, content hashes and
reload versions. Hash source bytes with BLAKE3, including required external buffers in stable
order with length delimiters. Independently loaded textures carry their own hashes. Include
the hash field on failures too, marking it unavailable when no complete input could be read.

If requests 2 and 3 finish during frame 8 while 1 is pending, apply 2 then 3 in frame 9.
Request 1 can arrive in a later frame. Sorting alone cannot reproduce those frame boundaries.
Replay uses the recorded batches, suppresses live watcher events and verifies matching content
before application. Hold early results until their recorded frame. If required data is missing
or differs, report a replay failure instead of silently shifting the event. M1's `assets_sim`
should compare identical recorded batches across worker counts and memory and directory mounts.
