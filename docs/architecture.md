# Asset system architecture

M0 establishes the crate boundaries. The following design targets
[runtime AS1](https://github.com/razedproduction/pragma.component-assets/issues/1)
and the [M1 editor slice](roadmap.md). Names illustrate the contract. The
[decision log](../DECISIONS.md) governs implementation.

## Ownership and dependencies

| Layer | Crate | Responsibility |
|---|---|---|
| 0 | `pragma_assets_core` | Paths, request IDs, handles, errors, limits and shared loader interfaces |
| 1 | `pragma_assets_mesh` | Levels of detail of plain mesh data, no I/O |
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
2. The normalized path, with the identity of the options if there are any (DECISIONS #19),
   identifies the asset in M1. Compatible duplicate requests share one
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

## Automatic levels of detail (M1b, DECISIONS #15 to #20)

`pragma_assets_mesh` takes and returns plain mesh data, without I/O, so an importer, a tool or a game
can call it. The `Gltf` loader calls it when a request carries `LodImport`.

```
primitives of a mesh -> weld equal corners -> quadrics -> collapse edges, the cheapest first
     -> at each target: a level with its own vertices, its triangle count and its error
```

- **Kept**: open borders, seams of texture coordinates, hard edges and borders of materials, as far as
  the error allows. A vertex only ever moves onto a neighbour, so all attributes are values from
  the file. A collapse that turns a triangle over or changes the topology is refused.
- **Primitives** of a mesh are simplified together. Where two touch in bitwise equal positions, they
  touch in every level.
- **Targets**: by default each level has about a quarter of the triangles of the one before. It stops at the
  chosen number of levels, at the largest error, or when little more can be taken away. A mesh that
  cannot be simplified stays as it is, which is no failure.
- **Error**: how far a level is from the original in shape and looks, estimated (DECISIONS #17).
  From it follows the size in pixels below which the level may be drawn, so that the difference
  stays under about a pixel.
- **Order**: ties are broken by index and one mesh is one sequential job, so results do not depend on workers.
- **Limits**: levels may use what the model left of the vertices, indices and decoded bytes of its
  request, in document order, and `max_working_bytes` of temporary memory, estimated before
  allocating. A mesh over them loads without levels, and `MeshLods::end` says so.
- **Cancellation**: dropping the server stops its running jobs within a few dozen milliseconds, or up to
  about a second while a mesh of a million triangles is prepared. Cancelling single requests is part of M2.
- **Counters**: `lods.*` in `Completion::counters` and `AssetServer::counters`.

What it does not do:

- Positions that are nearly but not bitwise equal are different places. Parts that only nearly touch may
  show a gap of up to twice the error.
- Pieces are never joined and never vanish. Foliage made of loose cards, and small separate parts
  that should merge, need an artist or an impostor.
- Two coincident layers, and edges shared by more than two triangles, stay as they are.
- A thin part may pass through itself in a coarse level. This is not checked.
- The error holds for the mesh as given, not for poses of a skin, and for scaling alike in all directions.
- Primitives drawn as separate objects measure their size from their own centres, so for a moment
  two of them can be at different levels, with a gap of about the chosen number of pixels.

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
