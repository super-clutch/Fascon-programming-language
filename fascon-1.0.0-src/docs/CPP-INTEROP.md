# Fascon 1.0 and C++ interop (`--emit-cpp` and `tools/cpp_bridge.py`)

[日本語](CPP-INTEROP.ja.md) | **English**

Google's Carbon tried to fold C++ templates, inheritance and raw pointers into the language itself; the specification and
the compiler grew, and memory safety and data-oriented optimization (True SoA, SIMD) became hard to keep. Fascon 1.0 does
not fold C++ into the language. It adds two tools that keep the boundary thin (December 2026; the version stays 1.0.0).

| Tool | Direction | What it does |
| --- | --- | --- |
| `fascon build --emit-cpp` (means 3) | Fascon → C++ | writes the generated C in a form C++17 / C++20 projects can compile or `#include` as is |
| `tools/cpp_bridge.py` (means 4) | C++ → Fascon | makes the C++ glue (`.cpp`) and the Fascon module (`.fsc`) from existing C++ headers |

What does not change:

- Without `--emit-cpp` the generated C does **not change by a single byte** (checked with the 11 modes of
  `python3 tools/compare_c.py` and with a raw byte comparison against the released compiler). Compiled as C, the runtime
  header `runtime/fascon2_rt.h` gives the same token stream as before; every C++ branch is under `__cplusplus`.
- No external crate is added to the compiler (`Cargo.toml`). `tools/cpp_bridge.py` runs on the Python standard library
  alone and is independent of the compiler.
- There is one language change: `extern "C"` imports (declarations without a body) may take views valid for the call only,
  and `f32` / `f64` cross the boundary (section 3). There are still no lifetime annotations, no `unsafe` and no raw pointers.

## 0. Try it

`examples/cpp_interop/` holds a stateful C++ class (`counter.hpp` / `counter.cpp`, which know nothing about Fascon) and a
Fascon program that uses it (`main.fsc`). On Linux / macOS (on Windows, gcc / g++ from MSYS2):

```sh
cd examples/cpp_interop
python3 ../../tools/cpp_bridge.py counter.bridge.json          # makes counter_bridge.cpp and counter_bridge.fsc
fascon build main.fsc --out-dir build                           # build/main.fascon.c and build/fascon2_rt.h
c++ -std=c++20 -O2 -Ibuild -c counter_bridge.cpp counter.cpp   # the C++ side
cc -std=c11 -O2 -DFASCON2_HOSTED_MMIO -Ibuild -c build/main.fascon.c ../../bsp/host/fascon2_plat_host.c
c++ *.o -o cpp_interop
./cpp_interop                                                   # prints expected.txt and stops with 0x000D at the end (exit code 70)
```

The last lines use the stale Id of a destroyed C++ object. The Fascon generation check stops it before C++ is reached,
prints `FASCON PANIC 0x000d a stale Id was used with @a[id]` and exits with code 70.

To make the Fascon side C++ as well, `fascon build main.fsc --out-dir build --emit-cpp` writes `build/main.fascon.cpp`;
compile it with `c++ -std=c++20 -O2 -DFASCON2_HOSTED_MMIO -Ibuild -c build/main.fascon.cpp` (the output is the same).

## 1. `--emit-cpp` (the C++17 / C++20 form)

### 1.1 Usage

```sh
fascon build app.fsc --emit-cpp            # build/app.fascon.cpp and build/fascon2_rt.h
fascon run app.fsc --emit-cpp              # build with a C++ compiler (c++ / g++ / clang++) and run
FASCON_CXXFLAGS="-std=c++20 -Werror" fascon run app.fsc --emit-cpp   # extra flags for the C++ compile
```

`// fascon-emit: cpp` in the first 20 lines of the file does the same (a marker shaped like `// fascon-target:`).
`fascon qemu`, `fascon bios`, `fascon stack` and board / EL0 images are built from the C output, so they refuse the C++ form.

### 1.2 Nine kinds of rewrite, no more

The C generation logic (`src/codegen*.rs`) is not touched: the finished C11 is rewritten once, at the very end
(`src/codegen_cpp.rs`).

| # | C11 (the plain output) | The C++ form | Why |
| --- | --- | --- | --- |
| 1 | `_Static_assert` / `_Alignof` / `_Alignas` / `_Thread_local` / `_Bool` / `restrict` | `static_assert` / `alignof` / `alignas` / `thread_local` / `bool` / `__restrict__` | C11-only spellings |
| 2 | `(fsc_Point){ .x = 1, .y = 2 }` | `fsc_Point{ .x = 1, .y = 2 }` | compound literal → aggregate initialization |
| 3 | `arena_a_alloc(&(fsc_Node){ .v = 7 })` | `arena_a_alloc(f20_cxx_tmp(fsc_Node{ .v = 7 }))` | the address of a temporary; a temporary in an argument lives until the call returns, and the callee copies it on the spot |
| 4 | `(fsc_Opt_i32){ .is_some = false }`, `{ 0 }` | `fsc_Opt_i32{ .is_some = false, .value = {} }`, `{}` | C zeroes left-out members silently, C++ warns |
| 5 | `void fascon2_main(void) {`, `const T fascon2_*[] = ..`, `extern T f(..);` | `extern "C"` added (variables without an initializer get `extern "C" { .. }`) | links with C BSPs as is; a namespace-scope `const` has internal linkage in C++, so tables keep external linkage |
| 6 | `static const f20_type_desc_t X;` (a tentative definition) | `namespace { extern const f20_type_desc_t X; }` | C++ has no tentative definitions (fascon-gc type descriptors) |
| 7 | names such as `new`, `this`, `class` | `new_cxx`, `this_cxx`, `class_cxx` | C++-only keywords |
| 8 | the leading comment | one more comment line and `#ifndef __cplusplus #error` | a C compiler stops on it |
| 9 | array designators `[60] = f`; `A \| B` where B reads what the checked arithmetic of A writes | a list in index order (gaps `{}`); A becomes a statement of its own first | C++ has no array designators; the operands of `\|` are unsequenced (C++ `-Wsequence-point`) |

Designated initializers are standard C++20. g++ and clang++ accept them as an extension under `-std=c++17` too (with
`-Wpedantic`, use `-std=c++20`). Fascon's C always lists members in declaration order, which is what C++20 requires.

### 1.3 Guarantees and what was checked

- All 66 programs of `tests/ok` (64 without the QEMU-only one and the EL0 image) in the C++ form: `fascon run --emit-cpp`
  prints `*.expected` (g++ 13 and clang++ 18).
- The 47 programs whose C output has no warnings under `-Wall -Wextra` have none in the C++ form with g++ / clang++
  `-std=c++17` / `-std=c++20` `-Wall -Wextra -Werror`. The warnings of the other 17 are those of their C output (unused
  variables and constants in the sources); the C++ form adds none.
- `runtime/fascon2_rt.h` passes g++ / clang++ C++17 / C++20 `-Werror` wrapped as `extern "C" { #include "fascon2_rt.h" }` in
  five configurations (default, SMP + generic-os, devices + GC + floats + crypto, with the implementation, freestanding with
  the implementation). As C, 396 translation units preprocess to the same text as with the previous header (gcc / clang,
  hosted / freestanding / SMP).
- Every function and table has C linkage, so C BSPs (`bsp/host/fascon2_plat_host.c` and others) link as they are.

### 1.4 `#include` from a C++ project (RAII, seq)

Generated arena functions (`arena_<name>_alloc` / `_get` / `_free`) and seq step functions are `static inline`. When one
C++ file `#include`s the C++ form, C++ RAII wrappers call them inline (no function call is left in between).
`examples/cpp_interop/raii.fsc` and `raii_host.cpp`:

```cpp
#include <cstdint>
#include "raii.fascon.cpp"   // the output of fascon build raii.fsc (the C++ form thanks to `// fascon-emit: cpp`)

class JobSlot {   // one slot of the Fascon table @jobs: allocated by the constructor, freed by the destructor
public:
    explicit JobSlot(const fsc_Job &v) noexcept : id_(arena_jobs_alloc(&v)) {}
    ~JobSlot() { if (id_ != 0u) (void)arena_jobs_free(id_); }
    JobSlot(const JobSlot &) = delete;
    JobSlot &operator=(const JobSlot &) = delete;
    fsc_Job *get() const noexcept { return arena_jobs_get(id_); }   // generation-checked; nullptr for a stale Id
private:
    fsc_Id_jobs id_;
};
// drive seq blink to completion: while (!fsc_blink(&state_, &count_)) {}
```

Rule: only one file may `#include` the C++ form (it holds the runtime implementation and `fascon2_main`). `fascon run`
cannot build this shape; compile it as the comment at the top of `raii.fsc` shows.

### 1.5 What cannot become C++ (F3602)

Shapes the rewrite cannot verify are error F3602 and no C++ form is written: brackets that pair across preprocessor
branches, `&(T){..}` outside a call argument, and the like (the current Fascon output has none; this guard is checked by unit tests
under `cargo test`). Use the C output without
`--emit-cpp`, or move that part into a small function. `fascon run --emit-cpp` runs on 64-bit PCs only (for a 32-bit CPU,
compile the output of `fascon build --emit-cpp` with that CPU's C++ compiler). MSVC is out of scope (GCC / Clang only).

## 2. `tools/cpp_bridge.py` (using C++ classes from Fascon)

### 2.1 The flow

```
counter.hpp (plain C++) ────────┐
counter.bridge.json (definition) ┼→ python3 tools/cpp_bridge.py ─┬→ counter_bridge.cpp (the C++ glue)
data/cpp_bridge_types.json ──────┘                                └→ counter_bridge.fsc (the Fascon module)
main.fsc: `import counter_bridge;` → counter_bridge::demo_Counter_new(10)? and so on
```

The compiler is not touched. Contributors only write a definition file and, when needed, type mappings in their project.

### 2.2 The definition file (JSON; TOML too with Python 3.11 or later)

| Key | Meaning | Example |
| --- | --- | --- |
| `name` | the output name (`<name>_bridge.cpp` / `.fsc`) | `"counter"` |
| `module` | the path used with `import` in Fascon; it becomes the C name prefix (`a::b` → `a_b__`) | `"counter_bridge"` (default `<name>_bridge`) |
| `headers` | the C++ headers to read (paths relative to the definition) | `["counter.hpp"]` |
| `include` | what the glue `#include`s (default: `headers`) | `["mylib/counter.hpp"]` |
| `capacity` | the default number of slots | `16` |
| `classes` | the classes to bridge (with namespaces) and per class `capacity` and `methods` (the member functions to bridge) | `{"demo::Counter": {"capacity": 8}}` |
| `structs` | POD structs | `["demo::geo::Vec3"]` |
| `enums` | enums | `["demo::Mode"]` |
| `lengths` | fixed lengths for pointer + length / `std::span<T>` parameters whose elements are not `uint8_t` (`Class::function.parameter`) | `{"demo::Counter::mean.values": 4}` |
| `types` | type mappings for this project only (C++ type → Fascon type) | `{"MyIndex": "u32"}` |
| `exceptions` | exception mappings for this project only (tried before the table) | `[{"cpp": "demo::Frozen", "fault": "EBUSY"}]` |

Options: `--out-dir` (default: next to the definition), `--types` (default: `data/cpp_bridge_types.json`), `--check`
(write nothing; exit code 1 when the files differ, for CI).

### 2.3 Scope

| Tier | C++ | Fascon side | Glue |
| --- | --- | --- | --- |
| Tier 1 | constructors | `fn demo_Counter_new(..) -> Result<Id<@cpp_demo_Counter>, FaultError>` | placement new into a free slot |
| Tier 1 | destructors | `fn demo_Counter_delete(obj: Id<@cpp_demo_Counter>)` | `std::destroy_at` |
| Tier 1 | const / non-const / static member functions | `fn demo_Counter_value(obj) -> i64` and so on (static ones take no obj) | `self->value()` / `demo::Counter::live()` |
| Tier 1 | `int8_t`..`uint64_t`, `bool`, `float`, `double` (and `int`, `size_t` and friends, section 2.7) | `i8`..`u64`, `bool`, `f32`, `f64` | fixed-width C types; platform-width types get `static_assert(sizeof(..))` |
| Tier 1 | POD structs (of the types above, enums, PODs and arrays of them only) | `#[stable_abi] struct demo_geo_Vec3 {..}` and `demo_geo_Vec3_zero()` | a copy with the same layout and `sizeof` / `alignof` / `offsetof` `static_assert`s |
| Tier 1 | namespaces `A::B` | the prefix `A_B_` | — |
| Tier 1 | `enum class E : uint8_t` | `const E_Name: u8 = ..;` | `static_cast` |
| Tier 1 | references to another bridged class `const Other &` | `Id<@cpp_Other>` | the object of that slot |
| Tier 2 | `std::span<const uint8_t>` / `const uint8_t *, size_t` | `&[u8]` (`&mut [u8]`) | span / pointer and length from `f20_slice_t *` |
| Tier 2 | `std::span<const T, N>`, `std::span<T>` / `const T *, size_t` (N from `lengths`) | `&[T; N]` (`&mut [T; N]`) | `T *` and N |
| Tier 2 | `T &` / `T *` (one value) | `&mut T` (`&T` when `const`) | `T *` |
| Tier 2 | functions that are not `noexcept` (may throw) | `-> Result<T, FaultError>` (usable with `?`) | `try { .. } catch (...)` → a FaultError code |
| Tier 2 | overloads | `add_i64` / `add_f64` (Fascon type suffixes; `_void` without parameters) | the same |
| Tier 2 | `using RingF4 = Ring<float, 4>;` | `demo_RingF4_*` | read with the template arguments filled in |
| Out of scope | unspecialized templates, multiple inheritance, virtual bases, RTTI (`dynamic_cast`), returning pointers / references / iterators of unclear ownership, `std::string` / containers, operators, variadic functions | — | an error when the definition asks for them, a note (and skipped) when they are merely in the header |

To use something out of scope, write **one thin facade class** on the C++ side that fits Tier 1 / 2, and bridge that
(section 2.8).

### 2.4 What is generated

The Fascon side (part of `counter_bridge.fsc`):

```rust
arena @cpp_demo_Counter: u32[8];        // a generation-tagged table holding the C++ slot numbers
extern "C" fn bridge_demo_Counter_add_i64(cpp_slot: u32, delta: i64) -> i32;

// C++: void add(std::int64_t delta)
fn demo_Counter_add_i64(obj: Id<@cpp_demo_Counter>, delta: i64) -> Result<(), FaultError> {
    let cpp_rc = bridge_demo_Counter_add_i64(@cpp_demo_Counter[obj], delta);   // a stale Id stops here with 0x000D
    if cpp_rc != 0 {
        return Err(fault(cpp_rc as i64));
    }
    Ok(())
}
```

The C++ side (part of `counter_bridge.cpp`):

```cpp
alignas(demo::Counter) unsigned char demo_Counter_store[demo_Counter_CAP][sizeof(demo::Counter)];
bool demo_Counter_live[demo_Counter_CAP];

int32_t counter_bridge__bridge_demo_Counter_add_i64(uint32_t cpp_slot, int64_t delta) {
    demo::Counter *self = demo_Counter_at(cpp_slot);   // an invalid slot also stops with 0x000D
    try {
        self->add(delta);
    } catch (...) {
        return fault_of_exception();                    // exceptions never leave the boundary
    }
    return 0;
}
```

The glue uses no template metaprogramming and no hidden dynamic allocation (`new` / `malloc`). Objects are built with
placement new in static tables and destroyed with `std::destroy_at` (what a class allocates inside belongs to that class).

### 2.5 How it stays safe

- **Raw pointers never reach Fascon.** Fascon holds `Id<@cpp_<Class>>` only; the table element (`u32`) is the C++ slot number.
- **Use after free, double free:** `demo_Counter_delete` gives the slot back and frees the Id, so its generation moves on.
  Reading `@cpp_demo_Counter[obj]` with the stale Id is stopped by the generation check at the commit point before C++ is
  called (panic 0x000D). The glue checks arriving slots too and stops with the same 0x000D when one is empty (two guards).
- **Exceptions:** functions that are not `noexcept` are caught inside the glue and turned into a FaultError code (the
  errno values), matched from the top of `data/cpp_bridge_types.json` (derived classes first), `EIO` when nothing matches.
  Constructor exceptions and full slot tables (`ENOMEM`) become the `Err` of `..._new`.
- **Views:** `&[u8]`, `&[T; N]` and `&T` are valid for the call only; the glue never keeps the pointer (section 3).
- **Calls back from C (errata item 6):** the checks hold even when the C++ side calls back an exported `extern "C"`
  function of the program during a call. A call to an import carries the effects of every exported function, so the
  liveness proofs of rows they may free expire at the call (a stale Id afterwards stops with 0x000D), a call made while a
  view or binding into such a table is live is F2502, and `fascon stack` stacks the exported frames on top of the budget of
  the C function. The bridge glue itself never calls back.
- **Threads:** slot tables have no lock; use them from one core or guard them on the calling side.

### 2.6 Names

- Fascon names: `A::B::Class` → `A_B_Class`, functions `A_B_Class_method`, the table `@cpp_A_B_Class`, PODs
  `A_B_Struct`, enum constants `A_B_Enum_Name`.
- C names: `<module with :: as _>__bridge_<Class>_<method>`. If the `import` path changes, change `module` and regenerate.
- Parameter names equal to Fascon keywords, builtins or names starting with `cpp_` get `_arg` appended.

### 2.7 Adding type mappings

Write them in `data/cpp_bridge_types.json` (for everyone) or in `types` / `exceptions` / `lengths` of the definition file
(for one project).

```json
"scalars": { "long": {"fascon": "i64", "c": "int64_t", "size": 8} }
"exceptions": { "list": [ {"cpp": "std::bad_alloc", "fault": "ENOMEM", "header": "<new>"} ] }
```

Types with `size` (`int`, `long`, `size_t` and other platform-width types) are checked by the glue with
`static_assert(sizeof(..) == size)`. On Windows (LLP64) `long` is 4 bytes, so the default stops there; fix it with
`types`, for example `"long": "i32"`.

### 2.8 Bridging out-of-scope C++: a facade

```cpp
// facade.hpp: a thin class that puts std::string and std::vector into Tier 1 / 2 shapes
class NameTable {
public:
    std::uint32_t add(std::span<const std::uint8_t> utf8);                 // strings come in as byte views
    std::uint64_t copy_name(std::uint32_t index, std::span<std::uint8_t> out) const noexcept;   // bytes written
private:
    std::vector<std::string> names_;
};
```

### 2.9 Building

The glue reads `fascon2_rt.h` (which `fascon build` writes next to the C). Headers that use `std::span` need C++20,
others compile as C++17. Link with the C++ compiler (for exceptions and the C++ runtime library).

| OS | C++ compile | C compile and link |
| --- | --- | --- |
| Linux | `g++ -std=c++20 -O2 -Ibuild -c counter_bridge.cpp counter.cpp` | `gcc -std=c11 -O2 -DFASCON2_HOSTED_MMIO -Ibuild -c build/main.fascon.c ../../bsp/host/fascon2_plat_host.c` → `g++ *.o -o app` |
| macOS | `clang++ -std=c++20 ..` (the same) | `clang ..` → `clang++ *.o -o app` |
| Windows (MSYS2) | `g++ -std=c++20 ..` (the same) | `gcc .. -D_CRT_SECURE_NO_WARNINGS` → `g++ *.o -o app.exe` |

## 3. The language change: views and `f32` / `f64` across `extern "C"` imports (December 2026)

For the zero-copy views of Tier 2 the `extern "C"` boundary (F3601) was widened as below. The first four rows affect only
shapes that used to be errors, so the meaning and the generated C of existing programs do not change. The last row fixes
an error of 1.0.0 (errata item 6) and affects only programs with both an exported `extern "C"` function and calls to
imports (the generated C of the 279 programs of `examples/` and `tests/` is unchanged in all 11 modes).

| | Before | Now |
| --- | --- | --- |
| types passed by value (imports and exports) | integers, bool, Id, Option<Id>, FaultError | + `f32` / `f64` |
| parameters of imports (declarations without a body) only | — | views valid for the call only: `&[u8]` / `&mut [u8]` (`f20_slice_t *` in C), `&[T; N]` / `&mut [T; N]` (`T *`), `&T` / `&mut T` (`T *`), where T is an integer, bool, `f32` / `f64` or a `#[stable_abi]` struct |
| parameters and results of exports (`extern "C"` with a body) | the by-value types above | unchanged (no views: F3601) |
| fields of `#[stable_abi]` | integers, bool, arrays of them, wire structs, #[stable_abi] | + `f32` / `f64` (IEEE-754 binary32 / binary64) |
| effects of a call to an import | none (calls back from C were not seen) | the effects of every exported `extern "C"` function: conflicts with borrows (F2502), the expiry of liveness proofs, the frames of `fascon stack` (errata item 6) |

Views remain Fascon second-class references: the borrow lasts until the call returns and Fascon cannot keep them. The C
side must not keep the pointer past the call (the glue of `tools/cpp_bridge.py` does not). A view of a table row
(`&mut @a[id]`) is only of a row that passed the generation check, and reduction column mirrors are rebuilt after the call
(the same result under every `--columns`: `tests/cpp_bridge/views.fsc`).

## 4. Map of the files

| File | What it does |
| --- | --- |
| `src/codegen_cpp.rs` | the nine kinds of `--emit-cpp` rewrite (reads C tokens losslessly, pairs brackets, rewrites item by item); a child module of `codegen.rs`, called at the end of `generate` only when `CgOpts::emit_cpp` is set |
| `src/codegen.rs`, `src/driver.rs`, `src/main.rs`, `src/qemu.rs` | `CgOpts::emit_cpp`, `// fascon-emit: cpp`, `--emit-cpp`, F3602, `<name>.fascon.cpp`, `fascon run --emit-cpp` (`build_host_cpp`; the C `build_host_as` is unchanged) |
| `src/sema.rs`, `src/universal.rs` | the boundary types of section 3 (F3601) and floats in `#[stable_abi]` (F3502) |
| `src/types.rs`, `src/flow.rs`, `src/codegen.rs`, `src/stack.rs` | errata item 6: exported functions count as callees of imports (`FnInfo::may_call_back`, `callback_exports`), the F2502 message, the frames of `fascon stack` (`CgReport::c_callbacks`) |
| `runtime/fascon2_rt.h` | the C++ branches (`F20_STATIC_ASSERT`, `F20_ALIGNAS`, `F20_LIT`, noreturn, overloads instead of `_Generic`, `f20_cxx_tmp`, `extern "C"` over the whole header) |
| `tools/cpp_bridge.py`, `data/cpp_bridge_types.json` | the bridge generator and its type table |
| `examples/cpp_interop/` | the example (`counter.*`, `main.fsc`, the generated files, `expected.txt`; RAII: `raii.fsc` / `raii_host.cpp`) |
| `tests/cpp_bridge/`, `tests/err/f3601_extern_c_view_export.fsc`, `f2502_view_callback.fsc`, `f2502_callback_value.fsc`, `f3307_secret_view_extern_c.fsc`, `tests/run_tests.py` | the view test, the call-back tests (`callback_view` / `callback_value`), the parsing test (`tricky`) and the automated checks; the unit tests of `src/codegen_cpp.rs` (`cargo test`) cover the nine rewrites and F3602 |

## 5. What was checked, and what was not

Checked (Linux x64, g++ 13.3 / clang++ 18.1): everything in section 1.3; `examples/cpp_interop` built with the Fascon
side in both the C and the C++ form, with g++ / clang++ C++20 `-Werror` for the glue, printing `expected.txt` and stopping
with 0x000D at the end; the generated functions inlined in the `raii` example (no call left in the object); the parsing
of `tricky` (notes for default arguments, attributes, nested enums, operators, copies and results that cannot cross; errors
for templates, multiple inheritance and virtual bases); `tools/cpp_bridge.py --check` keeps the generated files current;
calls back from C (`callback_view` / `callback_value` run in the C and the C++ form stopping with 0x000D, the frames of
`fascon stack`, F2502); a view of a `#[secret]` value passed to C in crypto mode is F3307; the unit tests of the rewrite
under `cargo test` (F3602 included); the C++17 form of the 11 programs of `tools/cross_check.py` compiled freestanding with
clang++ 18 (`-Werror`) for ARMv7, MIPS64, RISC-V64, AArch64 and x86_64 and linked with `bsp/portable-stub` and ld.lld (55
builds, not run).

Not checked: MSVC (out of scope), running on Windows and macOS, the glue on 32-bit targets (the `static_assert`s of
`size_t` and friends are written for 64 bits and are meant to be fixed through `types`), slot tables used from several
threads.
