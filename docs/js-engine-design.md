# The design of gloria-js

Status: written on 2026-12-10. Sections 1 to 5 are implemented, with the differences in section 7.
Section 6 (the baseline JIT) is not implemented.
Section 8 lists three choices that have two good answers. The owner confirmed the recommended answers on 2026-12-10.

## 0. Goals and limits

- Rust only. The engine uses only `std`.
- Target machines: aarch64, riscv64, armv7 (32 bits). On armv7 only the interpreter runs.
- The baseline JIT must be able to use the data layout of the interpreter directly.
  Values, shapes, inline caches, and registers are all data that the JIT reads later.
- A reference in the heap is an **index**, not a pointer. Thus the full engine can be safe Rust.
  An incorrect index is a logic error, not a memory error. The machine code of the JIT gets an object with "base plus index".

## 1. Value representation

A value has 64 bits (`Value(u64)`). It uses NaN-boxing:

- If the high 16 bits are less than `0xFFF9`, the value is an `f64`. The only NaN is `0x7FF8_0000_0000_0000`.
- If not, the high 16 bits are a tag and the low 32 bits are the payload:

| Tag | Payload |
|---|---|
| `0xFFF9` | 32-bit integer |
| `0xFFFA` | Boolean |
| `0xFFFB` | `undefined`, `null`, empty (a hole in an array, a `let` that is not initialized) |
| `0xFFFC` | Index of an object in the heap |
| `0xFFFD` | Index of a string in the heap |
| `0xFFFE` | Index of a symbol |
| `0xFFFF` | Index of a BigInt in the heap |

Reasons:

- A value is `Copy`. The registers are a `Vec<Value>`. The JIT puts one value into one 64-bit machine register.
- A 32-bit integer has its own tag. Integer addition and array indexes do not use floating point.
- The payload has only 32 bits. Thus armv7 and the 64-bit machines use the same layout.
- A type check compares the high 16 bits. This is two instructions in the JIT.

## 2. Heap and GC

- The heap has areas: objects, strings, BigInts, symbols, and the boxes of closure variables. A reference is the
  index of a slot in its area. An area keeps its slots in blocks of 1024 slots. A full collection frees a block
  that has no item, and the next allocation uses the free slot with the lowest index: the memory of an area
  becomes small again after many items died.
- There is only one GC. It is mark and sweep. It does not move objects. A swept cell goes to a free list. The next allocation uses the free list first.
- When the GC runs: after the allocated amount is more than a threshold, the GC runs at a **safepoint**.
  The amount counts the heap items and the bytes of the large blocks (section 2b).
  A safepoint is a function call or a backward jump in the interpreter, the end of an interpreter run that
  Rust code started, or a call of `Vm::safepoint` in a native function.
- Roots: the register stack, the call frames, the global object, the table of built-in objects.
- The interned property names are not collected now (see section 7). A full collection frees the shapes that
  no live object uses (section 3, "The collection of shapes").

### Weak references and symbols

- **WeakMap and WeakSet** are ephemeron tables. The mark phase does not trace their entries. After the work list
  is empty, the value of each entry with a live key becomes live. This repeats until nothing changes.
  Then the GC removes the entries with a dead key.
- **WeakRef**: the GC does not trace the target. After the mark phase it sets a dead target to `undefined`.
  The constructor and `deref` add the target to a list of roots (KeepDuringJob). The list is cleared after each
  job, and when `Engine::eval_script`, `Engine::eval_module`, or `Engine::run_jobs` starts.
- **FinalizationRegistry**: the GC does not trace the targets and the unregister tokens. After the mark phase it
  moves the held value of each dead target to the cleanup list of the registry. The VM then queues one cleanup
  job for the registry. The job calls the callback with each held value. A callback never runs in a collection.
  The job ignores an error of the callback. `cleanupSome` is not installed.
- The GC clears the WeakRef objects and the FinalizationRegistry cells with the same marks.
- **Symbols** are in a heap area and are collected. The roots are the well-known symbols and the registered
  symbols (`Symbol.for`). An object keeps the symbols that are its property keys (the mark phase looks at each
  shape one time) and the private names of its private elements. A shape that a live object uses keeps the
  symbols of its keys. A full collection frees each other shape and the transition to it (section 3).
- `$262.gc()` of the test host asks for a collection (`Vm::request_gc`), because a native function cannot collect.
  The next safepoint of the interpreter collects the young items. A full collection follows when no native
  function is active (between jobs, or at the next safepoint of the script). `Engine::gc` is a full collection.

### Collections while a native function runs

A native function holds values in Rust local variables. The GC cannot see them. The engine has several hundred
native functions, and they read values directly from the heap. Thus the design does not record what a native
function holds. It uses the order of allocation.

- **Rule:** when Rust code starts a run of the interpreter (`Vm::run_nested`: a callback, a getter, a generator
  step, a promise job), the VM records a **mark**: the current point in the order of allocation.
  A collection at a safepoint of this run frees only items that are younger than the mark.
  All older items stay, also when no root refers to them. The mark phase traces them, because they can refer
  to young items.
- **Why this is safe:** at such a safepoint, each Rust frame below the run is stopped in a call. It got all its
  values before the run started. Thus each value that it holds is older than the mark. This is true for a value
  that it allocated, a value that it read from the heap, an argument, and a result of an earlier call.
  The rule needs no knowledge of the native function. The interpreter itself holds nothing at a safepoint.
- **Data:** each heap area has a list of the items that were allocated after the last full collection, in order.
  A mark (`GcMark`) is a length of each list. A collection of the young items removes the freed items from the lists.
  A full collection clears the lists.
- **Full collection:** a collection is full only if no native function runs (`native_depth == 0`).
- **The end of a run** is a safepoint too, with the result of the run as a root. After this point the Rust code
  that gets the result can read all live values.
- **The count:** `Heap::allocated` is the amount that no collection examined. A collection with a mark sets it back
  to its value at the mark. A collection is due when the amount after the applicable mark is more than the
  threshold. Thus a collection that can free only little does not delay a collection that can free much.
- **A long loop in a native function:** the garbage of an earlier callback is older than the mark of the next
  callback. Thus the rule alone keeps it until the native function returns. A native function with a long loop
  takes a mark before the loop (`Vm::gc_mark`) and calls `Vm::safepoint(mark, held)` in the loop.
  `held` has each value that the function got after the mark and that it uses later. This is the only place
  where a native function declares what it holds. The array methods with a callback do this (`each`, `reduce`,
  `find` in `builtins/array.rs`). A native function without a safepoint is safe, but its garbage stays until
  it returns to a run of the interpreter.
- **Rejected:** a list of temporary roots with each value that goes into native code. It is not complete: a native
  function also reads values directly from the heap (`sort` copies the elements to a Rust vector, and the
  comparator can remove them from the array). A write barrier on each heap write, or a handle for each local
  variable, changes each native function.
- **Stress mode:** `GLORIA_GC_STRESS=N` (or `Engine::set_gc_stress(N)`) makes a collection due after an allocated
  amount of N. With `N = 1`, each safepoint that follows an allocation collects. In a heap of more than 8 MiB
  (`STRESS_BYTES`), the amount grows with the other bytes: if not, a test with 100000 live objects needs hours.
  A use of a freed item stops the process (`reference to a collected slot`). `tests/gc.rs` has a native function that loses a value on purpose.

Later direction: a generational GC. Objects do not move. Thus the first step is "sticky mark bits", which does not change references.

## 2b. The count of the bytes, and the heap limit

A script that is not trusted controls how much memory the heap holds. Thus the heap counts its bytes, and a
host can set a limit (`Engine::set_heap_limit(bytes)`, `Vm::set_heap_limit`). An engine has no limit until the
host sets one. A host that has realms of an owner that it does not trust gives them a part of the limit
("The guest part"). `Engine::heap_bytes()` is the count now, and `Engine::heap_bytes_peak()` is its largest value.
The tests are `tests/heap_bytes.rs` and `tests/heap_limit.rs`.

### What the count has

The count is the sum of the sizes that the engine asks the system allocator for. It does not have the header
of the allocator for each block (the count adds an estimate of 16 bytes for each small block).

| Memory | How it is counted |
|---|---|
| The slots of the areas (objects, strings, cells, BigInts, symbols) | Each block of 1024 slots that has memory, with one mark byte for each slot |
| ArrayBuffer and SharedArrayBuffer | The length now. A buffer that can grow counts its current length |
| Typed arrays and DataView | The slot of the object. The bytes belong to the buffer |
| Strings | The code units of a flat string. A rope counts its slot; its parts count their code units. A rope that became flat counts the new text, and the parts stay until no value refers to them |
| Arrays | The capacity of the block of the elements |
| Objects | The capacity of the block of the property values. A dictionary object also counts its table and its list of keys |
| Map, Set, WeakMap, WeakSet | The capacity of the entries and of the buckets |
| BigInt | The digits |
| RegExp | The program, the names of the groups, and the source text |
| Functions | The bytecode, the constants, the position table, and the cache cells of each function that the compiler made, from the compilation until the function goes away (`bytecode::CodeCounters`). The source text of a compilation counts one time for all its functions. A static text of the host does not count. The mark phase does not read the code |
| Closures and environments | The slot of the closure, its list of cells, and the slot of each cell |
| Generators and async functions that wait | The registers and the arguments of the frame that is saved |
| The register stack, the arguments of the active calls, the job queue | The capacity |
| Property names | Their size. No collection frees them (section 7), so these bytes stay until the heap goes away |
| Shapes | Their size, from the time the heap makes them until a full collection finds no live object that uses them (section 3) |
| The names of scripts | The text of each name one time: all code and errors with one name share one string (`Heap::script_name`). A full collection frees a name that no code and no error keeps. A host names each script with the URL of its document, and a script controls that URL |
| Host data | `HostObject::heap_size()`. The default is 0. The host calls `Vm::note_host_bytes` when data becomes larger; without the call, the next collection finds the new size |
| Memory of the host that is not in the heap | `Vm::set_external_bytes` |

The heap adds to the count at each allocation and at each growth of a block. **Each collection calculates the
count again** from the live items: the mark phase adds the size of each item that it reaches. Thus the count has
no error that grows with time, and code that makes a block smaller does not report it. After a full collection
with no live value of a script, the count is the same as before the script, to the byte (`tests/heap_bytes.rs`
checks this for each kind, also with `GLORIA_GC_STRESS=1`).

Not in the count: the free list and the list of young items of each area (4 bytes for each item), the work list
of the mark phase, the tables of the realms and of Intl, the module records, and the temporary data of a native
function (the list in "The slack").

### When a collection is due

One heap item adds 1 or 2 to the allocated amount, and 128 bytes of a block add 1. Without a limit, only a block
of 1024 bytes or more adds to the amount: the rate of the collections for small objects is the same as before
the count existed. With a limit, a collection is also due when the count of the bytes grew by one half of the free
part of the limit since the last collection (not less than one thirty-second of the limit, 1 MiB at most),
and the threshold of the items is not more than that amount. Thus a heap that is not near its limit collects
at the rate of a heap without a limit. A script that allocates large buffers and drops them gets a
collection before it reaches the limit (`a_collection_is_due_after_an_amount_of_bytes`).

A collection marks all live items, so its time grows with the heap. The amount that makes a collection due is
thus not less than one half of the bytes of the heap after the last collection (`GROWTH_PART`), in units of 128
bytes: the garbage between two collections is at most one half of the heap, and the time of the collector for
each allocated byte does not grow with the heap. The amount is not less than the constant amount
(`GC_THRESHOLD`), and with a limit it is not more than one half of the free part. The stress mode has its
own amount (`the_number_of_collections_does_not_grow_with_the_heap`; the measurement is in `docs/performance.md`,
"The collections of a large heap").

The mark phase needs little memory of its own. The elements of a long array go into the work list in parts of
4096, and a collection of the young items takes the older items as roots in parts of 4096 slots.

### What happens at the limit

1. **An allocation whose size comes from the script throws a RangeError** when it does not fit: an ArrayBuffer, a
   SharedArrayBuffer, a typed array (`Array buffer allocation failed`), `resize`, `grow`, `transfer`, and a
   string (`Invalid string length`: `repeat`, `padStart`, `padEnd`, `join`, `+`, `concat`, a template, `replace`,
   `replaceAll`, `JSON.stringify`). The messages are the messages for the limits that existed before
   (1 GiB for a buffer, 2^29 code units for a string). Before the error, the engine collects if a collection is
   safe at that point: at an instruction of the interpreter, and in a native function that the interpreter
   called directly (`Vm::make_room`). With a limit, one string has at most one sixteenth of the limit in code
   units (one eighth in bytes), because many operations hold the string and a copy of it.
   The register stack that does not fit gives `RangeError: Maximum call stack size exceeded`.
   The collection before the error counts as steps: 2 steps for each live item of the heap. A script that
   catches the error and asks again comes to the step limit, and the time of its collections has a bound.
   If the heap is above the limit without the block, the next safepoint ends the call (item 2).
2. **Each other allocation is small, and it does not fail.** The count goes above the limit by a small amount.
   The next safepoint of the interpreter collects. If the heap is above the limit after the collection, the call
   ends with `EngineError::OutOfMemory`. `Vm::tick`, which each long loop of a native function calls, ends the
   call in the same way when the count is above the limit.
3. `OutOfMemory` is not a JavaScript error. It uses the path of the step limit (`Vm::fatal`): no `catch` block and
   no `finally` block runs, and the engine is in a correct state for the next call.
   A run that can suspend (section 5b) ends in the same way in each of its slices: the run is not suspended
   after the error, and the jobs that wait go away. The frames of a suspended run are roots, so they count.
4. The values that the script made are live after the call, and the heap is full. The next call must drop
   them, and it needs memory for that (a call, an event object). Thus the heap gets an extra part after an
   `OutOfMemory`: the bytes above the limit at that time and the reserve (one sixteenth of the limit, 2 MiB at
   most), one quarter of the limit at most. The extra part ends when a collection leaves the reserve free.
   A RangeError of item 1 does not use the extra part.

A block that grows (the elements of an array, the property values, the entries of a Map) grows to twice its
size. If a block of 64 KiB or more does not fit below the limit after that step, it grows by one sixteenth
(`heap::grow_vec`): the count passes the limit by a small step.

### The guest part

One heap can have realms of more than one owner: a page puts the documents of all its frames into one heap,
and a frame of another origin is not trusted by the page. Thus the heap has two accounts, the host account and
the guest account. Each realm is a realm of one account: `Vm::create_realm_in(guest)` sets it, and
`Vm::create_realm` gives the new realm the account of the current realm. The guest realms hold at most
`Vm::set_guest_heap_limit(bytes)` together. The host account has no limit of its own: it has the heap limit
minus the bytes of the guest account. Without a heap limit, the guest limit has no effect.
`Vm::guest_heap_bytes()` is the count of the guest account. The tests are `tests/heap_guest.rs`.

The heap has no owner for each item, and an allocation does no work for the accounts. The heap knows the bytes
of the guest account in two ways:

- **Between two full collections, the bytes that the heap grows by while a guest realm is current are
  bytes of the guest account.** The VM tells the heap the account when the current realm changes
  (`Heap::enter_account`). While the guest account is current, the heap limit in effect (`Heap::limit`) is the
  number of bytes of the heap at which the guest account holds its limit, so each check of the heap limit is
  a check of the guest limit, and "What happens at the limit" applies without a change: a RangeError, or the
  end of the call with `OutOfMemory`. The extra part after an `OutOfMemory` is one quarter of the guest limit
  at most, and each account has its own extra part. One string of a guest realm holds at most one sixteenth
  of the guest limit in code units.
- **A full collection calculates the count of the guest account again.** An object has the id of its realm
  (the field used padding before the accounts existed, so an object has the same size). A string, a BigInt, a
  symbol, and the box of a variable have no realm: they belong to the account of the object that the mark
  phase found them from. The mark phase has one work list for each account. It examines one account until
  that work list is empty; an object of the other account goes to the other work list. The roots of a realm
  (its built-in objects, its global declarations, its modules) go to the work list of its account, and the
  values of a WeakMap go to the work list of the account of the WeakMap. The other roots (the register
  stack, the handles of the host, the job queue) start in the host account, so a string that only such a
  root holds counts for the host account. The count has the slot of each item and the bytes that the item
  owns. The cost is one comparison for each object that the mark phase reaches, and only in a heap with a
  guest realm.

A collection of the young items does not calculate the accounts: it marks the old strings without a look at
their owners. If its mark is younger than the time when the guest account became current, it freed only
items of the guest account, and the count of the guest account becomes smaller by the freed bytes. If not,
the count of the guest account stays until the next full collection. Thus the count is never less than the
truth, and it can be more than the truth between two full collections.

A host that calls the engine through a native function (a page does this for each task) gets only collections of
the young items in its calls. They free the garbage of a guest, but the count can keep the bytes: without more, a
guest with few live values comes to its limit. Thus `Vm::host_safepoint`, at the start of each call of the host,
does a full collection when the count of the guest account grew by one half of the part that was free after the
last full collection (`Heap::guest_stale`). It also does one before each of the two calls after an `OutOfMemory`:
the first call can drop the memory, and the second one must not end because of memory that has no owner.

The mark phase does not count four kinds of bytes: the shapes, the names of scripts, the interned property names
with their strings, and the registered symbols. They count for the account that was current when they were made
(`Guest::fixed`). A full collection that frees a shape or the name of a script takes its bytes from that account
(`Heap::sweep_shapes`, `Heap::sweep_script_names`); the property names and the registered symbols stay until the
heap goes away. The bytes of code count for the account that compiled
the code (`CodeCounters` has the counter of the guest account). The code that the realms share counts for the host
account (section 2c, "One compilation for all realms").

A host that starts a call for a guest realm asks `Vm::guest_heap_full()` first. The heap limit ends a call
only at a safepoint of the interpreter after a collection is due, and the Rust code of the host can put memory
into the heap before that. The function is true when the guest account holds its limit and the largest extra
part; it collects first if the count can have garbage and no native function runs.

The cost, measured with `cargo run --release -p gloria-js --example bench` (the median of 3 runs for each of
the two binaries, 25 programs, no guest realm): the sum of the times was 2018.3 ms before the accounts and
2014.2 ms with them. The difference (0.2 %) is less than the difference between two runs of one binary
(1.4 %). An object has the same size as before.

What the guest limit does not stop:

- The memory that one native function makes before its next check ("The slack" below). The count has it, and
  the guest account is above its limit then.
- The memory that the host puts into a host object outside of a call (`HostObject::heap_size`). The host asks
  `Vm::guest_heap_room()` before it makes such memory for a guest realm.
- A new task of a guest realm. The host asks `Vm::guest_heap_full()` before it starts one: it is true when the
  guest account holds its limit, the largest extra part, and a reserve (`Vm::guest_task_room`; one sixteenth
  of the part, 2 MiB at most). The reserve lets a guest whose values are one allocation above the extra part
  start the task that drops them (docs/browser-design.md, section 9, "The part of the foreign documents").
- A realm of the host account that keeps values for a guest realm (the data of a message that a listener
  keeps). These values are values of the host account.

### The slack

The limit is not exact. These are the reasons, with the largest amount for each:

- **Between two checks.** A script allocates the threshold amount between two collections (1 MiB at most near
  the limit), and one native function allocates before its next `tick`.
- **A hash table that grows.** The table of a dictionary object and the buckets of a Map grow to twice their
  size in one step, and the engine does not control the step. The count can pass the limit by the size of the
  table: the largest measured value is one quarter of the limit (`Object.assign` to an object with 2^20
  properties, with a limit of 32 MiB).
- **Garbage inside a native function.** While a native function runs, a collection frees only the items that
  are younger than the innermost interpreter run (section 2, "Collections while a native function runs").
  Garbage that is older stays in the count until the function returns. Thus a script can get a RangeError or an
  `OutOfMemory` while the heap has garbage that a full collection can free. A page runs each task in a native
  function, but the garbage of a task is younger than its interpreter run, so this case needs a callback from
  a native function that makes garbage in each call (`sort`, `forEach`).
- **The slots of an area.** A block of slots that has one live item counts as a full block.
- **Temporary data of native functions.** It is not in the count while the function runs. The large ones:
  `repeat`, `padStart`, and `padEnd` build the result in a vector and copy it into the string (twice the
  result; the check before the build asks for both). `join`, `replace`, `replaceAll`, `concat`, and
  `JSON.stringify` build the result in a vector that the check reads after each part: one result, one eighth of
  the limit at most. To make a rope flat needs the flat text while the parts are live: one string. `JSON.parse`
  and `eval` hold the source text and the syntax tree. `structuredClone` (in the page) holds the serialized
  form. `Object.keys`, `Object.assign`, and the spread of an object hold the list of the keys (16 bytes for
  each key). `Array.prototype.sort` holds a copy of the elements. A match of a regular expression holds the
  backtrack stack: the step budget of the matcher limits it, and an engine without a step limit has no limit
  for it. The syntax tree and the bytecode of a script exist together while the compiler runs.
- **The system allocator.** The count has no fragmentation and no free blocks that the allocator keeps. Measured
  on macOS with `gloria-ref` and a limit of 256 MiB, for the scripts that fill the heap with objects, entries
  of a Map, properties, and the values of `JSON.parse`: the resident memory at the end was 261 MiB to 316 MiB
  when the allocator did not keep free large blocks (`MallocLargeCache=0`). With the default of the allocator
  it was 299 MiB to 701 MiB: the process kept the old blocks of the table of the Map that grew. A host on a small device also sets a
  limit of the operating system for its process.

## 2a. The interface for host objects

The host (the browser) puts its objects into the heap of the engine. A node of the DOM tree is one JavaScript
object that owns host data. There is no second heap, no reference count, and no wrapper table. The test
`crates/gloria-js/tests/host.rs` is a complete example: a tree of nodes with `parentNode`, `childNodes`,
`appendChild`, and event listeners. The names below are public in the crate root (`gloria_js::...`).

### Host data

```rust
pub trait HostObject: Any {
    /// The GC calls this in the mark phase. Report each value that the object refers to.
    fn trace(&self, tracer: &mut Tracer);          // tracer.mark(value)
    /// The exotic behavior. The default is none.
    fn hooks(&self) -> Option<&'static HostHooks> { None }
}

impl Vm {
    pub fn new_host_object(&mut self, proto: ObjId, data: Box<dyn HostObject>) -> ObjId;
    pub fn host_data<T: HostObject>(&self, v: Value) -> Option<&T>;
    pub fn host_data_mut<T: HostObject>(&mut self, v: Value) -> Option<&mut T>;
    pub fn check_host_this<T: HostObject>(&mut self, this: Value) -> JsResult<ObjId>;   // TypeError if not a T
}
```

- The host data holds `Value`s: other nodes, wrappers, listeners. `trace` reports them. Thus the GC collects a
  cycle between nodes and JavaScript objects, and it keeps each node that a live node or a live script value refers to.
- `host_data` is a safe downcast (`Any`). It gives `None` for a value that is not a host object of the type `T`.
- The sweep phase drops the host data. `Drop` cannot touch the heap. It can release resources of the host.
- `Vm::new_weak` makes a weak reference that host data can hold, and `Vm::weak_target` reads it: a list of live
  objects does not keep them (the live ranges of a document).
- A host object has ordinary properties too (an expando property of a script).

### Host classes

A class is a prototype object with native functions. A native function is
`fn(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value>` (`NativeFn`). The `Err` holds the thrown value.

```rust
impl Vm {
    pub fn new_object(&mut self) -> ObjId;
    pub fn method(&mut self, obj: ObjId, name: &str, length: u32, func: NativeFn) -> Value;
    pub fn accessor(&mut self, obj: ObjId, name: &str, get: NativeFn, set: Option<NativeFn>);
    pub fn data(&mut self, obj: ObjId, name: &str, v: Value, flags: u8);
    pub fn make_ctor(&mut self, name: &str, length: u32, func: NativeFn, proto: ObjId) -> ObjId;  // a global constructor
    pub fn call(&mut self, f: Value, this: Value, args: &[Value]) -> JsResult<Value>;
    pub fn get(&mut self, o: ObjId, key: PropKey, receiver: Value) -> JsResult<Value>;
    pub fn str(&mut self, s: &str) -> Value;
    pub fn type_err<T>(&mut self, msg: &str) -> JsResult<T>;
}
```

A method starts with `vm.check_host_this::<Node>(this)?`. Then it reads and writes the host data with
`host_data` and `host_data_mut`. The global object is `vm.realm.global`.

### Host state

```rust
impl Vm {
    pub fn set_host_state(&mut self, state: Box<dyn Any>);
    pub fn host_state<T: Any>(&self) -> Option<&T>;
    pub fn host_state_mut<T: Any>(&mut self) -> Option<&mut T>;
    pub fn set_roots_hook(&mut self, hook: fn(&Vm, &mut Vec<Value>));
}
```

The engine holds one value of the host. The native functions of the host read it (the prototypes of the classes,
the document). The GC does not look into it. Thus a JavaScript value in the host state is a `Handle`.

A host that keeps many values in lists of its state, and that changes the lists often, sets a roots hook. The engine
calls the hook at the start of each collection, and the hook adds the values to the roots. The page gives the nodes
of its lists in this way while a task runs (`page::task_roots`). The test is `the_roots_hook_keeps_a_node_of_the_host_state`
of `tests/host.rs`.

### Handles

```rust
impl Engine {                                   // the same functions are on Vm: root, unroot, handle_value
    pub fn root(&mut self, v: Value) -> Handle;
    pub fn unroot(&mut self, handle: Handle);
    pub fn value(&self, handle: Handle) -> Value;
    pub fn vm(&mut self) -> &mut Vm;
    pub fn call(&mut self, f: Value, this: Value, args: &[Value]) -> Result<Value, EngineError>;
    pub fn gc(&mut self) -> usize;
}
```

The rules for a `Value` in a Rust variable of the host:

- **In a native function** (the engine called the host): no rule. The function can hold values in local variables
  during calls into the engine (see "Collections while a native function runs" in section 2).
  If it has a long loop, it uses `Vm::gc_mark` and `Vm::safepoint`.
- **Outside of a native function** (the host calls the engine): a full collection can run in `Engine::eval_script`,
  `eval_module`, `run_jobs`, `call`, `gc`, `Vm::eval_source`, and `Vm::host_safepoint`. A value that the host
  uses after one of these calls must be a handle, or a live object must refer to it. `Engine::call` keeps its
  arguments. Its result is not a root. `Vm::call`, the functions that allocate, and the functions that define
  properties do not run a full collection.
- A handle is a root until `unroot`. The host must release it: a handle that refers to a node keeps the node.

### Exotic behavior

```rust
pub struct HostHooks {                          // HostHooks::NONE has no hooks
    pub get_own: Option<fn(&mut Vm, ObjId, PropKey) -> Option<Prop>>,
    pub set: Option<fn(&mut Vm, ObjId, PropKey, Value) -> JsResult<Option<bool>>>,
    pub delete: Option<fn(&mut Vm, ObjId, PropKey) -> JsResult<Option<bool>>>,
    pub own_keys: Option<fn(&mut Vm, ObjId) -> Vec<PropKey>>,
}
```

- The hooks are for properties that the host calculates: `list[0]`, `collection.name`, `element.dataset.x`,
  `element.style.color`. `HostObject::hooks` gives a static table. A hook gets the VM and the object, not the
  host data: it reads the data with `host_data`. It can allocate (a string for `dataset.x`).
- `get_own` gives the property for a key (`Prop::Data { value, flags }`). `[[Get]]`, `in`, `hasOwnProperty`, and
  `Object.getOwnPropertyDescriptor` use it. `set` and `delete` return `Ok(None)` for a key that the host does not
  handle. `own_keys` gives the calculated keys. They come before the ordinary keys.
- **An ordinary own property comes first.** The engine calls a hook only when the key is not in the shape of
  the object. Thus the fast paths and the inline caches of ordinary properties stay correct, and an ordinary
  object pays nothing: `get_own` is in the path of a lookup that found nothing, `own_keys`, `set`, and `delete`
  add one comparison of the object kind in the slow path.
- `Object.defineProperty` of a key that `get_own` gives goes to `set`, as Web IDL says for a legacy platform
  object: a data descriptor with a value calls `set`, and the definition succeeds only if `set` gives
  `Ok(Some(true))`. Another descriptor fails.
- Limits: `Object.defineProperty` of a key that `get_own` does not give makes an ordinary property (an index
  after the end of a list, for example). It hides the calculated property when the list grows.
  `get_own` must not run a script. A named getter that hides a property of the prototype chain needs no more
  work: an own property always comes before the prototype.

### Not done

- A host object is not callable and is not a constructor. A constructor of a host class is a native function
  (`make_ctor`) that makes the host object.
- The engine has no table from a host pointer to its object. The host keeps the `Value` of a node in the host data
  of the nodes that refer to it, or in a handle.

## 2c. Trusted code and guarded objects

A host writes a part of its bindings in JavaScript. That code runs in the realm of the scripts of the page, and it
uses the same built-in objects. Without a rule, a script changes `Array.prototype.push` or `Promise.prototype.then`,
and the code of the host then calls the function of the script with its internal values. The engine has a rule,
so the host does not have to keep a copy of each built-in function (the bindings of `gloria` call a method in 1742
places, and they have 125 `for...of` loops and 102 spreads).

The code is in `heap.rs` (`view`, `before_change`, `keep`, `change_kept`, `guard_realm`), `ic.rs`, `ops.rs`, and
`interp.rs` (`sync_trust`). The tests are `crates/gloria-js/tests/trusted.rs` and
`crates/gloria/tests/bindings_hardening.rs`.

- **Trusted code** is a script that the host compiles with `Vm::eval_trusted_script`. Each function of that script
  is trusted code (`FunctionProto::trusted`). Text that trusted code gives to `eval` or to `Function` is not trusted.
- **A guarded object** is an object that existed when the host called `Vm::guard_realm` (`MARK_GUARD`). The host
  calls it one time for each realm, after its bindings made their objects and before the first script of a page.
- **The kept copy.** Code that is not trusted changes a property or the prototype of a guarded object for the first
  time. Before the change, the engine makes a hidden object with the shape, the slots, and the prototype of the
  guarded object (`Heap::keep`, `MARK_KEPT`). The guarded object gets a dictionary shape of its own, and the inline
  caches start a new epoch.
- **The mode.** `Heap::trusted` is true while the innermost function of the interpreter is trusted code. A native
  function runs in the mode of its caller. Without a frame, and while a run is suspended, the mode is not trusted.
- **What trusted code reads.** In the trusted mode, a read of an own property, of the prototype, or of the own keys
  of an object with a kept copy uses the kept copy (`Heap::view`). Thus trusted code, and the native functions that
  it calls, see each guarded object as it was. The inline caches record the kept copy as the holder.
  A script that is not trusted sees its changes, as the standards say.
- **What trusted code writes.** A change that an instruction of trusted code makes goes to the object and to the
  kept copy (`change_kept`, `Heap::through`).
- **What a native function writes.** A change that a native function or a proxy operation makes never goes to a
  kept copy, also when trusted code called the function: the first such change of a guarded object makes the
  kept copy, as a change by a script does. The reason: a script can give trusted code a native function with a
  target that the script selected (`Object.defineProperty.bind(null, Array.prototype, 'push', d)` as a getter of
  a dictionary or as a callback, the setter of `__proto__` as a listener, a proxy for `Array.prototype`), and the
  engine cannot tell that call from a call that the host wants. Thus trusted code that changes a guarded object
  uses an assignment or `delete`, not `Object.defineProperty`, `Object.assign`, or `Reflect.set`: it does not
  see a change that it makes with a native function. A native function reads the kept copy in the trusted mode,
  as before. The tests are `crates/gloria-js/tests/trusted_review.rs`.
- **Global names.** Trusted code does not read the lexical declarations (`let`, `const`, `class`) of scripts that
  are not trusted. A global name is a property of the global object (a guarded object) for it.
- **Index properties.** Trusted code does not find an index property on a guarded object in a prototype chain
  (`hidden_element`): a script cannot put `Array.prototype[0]` under a hole of a list of the host.
- **Promises.** A resolve function, and the job of a thenable, keep the mode of the code that made them. Thus the
  read of `then` for a promise of trusted code does not find an accessor that a script put on `Object.prototype`,
  also when a job calls the resolve function.
- **The view of the scripts** (`Vm::in_script_view`). A native function of the host runs one operation in the
  mode that is not trusted, also when trusted code called it: the reads see each guarded object as a script sees
  it. A function that the operation calls runs in its own mode. When it returns, the operation continues in the
  view of the scripts: `sync_trust` does not give the trusted mode to the frame that was at the top when the call
  started (`view_floor`). The host converts a value of a script with it (the conversions of Web IDL: ToString, a
  member of a dictionary, the method of a callback interface, the iterator of a sequence). The host must not give
  it a value of its own: a getter or a `toString` of a script then gets that value. The test is
  `a_conversion_in_the_view_of_the_scripts_sees_what_a_script_changed` in `tests/trusted.rs`.
- **The boundary hook** (`Vm::set_boundary_hook`, `request_boundary`, `take_boundary`). A native function of the
  host asks for a call of the hook. The engine calls the hook when control goes back to code that is not trusted:
  after the native function that such code called, after a getter or a setter of trusted code that an instruction
  of such code called (`run_nested`), and before the next instruction of such a function. The page
  uses it for the reactions of custom elements, so a callback of a script never runs in an algorithm of the tree.
- **No tail calls.** A call in the position of a tail call in trusted code keeps the frame of the caller
  (`tail_call` in `interp.rs`). Thus `error.stack` shows each active function of trusted code. The sweep of
  `tests/bindings_hardening.rs` finds a call of a function that a script can change by the line of its caller:
  without this rule, `return o.m()` in a binding was a call of the script. Code that is not trusted has proper
  tail calls in strict code, as the standard says.

### One compilation for all realms

A page makes a realm for each document and runs the same bindings in each one. `Vm::eval_shared_trusted_script`
is `eval_trusted_script` for a text of the program of the host (`&'static str`). The tests are
`crates/gloria-js/tests/shared_code.rs`.

- **The code.** `Vm::shared_code` holds the compiled program for each text (the key is its address). The second
  realm of the heap runs the same program. The text is not in the heap. The next engine of the thread copies the
  code ("One compilation for each thread" below).
- **Why realms can share it.** A `FunctionProto` has no value of a realm. A closure takes the realm, the variables,
  and the prototype when an instruction makes it. An entry of an inline cache names a shape and an epoch of the
  heap, so it is correct for each realm; the prototype is in the shape, so objects of two realms have different
  shapes. A template object belongs to one realm: its key is the function, the number of the template, and the
  realm (`Vm::templates`).
- **The account.** The code counts for the host account, also when a guest realm is the first one that uses it. The
  code stays until the heap goes away.

**Functions that compile at the first call.** An empty document calls less than one tenth of the functions of the
bindings. Thus the compiler makes no code for a function in a shared text. It makes a `LaterCode`
(`FunctionProto::later`): the variables of the outer functions that the function names (`scope::outer_names`), and
its place in the text. `Vm::push_frame`, the one place that starts a function, calls `compile_later` for it.

- `parser::parse_function_at` parses the function again, and the compiler gets the variables from the `LaterCode`,
  in the same order. The closure gets the code, and the `LaterCode` keeps it for the other closures and realms.
- The first parse does not read the bodies of these functions ("The bodies of inner functions" below), so a syntax
  error in such a body and an error of the compiler show at the first call only. The test
  `each_file_of_the_bindings_parses_in_full` of `gloria` parses each file in full, and the test
  `each_function_of_the_bindings_compiles` compiles each function (`Vm::compile_shared_code`).
- These functions compile at once: a program and the functions directly in it (a file of the bindings is one function
  that the host calls), a function with a direct `eval`, a function in a default value of a parameter, a function
  that is not strict, and a function with less than 40 bytes of text.
- A guest realm can be the first one that calls a function. The code counts for the host account. Its size has
  an upper limit: the code of all functions of the text, which the page held from its start before this rule.
- The parser and the compiler need more stack than a call: 32 KB for the function of the bindings that needs most
  (release build). With less stack, the first call of a function gives the RangeError that each call gives at the
  limit of the stack, and a later call compiles the function. The case `call-dom-in-recursion` of
  `stack_probe.rs` makes such calls.
- A script can measure if a function of the bindings ran before in the heap, because its first call takes about
  10 microseconds more (the mean of all functions). This also tells a frame of another origin which bindings the
  page used. The clock of a script has steps of 0.1 ms (docs/browser-design.md, section 9, "The precision of time").

*The scripts of a page.* A page calls a small part of the functions of its scripts too, and their code was the
largest part of the heap of some login pages. Thus the functions of a script and of a module compile at their first
call (`bytecode::Later`), with these differences from a shared text:

- The first parse reads the full text, so each syntax error shows before the script runs. The compiler then makes a
  `LaterCode` for each function also directly in the program, strict or not. The tree goes away.
- These functions compile at once: a function with a direct `eval` in it or around it, a function in a `with`, a function in a
  default value of a parameter, a function with less than 40 bytes of text, and the code of a direct `eval`. A text from
  `eval` or `Function` with a lone surrogate also does, because the second parse does not have the surrogates.
- A function expression that a call runs where it is (`(function () { ... })()`) compiles at once, and also a function
  that such a call gets as an argument (`(function (f) { f(); })(function () { ... })`). A later compile parses them
  again for nothing.
- The first call parses the function again, and it skips the bodies of the functions in it ("The bodies of inner
  functions" below). `Program::regexps` has the positions of the regular expression literals from the first parse, so the skip is
  exact for each text. `Origin` keeps them: 4 bytes for each literal, and the count of the heap has them.
- If a skipped function must compile at once (a direct `eval`, a default value of a parameter), the parser reads it in full with all
  functions in it. With a skip at each level, one call read the text one time for each level: 75 levels around 1 MB took
  4.7 s, and now 0.2 s.
- The parser stops at the end of the function. In `for (f = a => a in b;;)` the first parse did not permit `in` in the
  arrow function, and without this end the second parse would read more.
- The code counts for the account of the text. The call adds one step for each byte of the text of the function: each
  level of functions in functions reads the text of the inner levels again, and the step limit must see this work.
- An error of the compiler (more than 65000 registers in a function) shows at the first call, and it ends the task.
- `check_second_parse` compares the second parse of each function of a text with the first parse: the same functions, and
  no missing name. `tests/later_page.rs` calls it for the difficult texts.

**The bodies of inner functions.** For a shared text, the parser does not read the body of a function in a
function (`parser::EvalOuter::skip_bodies`, `parser/skip.rs`). It reads the tokens of the body to its `}`, and it
collects each identifier that is not after `.` or `?.`, the private names, and the marks of `this`, `super`,
`new.target`, and a direct `eval`. The compiler needs only these names before the first call: they tell which
variables of the outer functions go into boxes (`scope::captured_names`) and which variables the `LaterCode` lists
(`scope::outer_names`). `Function::body_skipped` marks such a function, and `Function::names` has the names.

- The set has more names than the body mentions (property keys, labels, names that the body declares again). More
  names give more boxes and more upvalues, never a wrong variable. A missing name gives a wrong variable: the
  later compile takes the name as a global name.
- The rule for `/` looks at the token before it: after a name, a literal, `)`, `]`, `}`, `++`, or `--`, it is a
  division; else it starts a regular expression literal. This rule is wrong for some texts (`if (a) /b/.test(c)`).
  Thus the engine uses it only in texts of the host, which are fixed: `parser::check_skipped_bodies` compares
  the parse with a full parse (the same functions, and each name of a full body is in the set of its skipped body),
  and a host calls it in a test for each text. For a script, only the second parse skips bodies, and it knows the
  positions of the regular expression literals. It parses a body that starts with a string (the function can become
  strict) and a body that probably runs at once (`runs_now`), and each mention of `eval` counts as a direct `eval`.
- The parser reads the full body of a function directly in the program, of a function that is not strict, of an
  arrow function without braces, and of a function with less than 40 bytes of text (it reads the tokens, then
  goes back). If the compiler cannot make a `LaterCode` for a skipped function (a direct `eval`, a function in a
  default value of a parameter), it parses the function again and compiles it at once (`function_parsed_again`).
- The lexer gives no value for a plain name while it reads a skipped body (`Lexer::bare`), and the set uses the
  hash function of the engine: the text is trusted.
- The first call parses the function again with the same rule: the bodies of the functions in it are skipped.

Each function keeps the set of all names that it and its inner functions mention (`scope::all_names`). The
compiler asks for the set at each level around a function. Without the kept set, each question walked the full tree
again: an install walked each file three times.

### One compilation for each thread

Each document of a page has its own engine, so each load and each worker installs the bindings again. The first
engine of a thread that needs a static text compiles it (`Vm::shared_code`), and the code goes into a table of the
thread (`thread_code.rs`). The next engine of the thread copies the code into its heap. The tests are
`the_next_engine_of_the_thread_copies_the_code` (`tests/shared_code.rs`), `the_copy_has_empty_inline_caches`
(`thread_code.rs`), and `the_copy_of_each_file_is_its_compile` of `gloria`.

- **The form of the table.** The code cannot go to another heap as it is. An `Atom` is the number of a name in one
  heap. An entry of an inline cache names a shape of one heap: in another heap it can match a shape with other
  properties. `Origin` counts the bytes in the counters of one heap. Thus the table has a copy in which each `Atom`
  is an index into the list of the names of the text, with empty inline caches, and with counters of its own.
- **The copy into a heap** (`ThreadCode::copy_into`). The engine interns the names, changes each index into its own
  `Atom`, makes new empty inline caches, gives each function a new `FunctionProto::id`, and counts the bytes in its
  heap. A function that compiles at its first call stays so: the copy has an empty `LaterCode::code`, and the first
  call compiles the function in its own heap. The copy has no value of a heap, so each heap has one collector, as
  before.
- **The `Atom` fields.** `Instr::map_atoms` changes each `Atom` of an instruction. Its match has no `_` arm: a new
  variant of `Instr` does not compile until it is in an arm. `FunctionProto::name`, `LaterCode::outer`, and
  `LaterCode::name` are the other fields with an `Atom`. `Vm::compare_thread_code` compares a copy with a new compile
  in the same heap, with the names of the heap. A field that the copy does not change keeps an index of the list,
  which is another name in the heap, so the comparison finds it.
- **All files at the first install.** The first install of a thread puts each file of the bindings into the table,
  also the files that only a worker uses (`keep_all_files` in `crates/gloria/src/js/mod.rs`, `Vm::keep_thread_code`).
  Thus the start of a worker or of a document does not depend on what an earlier page of the thread did, and a
  script cannot measure it. The only file that a document does not run is `scope.js`: its compile adds about 2 M
  instructions to the first load. The test is `the_first_install_keeps_each_file` of `gloria`.
- **The memory.** The table holds the code of the texts for the life of the thread: for the bindings of a document,
  1.5 MB of code (3843 functions) and 0.2 MB of names. The table is not in a heap, and no limit of a page has it.

### The code from the build

The first engine of a process does not parse or compile the bindings: the build of the host does it
(`snapshot.rs`; `crates/gloria/build.rs`; the measurements are in `docs/plans/incremental-layout.md`, section 21).
The tests are `tests/snapshot.rs`, `the_decoder_does_not_panic_for_bad_bytes` (`snapshot.rs`), and
`the_snapshot_of_each_file_is_its_compile` and `the_first_install_compiles_no_file` of `gloria`.

- **The build.** `build.rs` of `gloria` has `gloria-js` as a build dependency. It compiles each file of
  `src/js/*.js` with `snapshot::encode` and writes the bytes to `OUT_DIR/bindings.snapshot`. `js/mod.rs` includes
  them with `include_bytes!` and gives them to each engine (`Vm::set_code_snapshot`). Cargo runs the script again
  when a file of `js/*.js`, `js/mod.rs`, or `gloria-js` changes, so the bytes always come from the engine and the
  texts of the same build. The repository has no generated file.
- **The bytes.** For each text: the list of the names, and the functions of the form of the table of the thread in
  breadth-first order. The tag of an instruction is the index of its variant in the list of the macro `instrs!`.
  Each number is little-endian with a fixed size, and no value is a `usize`. The decoder calculates
  `FunctionProto::bytes` on the machine that runs it (`FunctionProto::bytes_of`, `LaterCode::bytes`). The compile
  does not depend on the numbers of the names in the heap of the build: the test
  `the_encoding_does_not_depend_on_the_heap` encodes the texts in two orders. Thus a build on one machine gives the
  bytes for another one (an arm64 device, for example). A regular expression literal keeps its pattern and its
  flags, and the decoder compiles the pattern again. A BigInt literal is hexadecimal text.
- **The key.** The head has a format number and a fingerprint of the engine: a hash of the format, of the version of
  `gloria-js`, of the lists of `instrs!` and `small_enums!`, and of the text that names the fields of the other records. The index has the
  hash and the length of each text, and a hash of its bytes. The engine uses the code of a text only if each of them
  matches (`snapshot::find`). Else it compiles the text, as before. A text with a direct `eval` has no code in the
  bytes (`EvalSite` has scopes that the encoding does not have): `encode` gives an error, and `build.rs` prints it as
  a warning.
- **The lists.** The match of the encoder of an instruction has no `_` arm, the decoder makes each variant with its
  fields, and the encoder of a function names each field of `FunctionProto`, `LaterCode`, and `RareConstants`. Thus a
  new variant or a new field does not compile until the encoding has it. A change of the list changes the
  fingerprint. A change of the meaning of a field that keeps its type does not change the fingerprint: the build
  script then runs again with the new engine, because it depends on `gloria-js`.
- **Bad bytes.** The decoder reads each value with a bounds check, and each count must fit into the bytes that
  remain, so a bad count makes no large allocation. An index of a name, a value of an enum, a flag, a span, and the
  structure of the tree of functions are checked; the number of the cache cells must not be larger than the number
  of the instructions. A failed check gives `None`, never a panic. The decoder does not check the instructions
  themselves (a register or a jump target): after the hash of the bytes matches, the code is the code of the
  compiler of the same build. The test `the_decoder_does_not_panic_for_bad_bytes` gives the decoder 40000 changed
  entries without the check of the hash.
- **The table.** The decoded code goes into the table of the thread, and each engine copies it as before, with new
  empty inline caches. `Vm::thread_code_compiles` counts the trusted texts that the engines of the thread compiled;
  with the bytes of the build it stays 0.

### The cost and the limits

The cost: one byte of each object (it was padding), one test of that byte in the slow paths of the property
operations and at a write through an inline cache, and the mode at each change of the frame. A write of a named
property through a cache does not read the mode: no code writes a guarded object or an object with a kept copy
through a cache (`ic.rs`, `guarded_or_kept`). Thus a script also writes a named property of an object with a kept
copy on the slow path. `docs/performance.md` has the times.

The limits. A host must know them:

- The kept copy has the properties and the prototype. It does not have the array elements, the `extensible` flag,
  the private names, or the internal data of an object (the entries of a `Map`, the bytes of a buffer).
  A script that changes such data of a guarded object changes it for trusted code also. Thus trusted code must
  not keep a secret or a decision in a guarded `Map` or array that a script can reach.
- Only the objects of the time of `guard_realm` are guarded. An object that a script makes or gets later (an
  instance of a class of the host, a subclass) is not guarded: the script can give it own properties, and trusted
  code that reads a property of such an object reads the property of the script. Trusted code must read internal
  state from private names, from a `WeakMap`, or from host data, not from public properties.
- `instanceof` and a brand check with a public property tell nothing about an object of a script.
- Trusted code does not see a property that a script added to `Object.prototype`. This is on purpose for the
  internal work of the host: the read of a field of an internal record must not run code of a script. A
  conversion of a value of a script must see it, as the standards say: the host runs the conversion in the view of
  the scripts (`in_script_view`).
- A callback of a script that trusted code calls runs in the mode that is not trusted. What the callback changes
  in a list or a record of the host that it can reach is the task of the host.

## 3. Object shapes and inline caches

Object:

```rust
struct Object {
    shape: ShapeId,        // the properties, the slot of each property, the prototype
    slots: Vec<Value>,     // the property values, in slot order
    kind: ObjectKind,      // ordinary, array (with dense elements), function, host object, ...
}
```

Shape:

- The shapes are a tree of transitions. An empty shape plus one property gives a child shape. The same properties in the same order give the same shape.
- The prototype is in the shape. Each prototype has its own empty shape. Thus "same shape" guarantees "same prototype". Caches on the prototype chain need this.
- The attributes of a property (writable, enumerable, configurable, accessor) are in the shape, not in the object.
- If a property is deleted, an attribute changes, or there are too many properties, the object changes to its own "dictionary shape". It does not share this shape.
- Array elements are not in the shape. Dense indexes are in a `Vec<Value>`. A hole is the "empty" value. Only sparse indexes and indexes with attributes go into the shape.

The lookup table. A shape records one property and its parent. A shape whose number of properties is a multiple of 8
(`TABLE_STEP`) also has a table of all its properties. A lookup reads at most 7 shapes, then the table of the
nearest parent. Before, each shape with 8 properties or more had a table: the shapes of a realm with the bindings
of a page held 1221 KB, now 343 KB. A shape with one transition has it without a hash map (`Transitions`).

Inline cache:

- The bytecode instructions that read and write a property by name (`GetNamed`, `SetNamed`) and a global variable (`GetGlobal`, `SetGlobal`) each have one cache cell. A cell has 4 entries (`IC_WAYS`): one for each shape.
- Hit: the shape of the object is equal to the recorded shape. The instruction reads `slots[slot]` directly. Miss: the instruction uses the slow path and then updates the cache.
- An entry is for an own data property, for a data property on the prototype chain (method calls), or for a write that adds a property.
- The baseline JIT compiles the cache check to machine code: "compare the shape, read the slot". The address of the cache cell is a constant in the code.

### Later functions

A realm with the bindings of a page has thousands of functions, and a page reads few of them. Thus the engine makes
such a function at the first read of its property (`crates/gloria-js/src/later.rs`). The slot holds a later value
(`Value::later`): a source and an index.

- **The sources.** The native functions of the host and of the engine without captured values share one list in the
  heap (`Heap::later_natives`), so each realm has the same index for the same function. The methods, the getters, and
  the setters of a class or of an object literal in trusted code have their call as the source (`LaterSource`): the
  code and the variables.
- **Where they are.** Only an object with a dictionary shape holds later values. Such a shape belongs to one object,
  so a cache entry that objects share never finds one. Each read of a slot goes through `Vm::own_slots`, which makes
  the function and writes it into the slot.
- **No script sees a difference.** The name, the length, the realm, and the identity of the function are the ones of a
  function that the engine makes at once. Its guard state is the state of the object that holds it.
- `Vm::move_member` moves a member from one object to another without a read, so a later value stays later.

`Vm::collect_after` collects the garbage of the steps of a long start, also when no collection is due. The bindings make
much garbage at their start, and the next step then uses the same slots of the heap again.
docs/performance.md, "The size of a new document", has the numbers.

### The collection of shapes

Each realm makes a tree of shapes for its built-in objects, and a page makes a realm for each document. Before
the shapes were collected, a frame of another origin that navigated left 73 KB of shapes in the heap for each
navigation, and 20 frames that the page added and removed left 13 MB in the count of the foreign documents
(`docs/browser-design.md`, section 9, "The part of the foreign documents"). A collection of the shapes frees
this memory. The other choice was to move the bytes of a dead guest realm to the host account. That choice is
not correct: the memory stays, so a frame that navigates itself again and again fills the heap of the page.

- **Mark.** The mark phase marks the shape of each live object and each shape on its parent chain
  (`Tracer::shapes_seen`; it walked the chain before for the symbols of the keys).
- **Sweep.** After the mark phase of a full collection, `Heap::sweep_shapes` frees each other shape: it removes
  the transition from a live parent and the entry of `roots_by_proto`, it takes the bytes of the shape from the
  count and from the account that made it, and it puts the id into a free list. `push_shape` uses a free id
  again. A dictionary shape of a dead object goes into the same list (`free_dicts` is for the collections of
  the young items). A collection of the young items does not free shapes: it does not mark the shapes of the
  old objects. A transition from a live shape to a shape that went away makes a new shape the next time.
- **The inline caches.** An entry for an own data property of a shape that is not a dictionary shape depended
  only on the shape, so it was always valid. A free id can now go to a shape with other properties. Such an
  entry thus records `Heap::shape_era`, and a collection that frees a shape that is not a dictionary shape
  starts a new era. The other entries record `Heap::epoch`, and each collection starts a new epoch. A hit
  compares the recorded number with the two numbers. The numbers of the eras are `IC_ERA` and more, and the
  epochs are less, so one field holds both. After the era `u32::MAX`, no collection frees a shape.
- **The cost.** The sweep reads each shape one time. A collection that frees a shape makes the entries of the
  own properties miss one time. Measured with `cargo run --release -p gloria-js --example bench` (the median of
  3 runs for each of the two binaries, 25 programs): the sum of the times was 1975.0 ms before and 1994.1 ms
  after (+1.0 %). The sums of the 3 runs of one binary differed by up to 1.5 %.

## 4. Bytecode

The bytecode is **register-based**, not stack-based.

- One call of a function has a range of registers: first the parameters, then the local variables, then the temporary values. The registers are in one shared `Vec<Value>`. A frame records its start.
- An instruction has three addresses: `Add dst, a, b`. An instruction is a Rust `enum`. The code of a function is a `Vec<Instr>`.
- The compiler finds the location of each variable:
  - A local variable that no inner function uses is a register.
  - A local variable that an inner function uses is in a **box** in the heap. The register holds a reference to the box. The closure records the boxes that it uses.
  - A global `var` or function is a property of the global object. A top-level `let` or `const` is in the global declaration table.
- Call: the callee, `this`, and the arguments are in consecutive registers. The frame of the callee starts at the arguments. The arguments are not copied.
- The count of the arguments: a function that uses `arguments` only in the form `arguments.length` gets no
  arguments object (`scope::arguments_only_length`). The call puts the count of the actual arguments into a
  register of the frame (`FunctionProto::argc_reg`), and `arguments.length` reads that register. The register
  is a variable of the kind `LKind::ArgCount`: an arrow function reads it as an upvalue, and a generator keeps
  it in its saved registers. Each reference to `arguments` in the parameters, in the body, and in the arrow
  functions in it must be a read of `arguments.length` that is not the target of an assignment, `++`, `--`,
  or `delete`, and not the callee of a call, a `new`, or a tagged template. The function and its inner
  functions have no direct `eval`, and the function and its arrow functions have no `with`. Each other
  function keeps the arguments object. A different form of `arguments` that finds an `ArgCount` variable is an
  internal error of the compiler, not a wrong value. A read of a fresh arguments object gives the same count:
  no code can change the object before the read, because no code can get the object.
- A call does not recurse into the interpreter. The interpreter is one loop. A call from JavaScript to JavaScript only pushes a frame. Only a native function that calls JavaScript enters the loop again.
- Tail calls: in strict code, a call of a closure whose result the next instruction returns replaces the frame of the caller.
  The interpreter finds this at the call. The frame must have no handler, and must not be a generator or a `new` call.
- Exceptions: `try` pushes a handler on entry and pops it on exit. A throw unwinds to the nearest handler.
- `finally`: the compiler copies the finalizer to each exit of the `try` block.

Reasons for register-based bytecode:

1. The baseline JIT changes each bytecode instruction to machine code. A register is a Cranelift variable or a stack slot. One instruction becomes a short piece of IR. Stack-based bytecode needs a simulation of the operand stack to find where a value is.
2. There are fewer instructions. `a = b + c` is one instruction. Stack-based bytecode needs four. The cost of an interpreter is mostly the number of dispatches.
3. Ignition (V8), JavaScriptCore, and Lua are register-based. QuickJS and Boa are stack-based.

Cost: the compiler must allocate registers, and the instructions are wider.

## 4a. Source positions

An error tells the host and the author of a page where it came from: the file, the line, the column, and the
active calls.

- **What has a position.** The parser puts a marker before each statement of a statement list (`Stmt::Pos`).
  A call, a `new` expression, and a read of a property have their own position in the syntax tree (the `(`, the
  expression after `new`, the property name). A position is a byte offset in the source text.
- **The position table.** The compiler keeps the current position. When it emits an instruction and the position
  is not the position of the instruction before, it adds one entry to the table of the function:
  the index of the instruction and the position. `FunctionProto::positions` holds the entries as pairs of
  differences, each a variable-length integer (the difference of the position is zigzag-encoded).
  `FunctionProto::position(pc)` reads the table from its start.
- **No cost when no error occurs.** The interpreter never reads the table. The fast loop of the interpreter keeps
  the instruction index in a local variable. The general code writes it to the frame before it runs an
  instruction, because that instruction can make an error. This is one store for an instruction that is not in
  the fast loop.
- **Lines and columns.** `Origin` holds the source text of one compilation, the name of its file, and where it is
  in the file: the lines
  before it and the UTF-16 code units before it in its first line (an inline script of an HTML document), and
  whether it is the text of an `eval`. All functions of the compilation share it. The first report that needs
  a line makes the list of the line starts (`OnceCell`). A line and a column start at 1. A column counts
  UTF-16 code units.
- **The stack of an error.** When the engine makes an Error object (the constructors, and the errors of the
  engine itself), it records at most 10 active calls: for each call, the function and the instruction index
  (`ErrorData` in `ObjectKind::Error`). This is a small allocation, and no text is made.
  `Error.prototype.stack` is an accessor (the proposal for the stack accessor). Its getter makes the text in
  the format of V8: `Name: message`, then `    at name (file:line:column)` for each call. The setter makes an
  own data property. `Error.captureStackTrace(object)` gives an object an own `stack` property.
  `Error.stackTraceLimit` is not implemented.
  A call in the text of an `eval` or of the Function constructor shows as `eval at file, <anonymous>:line:column`.
  A function of the engine or of the host that has no file name shows as `<anonymous>`.
- **A value that is not an Error object.** When a value leaves a run of the interpreter without a handler, the
  VM records the call and the value (`Vm::throw_site`). A report for the same value uses the record.
- **A SyntaxError.** The parser gives the position. `EngineError::Parse` has it. A SyntaxError of a script of
  the host (`Vm::eval_script_at`) and of a module file is an Error object with the position in `ErrorData::site`.
- **The interface.** `Engine::set_script_origin(name, line, column)` and `Engine::eval_module_at` name the
  scripts of the host. `Vm::eval_script_at(source, name, line, column)` is the same for a host that runs a
  script in a native function. `EngineError::Parse` and `EngineError::Thrown` have `pos: Option<SourcePos>`,
  and `Thrown` has `stack: Option<String>`. `Vm::error_report(value)` gives the same for a thrown value:
  `ErrorReport { name, message, pos, stack }`. `pos` is the innermost call in a script that has a name and that
  is not the text of an `eval`. `Vm::current_pos()` and `Vm::current_stack()` give the position and the calls
  of the code that runs now.
- Measured on 2026-12-11 (Apple M-series, 24 threads): the Test262 run takes 13.5 s before and 14.3 s after;
  the sum of the 25 benchmark programs is 1838 ms before and 1846 ms after, which is in the noise of the runs.
  `try-catch`, which makes an Error object in each iteration, goes from 29.3 ms to 31.2 ms.

## 5. Interpreter, built-ins, regular expressions

- Interpreter: one `loop { match instr }`. It counts steps. The test runner uses the count for its step limit.
  A host can make a run suspend after a number of steps and continue it later (section 5b).
- The built-ins are in Rust: `fn(vm: &mut Vm, this: Value, args: &[Value]) -> Result<Value, Value>`. The `Err` holds the thrown value.
- Strings are UTF-16 (`[u16]`), as in the specification. Property names are interned in a table. A comparison of property names is a comparison of integers.
- Number to string: the shortest decimal that reads back as the same number. The Rust standard library gives the digits. The engine puts them into the JavaScript format.
- Unicode data has one version: 17.0.0. The Unicode functions of the standard library (`char::to_lowercase`,
  `char::is_alphabetic`, `char::is_whitespace`, and the others) have the Unicode version of the compiler, so the
  engine and the browser do not use them. `gloria_js::unicode` has the case mappings (`lowercase`, `uppercase`,
  `lowercase_text` with Final_Sigma, `simple_fold`) and the properties (`is_alphabetic`, `is_alphanumeric`,
  `is_white_space`). The case mappings are in `case_tables.rs` (11 KB of data); `scripts/gen-case-tables.py`
  writes it from the files that `scripts/get-ucd.sh` fetches. The properties come from `regexp/tables.rs`.
  `clippy.toml` of `gloria-js` and of `gloria` forbids the functions of the standard library. The test
  `unicode::tests::case_mappings_match_the_ucd_files` compares each code point with the files of the Unicode
  Character Database. To change the Unicode version, generate all tables of the engine again from one version.
- `Date.parse` (`builtins/date_parse.rs`) reads the Date Time String Format, and each other text with the rules of V8
  (`2026/01/02`, `2026-1-2 3:04`, `Jan 2, 2026`): ECMA-262 leaves these texts to the engine, and pages use them. Test262 has
  no tests for them. `tests/date_parse.rs` has 141 texts with the values of Chrome.
- Regular expressions: written for the engine, with backtracking (`regexp/`). The matcher does not use the interpreter.
  - The parser compiles the pattern of each literal one time. Thus an invalid literal is an early error.
    The compiled pattern is in the function (`FunctionProto::regexps`). Each evaluation makes a new object that shares it.
  - `builtins/regexp.rs` connects the matcher to `RegExp`, `lastIndex`, and the well-known symbols.
    The `String` methods `match`, `matchAll`, `replace`, `replaceAll`, `search`, and `split` call the method with the symbol.
  - The matcher gets the steps that remain before the step limit. The steps that it uses count as engine steps.
- Generators and async functions: on a `yield` or an `await`, the engine copies the registers of the frame into the heap. On a resume, it copies them back. An async function uses `GenStart` and `Yield` (section 5b, "Async functions").
- `with` and direct `eval`: the compiler cannot find the location of each variable. Only the code that they touch pays for them.
  - A function that contains a direct `eval`, and each function around it, puts all variables in boxes.
    The call site has a static description of the scope chain: the names, their kinds, and where each box is.
    `DirectEval` collects the boxes. The compiler compiles the eval code against the description. The boxes are the upvalues of the eval code.
  - The object of a `with` statement is a dynamic scope object. The variables that sloppy eval code adds to a function are in a second kind of dynamic scope object.
    A hidden variable in a box holds each object. Thus closures and eval code get it as an upvalue.
  - A name that the compiler does not find before the lookup crosses a dynamic scope uses a slow path: `WithHas` or `DynHas` for each object, in order, then `DynGet` or `DynSet`, or the static location.
  - A sloppy function with simple parameters has a mapped arguments object. Its parameters are in boxes. The object refers to the boxes.
  - The parameters with default values have a scope of their own. A `var` or a function declaration of the body with the name of
    a parameter is a second variable, and it starts with the value of the parameter. The compiler makes the second variable only if
    a function in the parameters mentions the name, because no other code can see the difference (`Compiler::body_scope`). If
    the function has a sloppy direct `eval` too, the body has a scope of its own with a second scope object for the
    variables of the eval code. Tests: `tests/param_scope.rs`, with the results of Node.
  - A sloppy function has the own property `caller` (old scripts read `arguments.callee.caller`). The value is the
    function that called the newest active call. It is `null` if the function is not active, if the caller is strict,
    or if the caller is a function of another realm. The property is not in the shape. A definition that succeeds
    puts it into the shape, and its value is constant from then on. The own property `arguments` is `undefined`.
- `using` and `await using`: a scope with such declarations has an array of resources in a register.
  `UsingAdd` adds the value and its dispose method. The compiler treats the scope as a `try` with a finalizer:
  each exit runs `DisposeStep`. `DisposeStep` calls the methods, last first, and makes a `SuppressedError` from a second error.
  It stops when a method needs an await. The await is bytecode, then `DisposeStep` runs again.
- Source text from a JavaScript string (`eval`, the Function constructor) can contain a lone surrogate. A Rust string
  cannot hold it. The conversion puts `U+FFFD` there and records the position and the code unit
  (`lexer::source_from_utf16`). The lexer puts the code unit back in a string literal, a template, and a regular
  expression literal. Source text from the host has no record, thus the usual path does no more work.
- Auto-accessors (`accessor x = 1`): the parser makes a getter and a setter that read and write a private field.
  No source text can contain the name of this field. The compiler evaluates the key one time.
- Decorators (proposal-decorators, the spec text of ecma262 pull request 2417; proposal-decorator-metadata):
  - The parser reads all forms. The compiler evaluates the decorators of the class before the class, and the
    decorators of an element before its key. A decorator that is a member expression gets its object as `this`, as
    for a call.
  - The compiler defines the elements as for a class without decorators. `ApplyDecorators` runs after the elements
    are defined and before the name of the class is initialized (`builtins/decorators.rs`). It calls the decorators
    in the order of ClassDefinitionEvaluation: the static methods, getters, setters, and accessors, then the same of
    the instance, then the static fields, then the instance fields, then the class. Each element in source order,
    and its decorators from the last to the first.
  - A replacement goes into the place of the original function: the property of a public element, the private
    element of the class, or the entry of the field list of an instance private method. A later element with the same
    key keeps its value, as without decorators. The class that the class decorators give is the value of the class
    binding, and the `this` of the static fields, the static blocks, and the extra initializers.
  - The field list has two more kinds of entries. Kind 7, after the private methods: the extra initializers of the
    instance methods. They run before the fields. Kind 6, before a field or the storage of an accessor: a slot that
    `apply` fills with the initializers and the extra initializers of the element. The initial value goes to the
    initializer of the first decorator, then to the next one (TypeScript and Babel do this; the spec text prepends
    the initializers to the original initializer, and then the original initializer would give the value). The extra
    initializers run after the field is defined. A static field has its slot in a register (`FieldInitializers`).
  - The extra initializers of the static methods run after the class binding is initialized and before the static
    fields; those of the class run after the static fields (`RunInitializers`).
  - A class with a decorator gets a metadata object. Its prototype is `Symbol.metadata` of the parent class, or null.
    `apply` defines it on the final class: writable, not enumerable, configurable. `Function.prototype` has no
    `Symbol.metadata` property (the metadata proposal gives it null; TypeScript and Babel do not).
- Modules: all top-level bindings of a module are in boxes. The body of a module is a function. It gets the boxes as upvalues.
  An import of a name is an upvalue that points at the box of the module that declares the name. Thus an import is a live binding.
  A module namespace object holds the box of each export.
  If the module has a top-level `await`, the body is an async function.
  The host loads module data through a callback (`Engine::set_module_loader`). The engine does not read files.
  The callback gives the bytes of the file (`ModuleData::Bytes`). The engine decodes them for a JavaScript module,
  a JSON module, and a text module (`type: "text"`).
  The engine loads the full module graph before it links.
  The callback can also answer `ModuleData::Pending`: the host does not have the file now. The engine then goes on
  with the other requests of the graph, and it keeps the load in a list (`module::Waiting`). The host calls
  `Vm::continue_module_loads` when it has more data. The engine asks again for each request that has no module, with
  the same arguments; it does not ask again for a request that has its module. `Vm::start_module` starts a module
  in this way and gives the promise of its evaluation: the link and the evaluation run in a job. `import()` waits
  in the same way. `Engine::eval_module` is for a loader that has each file: it gives `Unsupported` for `Pending`.
  The test runner uses `Engine::eval_module`.
  `import.meta` is an object without a prototype and without properties. The host fills it in a hook
  (`Vm::set_import_meta_hook`, the `HostGetImportMetaProperties` of ECMAScript): the engine calls the hook one time
  for each module, with the object and the name of the module. The engine has no URL code, thus `url` and
  `resolve` come from the host.
- Strings that become code: the host can give a hook (`Vm::set_compile_strings_hook`, the
  `HostEnsureCanCompileStrings` of ECMAScript). The engine calls it before it parses the text of a direct or
  indirect `eval`, of the constructors of functions, and of `ShadowRealm.prototype.evaluate`. If the hook throws,
  the caller gets the exception. The engine knows no policy: the hook reads the state of the host for the
  current realm. The text of the host (`eval_source`, `eval_script_at`, `compile_script_at`) does not go through
  the hook. A new built-in function that compiles a string must call `Vm::ensure_can_compile`.
  The hook gets a `CodeString`: the text, the function that asks (`CodeMaker`), and whether each part of the text came
  from a code object. A code object is an object of the host that has the text of code (`Vm::set_code_object_hook`, the
  `HostGetCodeForEval` of ECMAScript): `eval` runs its text, and `eval` of each other object returns the object. The
  browser uses it for `TrustedScript`.
  `import defer` gives a second namespace object of the module. Its internal methods evaluate the module at the first use
  of the export list. A module of the deferred graph that has a top-level `await` is evaluated with the importer.
  `import source` gives the module source object of a module. A JavaScript module has none, thus the link step throws
  a SyntaxError. Only a module that the host compiled has one (`ModuleData::HostSource`).
  A bytes module (`type: "bytes"`) gets the bytes without a decode step. Its default export is a Uint8Array on an
  immutable ArrayBuffer.
- Time: the engine has no time zone rules and does not read the system clock without the host (`clock.rs`).
  - `Engine::set_clock` gives the clock: the time now, and the identifier of the system time zone.
    `Date` and `Temporal.Now` use it. The default is the system clock and `UTC`.
  - `Engine::set_time_zone_data` gives the time zone data: the identifiers with their primary identifiers,
    the UTC offset at an instant, and the next and previous transition. The times are seconds since the epoch.
    The engine finds the gaps and the overlaps from the offsets. It ignores a transition that keeps the offset.
  - Without time zone data, a named time zone reports "not implemented". `UTC` and the fixed offsets need no data.
  - `Temporal` uses the definition of the proposal after its corrections of 2026: a difference on one date is a
    time, `round` to the day always gives the start of a day, and the relative instant of a rounding is not
    converted to a wall-clock time and back.
- Calendars: `Temporal` has the calendars of ECMA-402 (`builtins/temporal/noniso.rs`). The engine has the rules.
  - A calendar is two functions: the first day of a year, and the number of days in a month. The eras, the month
    codes, and the arithmetic come from them. An object keeps an ISO 8601 date and the calendar.
  - The Chinese, Dangi, and Umm al-Qura calendars use tables (`caldata.rs`, 2 kB). The tables are in the engine and
    not in the host, because they are small and they do not change. `scripts/gen-calendar-tables.js` writes them.
  - The Chinese and Dangi tables come from a calculation of the new moons and the solar terms, not from the ICU
    library: the ICU library has errors in some years (the leap month of 1987). Three new moons from 2057 to 2097
    are less than three minutes from midnight; the calculation cannot make sure of these dates.
  - A Chinese or Dangi date outside of the table reports "not implemented". The engine does not use an approximation.
- Realms: one engine can have more than one realm (`Vm::create_realm`). All realms use one heap and one GC.
  - `vm.realm` is the current realm. The other realms are parked in `vm.realms`. A parked realm holds its built-in objects,
    its global declaration table, its legacy RegExp values, and its module records.
  - The well-known symbols, the symbol registry, the property names, and the shapes are the same in all realms.
  - Each object records the id of the realm that was current when it was made (`Object::realm`, 16 bits in bytes
    that were padding). For a function object, this is the realm of the function.
  - A call or a construct of a closure or a native function of a different realm changes the current realm
    (`Vm::enter_realm`) and restores it on return and on a throw (`Vm::leave_realm`). The fast paths of `Call` and `New` in the interpreter
    compare the realm id of the callee with the current id. If they are different, they use `Vm::call` or `Vm::construct`.
    A generator resumes in the realm of its function. A bound function and a proxy have no realm of their own.
  - The fallback prototype of GetPrototypeFromConstructor: `Vm::default_proto_for` finds the role of the default
    object in the current realm and returns the object with the same role in the realm of `new.target`.
  - ShadowRealm (`builtins/shadowrealm.rs`) holds a realm id. A wrapped function is a native closure in the realm
    that receives it. The realm of a ShadowRealm has its own module records, and it records the realm that made it
    and the referrer of the code that made it (`Modules::outer`). The proposal gives the realm to the host as the
    referrer of `importValue`, and the host integration gives the realm the settings of the realm that made it: the
    engine gives the host that referrer, for `importValue` and for an `import()` in the code of `evaluate`.
    `Vm::continue_module_loads` continues the loads of the current realm and of the ShadowRealm realms that it made,
    also through other ShadowRealm objects; they use the module loader of the host for the current realm. A host
    whose base URL is not the URL of the script (the HTML Standard uses the API base URL of the document) resolves a
    relative specifier of `importValue` against the script that made the ShadowRealm.
  - The GC frees a realm. A realm lives as long as one of its objects lives: each object records its realm, and
    the mark phase of a full collection keeps a list of the realm ids that it finds (`Tracer::see_realm`). The roots
    of a full collection have the state of the current realm and of the realms that a call left and goes back to
    (`enter_realm`, `leave_realm`, `Vm::realm_stack`). When the mark phase finds the first object of another
    realm, it asks the VM for the roots of that realm (`Heap::collect_realms`). After the sweep the VM drops each
    parked realm that the mark phase did not find, with its template objects, and `create_realm` uses the id again.
    A ShadowRealm object counts as an object of its realm. A collection of the young items frees no realm.
    The roots of the realm of a ShadowRealm have the global object of the realm that made it, so `Modules::outer`
    never names a realm that is gone or a new realm with the same id. The roots of a realm also have the promises of
    the waiting loads of each ShadowRealm realm that it made, also through other ShadowRealm objects
    (`Vm::shadow_realm_roots`): `continue_module_loads` of that realm continues them, and the promise of an
    `importValue` must settle also when no script refers to the ShadowRealm object.
  - A host that holds only the id of a realm must also hold an object of the realm in a handle, for example the
    global object. The realm id has 16 bits: one engine has 65535 realms at most at one time.
  - A host that keeps state for each realm gives the engine two functions (`Vm::set_realm_hooks`, `RealmHooks`):
    `entered` runs after each change of the current realm, and `freed` runs when the GC drops a realm.
    `Vm::enter_realm`, `leave_realm`, `current_realm`, `realm_global`, `realm_count`, and `object_realm` are public.
    `Vm::cross_realm_caller` gives the realm whose code called the function that runs now, if that is another realm.
    The page uses them for frames (`docs/browser-design.md`, section 9).

## 5a. The stack guard

No input makes the engine overflow the stack of the thread. `guard.rs` has the limit; it is safe Rust.

- **The limit is an address.** `guard::set_stack_budget(bytes)` records "the address of a local variable minus
  `bytes` plus `STACK_RESERVE`" for the thread. `guard::stack_low()` compares the address of a local variable
  with that limit: one load and one comparison. The limit belongs to the thread, because the stack does.
  `Engine::set_stack_budget` is the same call. Without a statement, the first check records
  `DEFAULT_STACK_BUDGET` (512 KB) below itself.
- **A result that does not depend on the caller.** `guard::fixed_depth(f)` raises the limit for the time of `f` to
  seven eighths of the room of the budget below the call, if that is higher. A check in `f` then becomes true at
  the same depth in `f` for each caller with that much free stack. The browser uses it for the style and the
  layout, which a host and a script both start (browser-design.md, section 2, "Input that nests deep").
- **Each recursive function checks at its entry**, and it gives the error that its interface has for input that
  is too deep:
  - The parser (`Parser::enter`): `SyntaxError: nesting too deep`, the error of `MAX_DEPTH` (2000 levels).
    A chain of binary operators, member accesses, calls, assignments, or `**` is a loop in the parser, but each
    link is one more level of the syntax tree. The parser counts the links (`MAX_CHAIN`, 10000) and also needs
    `CHAIN_LINK_STACK` (256 bytes) of free stack for each link, because the drop of the tree and the other
    readers of member and call chains are recursive: `SyntaxError: expression too long`. The scope analysis
    (`walk_expr`) and the compiler read these chains with a loop: a chain of binary or logical operators
    (`binary_chain`, `logical_chain`; in `a ** b ** c` the loop also goes into the right side), a chain of
    assignments such as `a = b.c += d` (`assign_chain`), a chain of member accesses and calls such as `a.b(c).d[e]`
    (`access_chain`), and a chain of conditional operators `a ? b : c ? d : e` (`cond_chain`). A comma sequence
    is a list in the syntax tree. All links of an access chain use the same two registers. A recursive compile
    needed this stack for each link (measured with the longest chain that compiles with two stack budgets):
    in a debug build 19.0 KB for `.b`, 22.0 KB for `()` and `.b()`, and 18.3 KB for `? :`; in a release build
    0.4 KB for `.b` and 0.6 KB for `()`. On the thread of 2 MB of a debug test, a chain of 96 member accesses
    was too deep. Now the parser is the limit of these chains. The compiler still recurses for each level of
    the other forms: parentheses, unary operators, `new`, tagged templates, and the expressions in the arguments,
    the keys, and the literals.
  - The scope analysis and the compiler: `scope.rs` sets a flag, the compiler returns `TOO_DEEP`, and the
    caller makes the same SyntaxError. The parser stops first in almost all cases.
  - A call from a native function into the interpreter (`call_native`, `run_nested`, getters, proxies, bound
    functions): `RangeError: Maximum call stack size exceeded`. The count limit `MAX_NATIVE_DEPTH` (180) stays.
    `Vm::check_stack()` is the check for a native function that recurses on its own (`flat`, the DOM bindings).
    The call of a function in the interpreter does not use the stack of the thread: it has only the count
    limit `MAX_FRAMES`, and no second check.
  - `JSON.parse`, `JSON.stringify`, and the reviver: `RangeError`, with the count limits that they had.
  - The RegExp parser and compiler: the error of 250 levels of groups, which is `Unsupported`.
  - The module graph (`inner_link`, `inner_evaluate`, `resolve_export`, the star exports): `RangeError`.
    The walks of the async parents are loops.
- **Values that the engine frees or copies later do not recurse.** `FunctionProto` has a `Drop` that uses a
  work list, because the GC frees a function at a time when the stack can be at its limit. The `finally`
  block of a `try` is an `Rc`, so the compiler does not copy a tree. The derived `Drop` of the syntax tree
  recurses: the two limits of the parser keep it inside the stack that the parser had.
- **The reserve** is for the code between two checks: the functions that do not recurse, one step of each
  recursive function, and the functions of the host. `scripts/stack-probe.sh` runs each case of
  `crates/gloria/examples/stack_probe.rs` in its own process; the cases with `in-recursion` in the name do
  work at each small amount of free stack. With `STACK_PROBE_SLACK`, the probe states more stack than the
  thread has, which makes the reserve smaller. Measured on AArch64 (macOS): a release build passes all cases
  with a reserve of 16 KB and overflows with 8 KB; a debug build passes with 24 KB and overflows with 16 KB.
  `STACK_RESERVE` is 48 KB in a release build and 192 KB in a debug build. The default budget of a debug
  build is 1.5 MB, for the threads of `cargo test` (2 MB). The largest frames of the release build: `RuleSet::restyle` 9.9 KB,
  `RuleSet::style_document` 9.7 KB, `RuleSet::context` 7.8 KB, `Vm::new` 5.1 KB, `Builder::element` 4.1 KB,
  `Vm::run` 0.5 KB. The image decoders
  have larger frames (12.7 KB), but no recursive function calls them.
- **The stack for one level** (release build, AArch64, rustc 1.100.1): 1.6 KB for a pair of parentheses or an
  array literal, 2.2 KB for an object literal, 4.3 KB for a nested function expression, 1.2 KB for a block, 0.3 KB
  for a unary operator. The frames of the parser are small; one level of the grammar goes through 10 to 20 of them.
- **A function with many arms on a recursive path only dispatches.** A compiler can give each arm its own stack
  slots, so the frame is the sum of the locals of all arms, not the largest of them. rustc 1.100 does this more
  than rustc 1.96: the frame of `Parser::parse_statement_inner` grew from 1.5 KB to 2.6 KB, and the frame of
  `Parser::parse_unary` from 0.3 KB to 0.7 KB. The parse of the scripts of the bindings then needed more than
  the 76 KB that the guard gives on the thread of 128 KB of the probe. Now each arm of these functions is a call
  of a function with `#[inline(never)]` (`parse_if`, `parse_prefix`, `parse_postfix`, and the others), and only
  the frame of the arm that runs is on the stack. `parse_statement_inner` has a frame of 0.1 KB, and
  `parse_unary` has no frame. At the deepest point of the parse of the largest script of the bindings, the probe
  thread uses 67 KB with rustc 1.100.1 and 68 KB with rustc 1.96.0 (85 KB and 75 KB before the change). A new
  arm of these functions calls a function.
  `Compiler::expr_inner` follows the same rule. Each level of an expression goes through it. Its frame was
  18.1 KB in a debug build and 320 bytes in a release build (rustc 1.100.1, AArch64, the prologue in
  `llvm-objdump`). Now each form is a function with `#[inline(never)]` (`access_chain`, `update`,
  `yield_expr`, and the others), and the frame is 272 bytes and 80 bytes. In a debug build, one level of a
  unary operator now needs 3.7 KB (21.8 KB before), and one level of `**` or of an assignment 6.2 KB to
  6.4 KB (19.7 KB to 24.4 KB before). In a release build, one level of a unary operator needs 0.3 KB (0.6 KB
  before), and one level of `**` or of an assignment 0.5 KB to 0.6 KB (0.6 KB before).
  `Compiler::stmt_inner` and `Compiler::class_inner` follow the same rule. Each level of a statement goes through
  `stmt_inner`, and each class goes through `class_inner`. Each statement form is a function with
  `#[inline(never)]` (`if_stmt`, `for_stmt`, `switch_stmt`, and the others). The body of a class is a sequence of
  steps, with one function for each kind of member (`class_constructor`, `class_member`, `class_method`,
  `class_field`, and the others). The frames, before and after (rustc 1.100.1; rustc 1.96.0 gives the same frames
  in a debug build and frames within 32 bytes in a release build): `stmt_inner` 8.9 KB and 0.9 KB in a debug
  build, 384 bytes and 64 bytes in a release build; `class_inner` 11.2 KB and 1.7 KB in a debug build. In a
  release build, `class_inner` is inlined into `class`: 832 bytes for the two before, 368 bytes now.
  The stack of the compiler for one level (measured with the parse outside of the budget): in a debug build
  2.3 KB for a block (10.7 KB before), 2.0 KB for `if` and `while` (9.8 KB), 3.1 KB for `for` (9.7 KB), 3.3 KB for
  `switch` (9.9 KB), 4.4 KB for `try` (12.6 KB), and 16.5 KB for a class in a static block (33.0 KB); in a release
  build 0.4 KB for a block (0.8 KB), 0.6 KB for `try` (0.8 KB), and 3.1 KB for a class (3.8 KB). Now the parser
  is the limit of each of these forms in a debug build. On the thread of 2 MB of a debug test, 380 levels of
  blocks compile (174 before), 309 levels of `while` (190), and 234 levels of `try` (147).
- **Nested loops, functions, and classes.** One level of a nested `for` statement, function, or class goes through
  `Parser::parse_for`, through the parser functions of the function or the class, through the parser functions
  of an expression, and through `Compiler::function`. In a debug build each local and each temporary value has
  its own stack slot, and each `?` on a result of `R<Expr>` or `R<Stmt>` adds three slots of that size. The frames
  of a debug build were large: `parse_for` 13.0 KB, `parse_primary` 8.2 KB, `parse_binary` 6.3 KB,
  `parse_class_member` 5.2 KB, `parse_property` 5.1 KB, `parse_function_rest` 4.9 KB, `parse_paren` 4.1 KB,
  `parse_assign_inner` 3.4 KB, `parse_body` 3.3 KB, `parse_class` 3.2 KB, and `Compiler::function` 10.4 KB.
  The rules for a function on such a path:
  - It only dispatches. The work before and after the recursive call is in functions with `#[inline(never)]`
    (for example `parse_for_head`, `function_start`, `function_end`, `class_method`, `parse_property_method`).
  - It does not use `?` on the result of the recursive call: a `match` gives the value to the next step. A
    function of its own makes the large value (`return_body`, `assign_expr`, `binary_expr`, `push_pos`).
  - A step that collects many locals writes them into a structure of the caller (`Params`, `Paren`,
    `ClassHead`, `MemberHead`), and a step that makes the state of an inner function gives the state of the outer
    function as one value (`Outer`).
  - `Compiler::function` is a sequence of steps: `function_start`, `function_params`, `function_decls`, the
    body, and `function_end`.
  The frames after the change, debug build and release build (rustc 1.100.1; rustc 1.96.0 gives the same frames in
  a debug build, and frames within 16 bytes of these in a release build): `parse_for` 1.3 KB and 688 bytes (1.4 KB in a
  release build before), `parse_primary` 144 bytes and 704 bytes (1.2 KB), `parse_function_rest` 1.2 KB and
  544 bytes (896 bytes), `parse_class` 1.3 KB and 560 bytes (880 bytes), `Compiler::function` 1.0 KB and
  160 bytes (2.2 KB; 2.4 KB with rustc 1.96.0). In a debug build, the compiler needs 4.9 KB for one level of a
  nested function expression (14.5 KB before), and 8.1 KB for a method of a class in a method (17.7 KB).
  The levels that parse, before and after, on the thread of 2 MB of a debug test and on a thread of 512 KB with a
  release build (the stack budget is the size of the thread minus 4 KB; rustc 1.100.1; rustc 1.96.0 gives the same
  numbers in a debug build within 2 levels, and the release numbers in parentheses):

  | Form | Debug, 2 MB | Release, 512 KB |
  |---|---|---|
  | `for (;x;)`, `for-in`, `for-of` | 113 → 739 | 263 → 622 (263 → 622) |
  | `function f() {` | 132 → 425 | 165 → 273 (165 → 276) |
  | `(function () {` | 27 → 142 | 45 → 108 (44 → 107) |
  | `(() => {` | 27 → 134 | 48 → 95 (47 → 95) |
  | `x =>` | 68 → 351 | 116 → 210 (112 → 220) |
  | `({ m() {` | 25 → 125 | 47 → 87 (45 → 86) |
  | `(class { m() {` | 24 → 121 | 43 → 93 (42 → 92) |
  | `(class { static {` | 27 → 133 | 49 → 110 (48 → 108) |
  | `(class { f =` | 29 → 162 | 57 → 134 (56 → 134) |
  | `{` | 377 → 645 | 389 → 407 (395 → 407) |
  | `a = a = ...` | 490 → 930 | 812 → 651 (713 → 623) |
  | `1 ** 1 ** ...` | 297 → 527 | 884 → 665 (884 → 665) |
  | `switch (x) { case 1:` | 277 → 336 | 479 → 457 (479 → 457) |

  After this change, the last three forms needed more stack in a release build: the optimizer had inlined all
  steps of an assignment and of a binary operator into one function, and one level was two frames. Now the
  parser reads a chain of assignments and a chain of `**` with a loop (`parse_assign_tail`, `parse_exp_right`).
  Each operand gets the same steps as from a recursive read, and a list holds the targets or the left sides that
  wait for their right side. The links count as the links of a chain (`MAX_CHAIN`, `CHAIN_LINK_STACK`): a chain
  that is too long gives `SyntaxError: expression too long`, not `nesting too deep`. The scope analysis
  (`walk_expr`, `walk_operators`) and the compiler (`assign_chain`, `binary_chain`) read these chains with a loop
  too. `parse_switch` keeps the steps before and after the statements of a clause in functions of their own
  (`parse_switch_head`, `parse_case_head`, `case_stmt`, `parse_switch_end`): its frame in a release build was
  960 bytes and is 608 bytes now. `parse_expr_stmt` is not inlined into `parse_statement_inner` any more: the frame
  of `parse_statement_inner` was 304 bytes in a release build and is 96 bytes now. The levels before and after
  (the forms `var a; a = a = ... 1`, `1 ** 1 ** ... 1`, and `var x; switch (x) { case 1: ...`; parse, and parse
  with compile):

  | Form | Debug, 2 MB | Release, 512 KB |
  |---|---|---|
  | `a = a = ...`, parse | 926 → 7344 | 646 → 1816 |
  | `a = a = ...`, compile | 286 → 7339 | 646 → 1814 |
  | `1 ** 1 ** ...`, parse | 525 → 7331 | 661 → 1816 |
  | `1 ** 1 ** ...`, compile | 524 → 7325 | 660 → 1815 |
  | `switch (x) { case 1:`, parse | 335 → 657 | 454 → 692 |
  | `switch (x) { case 1:`, compile | 335 → 562 | 454 → 691 |

  The chains now have the limits of `1 + 1 + ...` (a parse of 7341 links in a debug build and 1817 links in a
  release build). The other forms of the table above and the forms `a = function () {`, `a = (`, `1 ** (`, and
  `a += function () {` need the same stack as before, or less. The parser is still the limit of a nested
  function or class: with the parse outside of the budget, 386 levels of function expressions compile on the
  thread of 2 MB of a debug test (129 before), and 233 levels of methods of classes (106). The parser gives the same syntax trees and the compiler the same bytecode as before for each file of
  Test262 (`test` and `harness`) and each script of the bindings, as a script, as strict code, and as a module.
  The loops of the chains also give the same syntax trees, errors, and bytecode for 18000 generated chains of
  assignments, `**`, and the other operators.
- The test runner, the agents of `$262.agent`, and the tests of the count limits run on threads with large
  stacks, and they state the size. Thus the count limits are the limits there, and the results of Test262 do
  not depend on the guard.
- Tests: `tests/stack.rs` (threads with 256 KB; 2 MB in a debug build), `tests/parser_depth.rs` (the count limits).

Not protected by an address check, with the reason:

- The derived `Clone`, `PartialEq`, `Debug`, and `Drop` of the syntax tree. The limits of the parser bound them.
- A property name, a shape, and a rope string are not recursive structures: their walks are loops.

## 5b. A run that suspends and continues

The code is `slice.rs`. The tests are `tests/slice.rs`, and the test runner has `--slice <N>`.

**Why.** A worker of a page runs on the thread of the page. A long task of a worker must give the thread back
to the page after some steps, and it must continue later. The engine has no thread and no second stack. But a
call from JavaScript to JavaScript pushes a `Frame` and stays in one loop of the interpreter, so all the state
of a run is in `vm.frames`, `vm.stack`, and `vm.handlers`. Thus the outermost run can return to the host in the
middle of its work and start again from the same data.

**The interface.** The host opts in. Without a slice budget, nothing changes.

| Function | What it does |
|---|---|
| `Vm::set_slice_budget(steps)` | The steps of one slice. 0 (the default): no run suspends. |
| `Vm::call_sliced(f, this, args)` | Calls a function. Returns `RunState::Done(value)` or `RunState::Suspended`. |
| `Vm::run_program_sliced(proto)`, `Engine::eval_script_sliced(source)` | The same for a script. `Vm::compile_script_at` compiles a script of the host for `run_program_sliced`. |
| `Vm::run_jobs_sliced()` | Runs the promise jobs. `Done` says that the queue is empty. |
| `Vm::resume()` | Continues the suspended run for one more slice. |
| `Vm::cancel_suspended()` | Drops the suspended run: its frames go away. The jobs go away too if the run was `run_jobs_sliced`. |
| `Vm::is_suspended()` | True while the VM keeps a suspended run. |

`Engine` has the same functions with `EngineError` as the error.

**When a run suspends.** The interpreter looks at the step count at its safepoints: a backward jump, `Call`, and
`New`. At a safepoint with more steps than the slice permits, the run suspends if both conditions are true:

1. The run is the outermost run: its entry frame is the frame that `call_sliced`, `run_program_sliced`,
   `run_jobs_sliced`, or `resume` pushed.
2. No native function is active (`native_depth` is 0).

If one condition is false, the run goes on and looks again after 1024 steps. Only the step limit
(`Vm::set_step_limit`) ends such a part. The step limit counts the steps of all slices of one run.

| The code at the safepoint | Suspends |
|---|---|
| A loop or a call in the function, and in each function that it calls from JavaScript, at each depth | Yes |
| `try`, `catch`, `finally` (also with a pending error or a pending `return`) | Yes |
| The body of a generator that the run continues with `next()` | No: `next` is a native function |
| An async function before its first `await` | Yes: it runs in the frame of its caller |
| An async function after an `await`, in `run_jobs_sliced` | Yes |
| The handler of a promise reaction that is a closure of the current realm, in `run_jobs_sliced` | Yes |
| Between two promise jobs, in `run_jobs_sliced` | Yes |
| A callback of a native function (`map`, `sort`, `replace`, the reviver of `JSON.parse`) | No |
| A getter, a setter, a trap of a proxy, `toString` and `valueOf` of a conversion, an iterator of `for-of` | No |
| The code of a direct or an indirect `eval` | No |
| The evaluation of a module, and the body of an async generator | No |
| A function that is not a closure of the current realm (a bound function, a function of another realm, a proxy) as the argument of `call_sliced` | No: `call_sliced` runs it as `Vm::call` does |

**Async functions.** An async function did run in a native function (`async_start`), so it could not suspend.
Now `GenStart` of an async function that is not a generator makes the generator object and the result promise,
and the body runs on in the same frame. The handler entry `ASYNC_END` on the handler stack marks the frame. An
`await` (`Yield` in such a frame) saves the frame in the generator object, adds a reaction whose handler is the
generator object (`promise::await_then`), and gives the result promise to the caller. A `return` resolves the
promise (`gen_frame_return`), and an error that reaches `ASYNC_END` rejects it. The job of the reaction continues
the function (`Vm::async_resume`); in `run_jobs_sliced` its frame is the entry frame of the run. The order of
the jobs and the number of ticks did not change: Test262 has the same results.

**While a run is suspended.** The VM refuses each other run: `call`, `run_program`, `run_jobs`, and each sliced
start return the error `EngineError::Suspended`, which no script can catch. The microtasks of the suspended task
thus run only after it. The host can read and write properties, make values, and collect garbage. The frames,
the registers, and the handlers of the suspended run are roots, as they are in a run; `GLORIA_GC_STRESS=1` with
a collection between the slices is a test. The stack guard measures the Rust stack, and a suspended run has no
Rust stack, so the guard does not change. An error after `resume` has the same `stack` as without slices: the
frames are the same.

**The cost.** The step check compares the count with one number (`step_stop`: the smaller of the step limit and
the end of the slice), as it did with the step limit. The benchmarks are in docs/performance.md.

**Test262.** `cargo run --release -p test262 -- --slice N` runs each script with `eval_script_sliced` and
`run_jobs_sliced`, with `resume` in a loop. With slices of 1000, 37, and 1 steps, the results are the same as
without slices (pass to fail: 0; fail to pass: 0; measured on 2026-12-12). The option does not go with `--save`.

## 5c. WebAssembly

The code is `crates/gloria-js/src/wasm/` and `builtins/webassembly.rs`. It is code of this repository, with no crate and
no `unsafe`. The tests are `tests/wasm.rs` and `tests/wasm_spec.rs`. The second file runs the tests of the specification
(`scripts/get-wasm-tests.sh`). The web parts are in `docs/browser-design.md`, section 9, "WebAssembly".

| File | Content |
|---|---|
| `reader.rs` | Reads the binary format: LEB128 numbers, vectors, names |
| `module.rs` | `Module`: the sections of a module, decoded and validated |
| `types.rs` | The types and the limits |
| `compile.rs` | The validator and the compiler of a function body |
| `code.rs` | The internal code |
| `interp.rs`, `simd.rs` | The interpreter |
| `mod.rs` | The objects: instance, memory, table, global, tag, exception, and the stack |

**What is done.** WebAssembly 2.0 with vectors (128 bits), tail calls, extended constant expressions, exceptions with
`try_table` and `exnref`, more than one memory, and relaxed vectors. The JavaScript API has `Tag`, `Exception`, and `JSTag`.

**What is not done.** Memories with 64-bit addresses, the types of the garbage collection proposal with typed references, threads
and shared memories, the old form of exceptions (`try`, `catch`), the string built-ins, the promise integration, type
reflection, and modules in `import` statements. A module that uses one of them gives `WebAssembly.CompileError` with the
name of the proposal, and `WebAssembly.validate` gives false. This is the one exception to the rule that a missing feature is
`Unsupported`: pages find the features of WebAssembly with `validate`. A shared memory gives a `TypeError`.

### The two rules for the interpreter

1. The bytes of a linear memory are the bytes of the `ArrayBuffer` of `Memory.buffer`. There is no copy. The flag
   `BufferData::wasm` forbids each other way to detach the buffer.
2. A reference in a register, a local, a table, a global, or an exception is a `Value` that the collector sees.

`interp::call` is the one entry to the interpreter. Another back end can replace `interp.rs` if it keeps the two rules.

### The internal code

A module decodes and validates completely before a script gets it. A function compiles at its first call: `compile.rs` is one
pass that runs two times, first as the validator without code, then as the compiler. The code of a function is a list of
instructions with 16 bytes and with registers (`Ins`). A `local.get` and a constant make no instruction: they become an operand
of the instruction that reads them. A comparison before a branch becomes one instruction with the branch.

The registers of all calls are in one stack of slots with 64 bits (`Stack`), so a call inside WebAssembly uses no native
stack. The loop `run` owns the state of one instance and the bytes of memory 0 while it runs. It gives them back (`Step`) for
each thing that needs the engine: a call of a script, the growth of a memory, a call of another instance, the compilation of a
function, and the look at the limits after 2^18 steps.

The interpreter does not trust the validator for memory safety. Each access has a check of its index, and code that is wrong gives
the trap "internal error".

### Scripts, errors, and collections

- A trap is a `WebAssembly.RuntimeError`, and a stack that is full is a `RangeError`. The error object has the mark `MARK_TRAP`: no
  `catch_all` of a module catches it, also after it went through a function of a script. Chrome does the same. A script can catch it.
- An exception of a script goes through the handlers of a module with `JSTag`.
- The collector can run at each call of a script and at each look at the limits. The roots are the slots below the newest frame. A
  number in a slot can look like a reference: then an object lives longer, and nothing else occurs.
- `error.stack` has no line for a function of WebAssembly.
- An exported function has one object for each function, also after it went through a table (`Instance::funcs`).
- `WebAssembly` is a later value (section 3, "Later functions"): a realm that does not use it has only its name. The object is
  guarded (section 2c).

### The limits

The limits of the JavaScript Interface specification are in `types.rs`. These are the others:

| Thing | Limit | Above the limit |
|---|---|---|
| A memory | 1 GiB, the largest `ArrayBuffer` | `RangeError`, or -1 for `memory.grow` |
| The slots of all calls | 2^17, and 50 000 frames | `RangeError` |
| The work of the validator for block types with many results | 16 units for each byte of the body, and 2^28 for a module | `CompileError` |
| The registers of a function | 65 000 | `CompileError` |

- The code, the tables, the memories, and the stack count for the heap limit and for the guest part (section 2b). A module
  counts for each object that has it, also if the objects share the code.
- The code of a function can have 16 bytes for each byte of its body. Before a function compiles, the heap must have room
  for 17 bytes for each byte of the body (`CODE_PER_BYTE` in `interp.rs`), or the run ends with `OutOfMemory`.
- The steps of the interpreter, the bytes of a module, and the bytes of `memory.copy` and `memory.fill` count as steps.
- A run does not suspend in a call of WebAssembly (section 5b), because an exported function is a native function. The step
  limit of the task ends an endless loop.

### The interface for the host

| Function | What it does |
|---|---|
| `Vm::set_wasm_compile_hook` | Permits or forbids the compilation in the current realm |
| `Vm::set_wasm_source_hook` | Reads the bytes for `compileStreaming` and `instantiateStreaming`. Without it, the two functions are not there |
| `Vm::wasm_module`, `Vm::new_wasm_module` | Share a module between realms and engines (`WasmModule`) |
| `Vm::compile_wasm_module` | Makes a module object from bytes, for a message |
| `Vm::is_wasm_object` | True for an object that cannot go to another realm: an instance, a memory, and the others |

### The tests of the specification

The numbers are from `cargo test --release -p gloria-js --test wasm_spec -- --nocapture`, 2026-12-17, with the revision of the
script. The test has the number of known failures for each directory, and it fails if there are more.

| Directory | Pass | Tests |
|---|---:|---:|
| `wasm/core/js` | 33780 | 34326 |
| `bulk-memory` | 7480 | 7483 |
| `exceptions` | 116 | 137 |
| `gc` | 98 | 839 |
| `memory64` | 6716 | 8778 |
| `multi-memory` | 976 | 976 |
| `relaxed-simd` | 150 | 150 |
| `simd` | 50189 | 50189 |

| Directory | Pass | Tests |
|---|---:|---:|
| `wasm/jsapi` | 77 | 78 |
| `constructor` | 347 | 347 |
| `custom-descriptors` | 0 | 2 |
| `esm-integration` | 0 | 39 |
| `exception` | 19 | 22 |
| `function` | 0 | 16 |
| `gc` | 0 | 3 |
| `global` | 132 | 145 |
| `instance` | 142 | 142 |
| `js-string` | 7 | 43 |
| `jspi` | 1 | 21 |
| `memory` | 56 | 72 |
| `module` | 46 | 49 |
| `table` | 88 | 95 |
| `tag` | 11 | 14 |

The core tests that fail use the garbage collection proposal, typed references, or 64-bit addresses. One more test
(`table.wast:9`) needs a table above the limit, and Chrome has the same limit. The tests of the API that fail are for the proposals in the list above.

## 6. How the baseline JIT will connect to Cranelift

Not now. This section says what the design keeps ready for it.

- **Unit**: one function. A function is compiled after it runs a sufficient number of times. The counter is on the function.
- **Method**: each bytecode instruction becomes Cranelift IR.
  - Each register is a cell in the register stack. The machine code reads and writes it with "frame start plus offset". Thus the GC needs no stack maps: all values are in a location that the GC scans already.
  - Each jump target is a Cranelift block.
  - Simple instructions become code directly: integer add and subtract (check the two tags first; overflow uses the slow path), compare, jump, register read and write.
  - Instructions with an inline cache: the code compares the shape and reads the slot. On a miss it calls a runtime function.
  - Other instructions: the code calls an `extern "C"` function in the runtime. This function is the implementation of the instruction in the interpreter. Thus the implementation of each instruction must be a function that can be called alone.
- **Entry and exit**: machine code and the interpreter use the same frames and the same register stack. Thus the switch occurs at function entry. A switch in the middle of a function is not necessary. Deoptimization is not necessary.
- **Exceptions**: a runtime function returns a "thrown" flag. The machine code checks it. Then it jumps to the handler of this function or returns to the caller. DWARF unwinding is not used.
- **GC**: a collection occurs only during a call into the runtime. At that time all values are in the register stack. Objects do not move. Machine code holds indexes, not object addresses.
- **Safety**: machine code is in write-xor-execute memory. After the code is written, the memory becomes read-only and executable. The host isolates the browser process.
- **armv7**: Cranelift does not support it. Only the interpreter runs. Thus the speed of the interpreter stays important.

## 6a. Intl (ECMA-402)

- The code is in `builtins/intl/`. Each service is one file. `mod.rs` has the operations that all services use:
  the canonical locale list, the locale negotiation (`resolve_locale`), and the option readers.
- **The engine has no locale data.** The host gives the data through the trait `LocaleData`
  (`builtins/intl/data.rs`, `Engine::set_locale_data`). The records are plain structs. A method returns `None`
  for "no data". Then the service uses its root data (`NumberData::root()`, for example): the language-neutral
  minimum, with English words where a word is necessary. The engine never uses the data of a different locale.
- Without a host, the only available locale is `en`, with the root data.
- Tables in the engine. They are not locale data:
  - the alias table for the canonical form of a language tag (`alias_tables.rs`, from CLDR);
  - the digits of the numbering systems (`numberformat/digits.rs`, the table of ECMA-402);
  - the segmentation properties of UAX 29 (`segment_tables.rs`, from the Unicode Character Database);
  - the special case mappings of `tr`, `az`, and `lt` (`casing.rs`).
- Some strings of the interface are patterns in a published syntax: LDML number patterns, and the conditions of
  LDML plural rules. The engine has the parsers. Other patterns use `{0}` and `{1}`.
- The crate `gloria-locale-data` implements `LocaleData` from generated tables. The test runner and the `gloria`
  binary use it. The engine does not depend on it. `scripts/get-cldr.sh` fetches the pinned CLDR release.
  `scripts/gen-locale-data.py` generates the tables. The list of locales is in `scripts/locale_data/common.py`.
  A table has the data of a locale only where it is different from the data of its parent locale.
  The options `--locales en,zh --out DIR` write the tables for a list of locales into DIR, for a host that needs
  a small data crate. The tables of all locales are 7.2 MB of source text. The tables of `en` and `zh` are 0.9 MB.
- The collation (`Intl.Collator`, `localeCompare`) is the Unicode Collation Algorithm (UTS 10) with the CLDR root
  collation and the tailorings of UTS 35, part 5 (`builtins/intl/collator/order.rs`). The data is not in CLDR JSON:
  `scripts/get-cldr.sh` fetches the files of unicode-org/cldr at `release-48-2`, the last release with the data of
  Unicode 17.0.0. `scripts/locale_data/collation_rules.py` compiles the rules into tables
  (`CollationRoot`, `CollationTable` in `data.rs`): the engine has no parser for rules.
  - The root is in `gloria-locale-data`, not in the engine. It is 72 KB of tables. A device that does not show text of
    many languages can use the engine without it, and a host without collation data has the order of
    `collator/simple.rs` (code points of the base letters, then accents, then case) and no tables.
  - The engine reads the tables in their place. An order (`Order`) has a table of 480 Latin and Cyrillic letters for
    the fast path (8 KB). The objects with the same settings share it; `IntlState` keeps the last 8, and the heap
    counts its bytes for each object.
  - A comparison makes no sort key. A cursor gives the elements of a text one after the other, so the memory does
    not grow with the length of the text. The work counts as steps (`Vm::tick`).
  - The small tables (`en`, `zh`) have the root, `zh` with Pinyin, and `eor`. They have no `stroke`, `zhuyin`, and
    `emoji` (`scripts/gen-locale-data.py`, `--collations`).
  - `digits-after` of `cs` is not there: Chrome does not have it, and Test262 permits it for no locale.
  - The tests: the conformance files of CLDR (`crates/gloria-locale-data/tests/collation_conformance.rs`, 206297 and
    227808 lines), and 302 sorts of lists in 70 locales with the result of Chrome
    (`tests/collation/cases.js`, `cases.txt`, written by `chrome.py`).
- Limits:
  - The `best fit` matcher is the `lookup` matcher.
  - `Intl.Collator`: the differences from ICU are at the top of `collator.rs`. `resolvedOptions().collation` is
    `default` for the default type of a locale; Chrome gives `pinyin` for `zh` and `stroke` for `zh-Hant`.
  - `Intl.Segmenter` uses the default rules of UAX 29. It has no dictionary for Chinese, Japanese, and Thai.
  - `Intl.DateTimeFormat` selects a pattern with the skeleton matching of UTS 35 (`datetimeformat/pattern.rs`).
    The `basic` format matcher is the `best fit` matcher. The calendars and the time zones are those of Temporal.
    A time zone without a name in the locale shows its UTC offset. The time zone data has no value for daylight
    saving time: the engine uses a rule (`datetimeformat/fields.rs`). The other limits are at the top of
    `datetimeformat.rs`.
- `Date.prototype.toLocaleString` and the `toLocaleString` methods of Temporal use `Intl.DateTimeFormat`.
- The date and time data of the host is `DateTimeData` (names, patterns, interval patterns) for one locale and
  one calendar, `TimeZoneFormats`, and `time_zone_name`. Without them the engine uses `datetimeformat/root.rs`.
- The test runner runs the Intl tests with `--intl-only`. The summary is `docs/test262-intl-summary.md`.

## 7. Not done

- Interned property names are not collected. The heap limit counts these bytes (section 2b): a script that makes
  property names without end comes to the limit, and its memory stays until the heap goes away. Each eighth shape
  of a chain has a lookup table of all its properties, so an object that gets its properties one at a time
  leaves tables whose total size grows with the square of the number of properties (up to 64 properties).
- Temporal: the Chinese and Dangi calendars outside of the years of their tables.
- An agent is a second engine on its own thread. Each engine has its own heap. Two engines share only the bytes of a
  SharedArrayBuffer. The bytes and the waiter list of the buffer are behind a mutex (`builtins/shared.rs`).
  `Atomics.wait` puts the thread to sleep. `Engine::run_jobs` settles the promises of `Atomics.waitAsync`, and
  `Engine::wait_for_event` sleeps until there is one to settle. Only the test host can start an agent (`builtins/agent.rs`).
- `Function.prototype.toString` shows `U+FFFD` for a lone surrogate in the source text of `eval` code.
- A function in a default value that runs before a later parameter has its value reads `undefined` (`(a = (() => b)(), b) => a`).
  The standard throws a ReferenceError. The compiler finds only the reads that are directly in the default value.

### Differences from this design on 2026-12-10

- Inline caches are implemented for `GetNamed`, `SetNamed`, `GetGlobal`, and `SetGlobal` (`ic.rs`). An accessor property, `in`, and `instanceof` have no cache.
- A native function without a safepoint in its loop keeps the garbage of its callbacks until it returns
  (see "Collections while a native function runs" in section 2). `sort`, the typed array methods, `Map.prototype.forEach`,
  and `String.prototype.replace` with a function are examples.
- Generators: on a yield, the engine copies the registers and the handlers of the frame into the generator object. On a resume, it copies them back to the stack. There is no second stack.
- The host object interface is in section 2a. The browser uses it (`crates/gloria/src/dom.rs`, `js/named.rs`, `js/collections.rs`). `tests/host.rs` is a small example.

## 8. Choices with two good answers (confirmed)

The owner confirmed the selected answers on 2026-12-10. The other answer stays here as a record of the reasons.

1. **Value: NaN-boxing (selected) or a Rust `enum` (16 bytes).**
   NaN-boxing uses half the memory and is good for the JIT. But the code contains manual bit operations.
   An `enum` is simple and safe. But the registers are two times larger, and the JIT must handle two words.
2. **References in the heap: indexes (selected) or raw pointers.**
   Indexes let the engine use no `unsafe`. They are the same on 32-bit and 64-bit machines. The cost is one "base plus index" and one bounds check for each object access.
   Pointers are a little faster. But the GC and the built-ins then contain much `unsafe`, and an error is a memory error. A browser runs web pages that are not trusted. This risk is too large.
3. **Bytecode: register-based (selected) or stack-based.** See section 4 for the reasons. A compiler for stack-based bytecode is simpler, and QuickJS is fast with it.
