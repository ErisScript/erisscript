# ErisScript compiler bug found by the benchmark: arrays of structs are corrupted

Found 2026-12-26 while preparing the Phase 10 benchmark. Current compiler
(HEAD = Phase 10, commit 1e6b14a). The language suite (55/55) does not catch
it: `tests/cases/struct_types.ers` only reads fields whose offsets coincide
with the corrupted layout.

## Symptom

Arrays of structs whose total size is not exactly 8 bytes store elements
with an **8-byte element stride** regardless of the struct's size, so
elements overlap and fields read back other elements' data.

- Struct size exactly 8 bytes (one float64 field, two int32 fields): works.
- Anything larger: corrupted.

## Minimal repro

```js
struct Vec3 { x: float64; y: float64; z: float64; }
const arr: Vec3[] = [{ x: 1.0, y: 2.0, z: 3.0 }, { x: 4.0, y: 5.0, z: 6.0 }];
console.log(arr[0]);  // expected { x: 1, y: 2, z: 3 }
console.log(arr[1]);  // expected { x: 4, y: 5, z: 6 }
```

Actual output:

```
{ x: 1, y: 4, z: 0 }
{ x: 4, y: 0, z: 0 }
```

## Evidence for the 8-byte-stride diagnosis

Element assignment into a 3-element array:

```js
arr[0] = { x: 1.0, y: 2.0, z: 3.0 };
arr[1] = { x: 4.0, y: 5.0, z: 6.0 };
arr[2] = { x: 7.0, y: 8.0, z: 9.0 };
// reads back: arr[0]={1,4,7}  arr[1]={4,7,8}  arr[2]={7,8,9}
```

Every read is consistent with both writes and reads using a one-float64
(8-byte) element stride: the backing store ends up as the float sequence
[1,4,7, 4,7,8, 7,8,9] read in overlapping 3-float windows.

Related: `push` of a struct into an empty array followed by reading
`arr.length` exits with code 1 and no output (silent failure), while
`arr[0]` prints zeroed y/z fields.

## Suspected area

Phase 9 notes say struct arrays use a raw-bytes element kind (EK_BLOB).
The element size used for that kind appears to be a fixed 8 bytes (one
word) instead of the struct's C-layout size from
`eris_mir::types::c_layout`.

## Impact on the benchmark

The "structs" benchmark could not use a `Vec3[]` for ErisScript. It uses
struct values in local variables instead (same op count per element
update, same printed checksum); see RESULTS.md §5.
