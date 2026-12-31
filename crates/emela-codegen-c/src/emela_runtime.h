/* The Emela C runtime (target native, `[target.native]`).
 *
 * The generated `main.c` includes only this header, so that the prototypes it writes for host
 * functions (`@external(c, ...)`, `[ext.boundary]`) do not clash with the C library headers.
 *
 * Values:
 *
 * - Int and Bool are `int32_t`, Int64 is `int64_t`, Float is `double`, and the tag of an enum
 *   whose constructors take no arguments is an `int32_t`.
 * - Everything else is a reference (`em_ref`) to a heap object, or NULL for the empty list.
 *
 * Every heap object starts with a 16-byte header:
 *
 *     offset 0: uint32_t rc     reference count; 0 marks static data, which is never counted
 *     offset 4: uint32_t aux    on a defect: bit 0 marks a const's self-reference defect, and
 *                               the bits above it number the location of a failed assert
 *                               (`em_raise_at`); 0 otherwise
 *     offset 8: em_desc *desc   what the object is: its kind, constructor tag, slot count and
 *                               which slots hold references
 *
 * followed by 8-byte slots (`em_word`). Static data is marked by a count of 0 (as in Roc), so
 * string literals, constructors without fields and closures without captures cost neither an
 * allocation nor counting, and `em_dup` / `em_drop` need no other test. While an object is being
 * freed, or is free in a size-class bin (fixed-size objects of at most 256 bytes; see
 * `em_alloc`), its first 8 bytes hold the link of the free list or bin, so freeing never recurses
 * (long lists and deep enums).
 *
 * Strings are UTF-8 with their length in slot 0 and the bytes (with a terminating NUL that is
 * not part of the string) from slot 1. Lists are cons cells (slot 0 the head, slot 1 the tail).
 * Arrays have their length in slot 0 and an element per slot from slot 1; an element of an array
 * of records or tuples held by value takes `value_size` bytes of the slots instead of one. Records
 * and tuples themselves are held by value by the program, and boxed (a heap object whose slots are
 * the bytes of the value) only where a reference is needed.
 * Closures are `{function pointer, captures...}`. Handlers are `{0, operations...}`.
 *
 * Single-threaded (only the completions of `emela.h` may come from other threads, through a locked
 * inbox): no atomics. Defects and failures are passed back through the pending slots
 * `em_defect` and `em_failure`, which callers test after each call that may set them. They hold a
 * value only while a call returns (never at a suspension point), so one pair serves all code.
 * An interruption is pending as a defect of its own kind (`[task.interrupt]`). */
#ifndef EMELA_RUNTIME_H
#define EMELA_RUNTIME_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <math.h>

#include "emela.h"

typedef struct em_obj em_obj;
typedef em_obj *em_ref;
typedef void (*em_fnptr)(void);

typedef union em_word {
  int32_t i;
  int64_t l;
  double f;
  em_ref p;
  void *h;
  em_fnptr fn;
} em_word;

enum {
  /* Fixed slots; `refs` says which hold references. Enums, tuples, records, cons cells,
   * closures, handlers, cells and boxes. */
  EM_KIND_FIELDS = 0,
  /* Slot 0 the byte length, then the UTF-8 bytes and a NUL. */
  EM_KIND_STRING = 1,
  /* An evidence table (`[target.impl-hint]`): slot 0 the binding count n, then n pairs of an effect
   * index and a handler. */
  EM_KIND_EVIDENCE = 2,
  /* A host value of an `@external type` (`[ext.host-type]`) in slot 0. Never freed by Emela. Boxed
   * because the Heap IR dups and drops it as a reference: a raw host pointer would get its first
   * bytes written as a count. */
  EM_KIND_HOST = 3,
  /* An object of the runtime (a `HostCall`): `fin` releases what it
   * holds before it is freed. */
  EM_KIND_RUNTIME = 4,
  /* An Array (`[api.std.array]`): slot 0 the length n, then the n elements. `refs[0]` is 1 if
   * the elements are references. */
  EM_KIND_ARRAY = 5,
};

typedef struct em_desc {
  uint32_t kind;
  uint32_t nfields;
  /* The constructor index of an enum value. */
  uint32_t tag;
  /* The enum index of an error value (`is_error`); -1 otherwise. */
  int32_t enum_id;
  /* The constructor or handler name. */
  const char *name;
  /* For an error value: shows it (consumes the argument). Used for `error: ...` at exit. */
  em_ref (*show)(em_ref);
  /* Per slot, 1 if it holds a reference. */
  const uint8_t *refs;
  /* For a record or tuple that the emitter holds by value (`em_a3` in `main.c`): the size in
   * bytes of one value, a multiple of 8. It is the size of the box of the value and the size of
   * one element of an array of it; 0 where the object is not such a value. */
  uint32_t value_size;
  /* For EM_KIND_RUNTIME: releases what the object holds. */
  void (*fin)(em_ref);
} em_desc;

typedef struct em_hdr {
  union {
    struct {
      uint32_t rc;
      uint32_t aux;
    } h;
    em_obj *next;
  } u;
  const em_desc *desc;
} em_hdr;

struct em_obj {
  em_hdr hdr;
  em_word slots[];
};

/* Slot `n` of the object `o` in the generated code: the member `m` of `em_word` in it, and the
 * store of a whole word (the last argument, whose braces may hold commas).
 *
 * A sanitizer tests an access where the access is written, and a program has thousands of them:
 * most of the time of a build with ASan and UBSan went to compiling those tests. With
 * `EM_SLOT_CALLS` (the tests of the compiler) the accesses are in functions, so each test is
 * compiled once and still made at every access. A report then names the function, not the line of
 * the access. */
#ifdef EM_SLOT_CALLS
static inline int32_t em_slot_i(em_ref o, size_t n) { return o->slots[n].i; }
static inline int64_t em_slot_l(em_ref o, size_t n) { return o->slots[n].l; }
static inline double em_slot_f(em_ref o, size_t n) { return o->slots[n].f; }
static inline em_ref em_slot_p(em_ref o, size_t n) { return o->slots[n].p; }
static inline void em_set_slot(em_ref o, size_t n, em_word w) { o->slots[n] = w; }
#define EM_SLOT(o, n, m) em_slot_##m((o), (n))
#define EM_SET_SLOT(o, n, ...) em_set_slot((o), (n), __VA_ARGS__)
#else
#define EM_SLOT(o, n, m) ((o)->slots[n].m)
#define EM_SET_SLOT(o, n, ...) ((o)->slots[n] = __VA_ARGS__)
#endif

/* The static header of a constant object (string literals, constructors without fields,
 * closures without captures). The emitter declares each static object as a struct of its own
 * shape and the runtime reads it as an `em_obj`, which is why the C is compiled with
 * -fno-strict-aliasing (`[target.native.cc]`). */
#define EM_STATIC_HDR(desc) {{{0, 0}}, (desc)}

#if defined(__GNUC__) || defined(__clang__)
#define EM_LIKELY(x) __builtin_expect(!!(x), 1)
#define EM_UNLIKELY(x) __builtin_expect(!!(x), 0)
#define EM_COLD __attribute__((cold))
#else
#define EM_LIKELY(x) (x)
#define EM_UNLIKELY(x) (x)
#define EM_COLD
#endif

/* ---- Reference counting ---- */

void em_free(em_ref o);
/* Frees the block of a value whose payload holds no reference and has no finalizer (drop
 * specialisation, C3/PR-027): the same block release as `em_free`, without the descriptor switch
 * or the worklist. The caller checked that the count reached zero. */
void em_free_block(em_ref o);

#if defined(__SANITIZE_ADDRESS__)
#define EM_ASAN 1
#elif defined(__has_feature)
#if __has_feature(address_sanitizer)
#define EM_ASAN 1
#endif
#endif

/* The largest slot count that has a bin (`em_bins` in the runtime). */
#define EM_BIN_MAX 30
/* The largest slot count for which short strings use the slab/bin pool (4 slots = up to 23 bytes,
 * sharing bins with 2..4-field records). Longer variable-length strings use `malloc`/`free` so
 * distinct string lengths do not pin separate per-size-class slabs until process exit. */
#define EM_STR_BIN_MAX 4

extern em_ref em_bins[EM_BIN_MAX + 1];
#if !defined(EM_ASAN)
extern char *em_slab_cur[EM_BIN_MAX + 1];
extern char *em_slab_end[EM_BIN_MAX + 1];
#endif
extern int64_t em_live;

/* The bytes of an object with `nslots` slots. `slots` need not start right after the header: on ABIs
 * where `em_word` is 8-aligned but pointers are 4 bytes, it is padded past `sizeof(em_hdr)`. */
static inline size_t em_obj_bytes(size_t nslots) {
  return offsetof(em_obj, slots) + nslots * sizeof(em_word);
}

/* Number of 8-byte slots a string/bytes of byte length `len` takes (1 length word + rounded bytes
 * including terminating NUL). */
static inline size_t em_str_slots(size_t len) {
  return 1 + (len + 1 + sizeof(em_word) - 1) / sizeof(em_word);
}

static inline void em_dup(em_ref o) {
  if (o != NULL && o->hdr.u.h.rc != 0) o->hdr.u.h.rc++;
}

static inline void em_drop(em_ref o) {
  if (o != NULL && o->hdr.u.h.rc != 0 && EM_UNLIKELY(--o->hdr.u.h.rc == 0)) em_free(o);
}

/* `em_drop` for a value whose type proves that its block holds no reference and has no
 * finalizer. Static data (`rc == 0`) is still never touched. */
static inline void em_drop_block(em_ref o) {
  if (o != NULL && o->hdr.u.h.rc != 0 && EM_UNLIKELY(--o->hdr.u.h.rc == 0)) {
#if !defined(EM_ASAN)
    const em_desc *d = o->hdr.desc;
    if (d->kind == EM_KIND_FIELDS && d->nfields <= EM_BIN_MAX) {
      o->hdr.u.next = em_bins[d->nfields];
      em_bins[d->nfields] = o;
      em_live--;
      return;
    }
    if (d->kind == EM_KIND_STRING) {
      size_t slots = em_str_slots((size_t)o->slots[0].l);
      if (slots <= EM_STR_BIN_MAX) {
        o->hdr.u.next = em_bins[slots];
        em_bins[slots] = o;
        em_live--;
        return;
      }
    }
#endif
    em_free_block(o);
  }
}

EM_COLD em_ref em_alloc_slow(const em_desc *desc, size_t nslots);

/* A new object with the count 1. The common case, an object with fields whose bin has a block, is
 * inline: the descriptor and the size are constants where the emitted code allocates. */
static inline em_ref em_alloc(const em_desc *desc, size_t nslots) {
#if !defined(EM_ASAN) && !defined(EMELA_ALLOC_STATS)
  if ((nslots <= EM_BIN_MAX && desc->kind == EM_KIND_FIELDS && desc->nfields == nslots) ||
      (nslots <= EM_STR_BIN_MAX && desc->kind == EM_KIND_STRING)) {
    em_ref o = em_bins[nslots];
    if (EM_LIKELY(o != NULL)) {
      em_bins[nslots] = o->hdr.u.next;
      o->hdr.u.h.rc = 1;
      o->hdr.u.h.aux = 0;
      o->hdr.desc = desc;
      em_live++;
      return o;
    }
    char *cur = em_slab_cur[nslots];
    if (EM_LIKELY(cur != em_slab_end[nslots])) {
      em_slab_cur[nslots] = cur + em_obj_bytes(nslots);
      o = (em_ref)cur;
      o->hdr.u.h.rc = 1;
      o->hdr.u.h.aux = 0;
      o->hdr.desc = desc;
      em_live++;
      return o;
    }
  }
#endif
  return em_alloc_slow(desc, nslots);
}

/* ---- Taking a value apart ----
 *
 * What the emitted code makes of a `drop` whose value is moved out of its cell (the LIR pass
 * `opt::reuse`). A cell is an object with fields (EM_KIND_FIELDS) that the program made, so its
 * slot count is that of its descriptor. */

/* Whether `o` (not NULL) is held once. Static data (0) is not. */
static inline bool em_unique(em_ref o) { return o->hdr.u.h.rc == 1; }

/* Gives up a reference that is not the last one. */
static inline void em_drop_shared(em_ref o) {
  if (o->hdr.u.h.rc != 0) o->hdr.u.h.rc--;
}

/* Gives back a cell of `nslots` slots whose references have been moved or released. */
static inline void em_cell_free(em_ref o, size_t nslots) {
#if !defined(EM_ASAN)
  if (nslots <= EM_BIN_MAX) {
    o->hdr.u.next = em_bins[nslots];
    em_bins[nslots] = o;
    em_live--;
    return;
  }
#endif
  (void)nslots;
  em_free_block(o);
}

/* All of it for a cell with many references of which one is moved: the reference to `o` becomes a
 * reference to what `slot` holds. `em_free` finds the slot empty and releases the others. */
static inline void em_unpack(em_ref o, uint32_t slot) {
  if (em_unique(o)) {
    o->slots[slot].p = NULL;
    em_free(o);
  } else {
    em_dup(o->slots[slot].p);
    em_drop_shared(o);
  }
}

/* Gives back a cell that nothing was written into, if there is one (NULL otherwise). */
static inline void em_cell_drop(em_ref cell, size_t nslots) {
  if (cell != NULL) em_cell_free(cell, nslots);
}

/* The cell as a new object of `desc`, or a new one if `cell` is NULL. The count of a cell is 1. */
static inline em_ref em_alloc_in(em_ref cell, const em_desc *desc, size_t nslots) {
  if (cell == NULL) return em_alloc(desc, nslots);
  cell->hdr.u.h.aux = 0;
  cell->hdr.desc = desc;
  return cell;
}

/* ---- Pending defect and failure ---- */

/* The pending defect (a String), or NULL. */
extern em_ref em_defect;
/* The pending failure (an error value), or NULL. */
extern em_ref em_failure;

/* RuntimeOp::Defect: makes the message (borrowed) the pending defect. */
EM_COLD void em_raise(em_ref msg);
EM_COLD void em_raise_cstr(const char *msg);
/* RuntimeOp::DefectAt: em_raise for a failed assert, whose defect carries the location `at` (a
 * static String) outside its message (`[test.assert]`). */
EM_COLD void em_raise_at(em_ref msg, em_ref at);
/* RuntimeOp::DefectTake and DefectResume. */
em_ref em_defect_take(void);
void em_defect_resume(em_ref d);

EM_COLD _Noreturn void em_unreachable(void);

/* ---- Constants (`[data.const]`) ---- */

typedef struct em_const {
  /* 0 not evaluated, 1 being evaluated, 2 has the value, 3 has the defect. */
  int state;
  em_word value;
  bool ref;
  em_ref defect;
  const char *name;
} em_const;

/* The part of `em_const_enter` that is not inline: every state, including 2. */
bool em_const_enter_slow(em_const *c, em_word *out);
/* Returns true if the caller must evaluate the const (state was 0, now 1). Otherwise the value
 * (dup'ed) or the defect is ready: `*out` has the value, or a defect is pending. The generated
 * accessor calls this at every reference to the const, so the common case (state 2, the value is
 * ready) is inline and makes no call into the runtime. */
static inline bool em_const_enter(em_const *c, em_word *out) {
  if (c->state == 2) {
    *out = c->value;
    if (c->ref) em_dup(c->value.p);
    return false;
  }
  return em_const_enter_slow(c, out);
}
/* After the evaluation: remembers the value, or the pending defect (annotated with the name). */
void em_const_leave(em_const *c, em_word value);
void em_const_release(em_const *c);

/* ---- Objects ---- */

static inline uint32_t em_tag(em_ref o) { return o->hdr.desc->tag; }

static inline int32_t em_is_error(em_ref o, int32_t enum_id) {
  return o->hdr.desc->enum_id == enum_id;
}

static inline em_fnptr em_closure_fn(em_ref c) { return c->slots[0].fn; }

extern const em_desc em_desc_string;
extern const em_desc em_desc_cons_val;
extern const em_desc em_desc_cons_ref;
extern const em_desc em_desc_box_val;
extern const em_desc em_desc_box_ref;
extern const em_desc em_desc_cell_val;
extern const em_desc em_desc_cell_ref;

static inline em_ref em_cons_in(em_ref cell, em_word head, bool ref, em_ref tail) {
  em_ref c = em_alloc_in(cell, ref ? &em_desc_cons_ref : &em_desc_cons_val, 2);
  c->slots[0] = head;
  c->slots[1].p = tail;
  return c;
}

static inline em_ref em_cons(em_word head, bool ref, em_ref tail) {
  return em_cons_in(NULL, head, ref, tail);
}

/* Evidence tables. `em_ev_new` consumes `base` (or NULL) and leaves `n` bindings to set. */
em_ref em_ev_new(em_ref base, int64_t n);
/* Sets binding `i` of the `n` that `em_ev_new` left (consumes `h`). */
static inline void em_ev_set(em_ref ev, int64_t n, int64_t i, int32_t effect, em_ref h) {
  int64_t k = ev->slots[0].l - n + i;
  ev->slots[1 + 2 * k].i = effect;
  ev->slots[2 + 2 * k].p = h;
}
em_ref em_ev_lookup(em_ref ev, int32_t effect);

/* Boxes for `Any` and for host values. `em_box` owns no reference in its slot; `em_box_ref` owns
 * the reference in slot 0, as an `Any` box of a value held by value does. */
em_ref em_box(em_word w);
em_ref em_box_ref(em_word w);
em_ref em_host_box(void *h);
static inline void *em_host_get(em_ref o) { return o->slots[0].h; }

/* The value in the box `o` of a value the emitter holds by value (a record or tuple in an
 * `em_word`), whose C struct is `type`: a box has the bytes of the value in its slots
 * (`em_box_value`). Reading them through the struct relies on -fno-strict-aliasing, as the static
 * objects do. */
#define EM_UNBOX(type, o) (*(const type *)(o)->slots)

/* ---- Integers (`[target.number]`): wrapping, without undefined behavior ---- */

static inline int32_t em_iadd(int32_t a, int32_t b) { return (int32_t)((uint32_t)a + (uint32_t)b); }
static inline int32_t em_isub(int32_t a, int32_t b) { return (int32_t)((uint32_t)a - (uint32_t)b); }
static inline int32_t em_imul(int32_t a, int32_t b) { return (int32_t)((uint32_t)a * (uint32_t)b); }
static inline int32_t em_ineg(int32_t a) { return (int32_t)(0u - (uint32_t)a); }
/* The divisor is not 0 (the Heap IR tests it first). INT_MIN / -1 wraps. */
static inline int32_t em_idiv(int32_t a, int32_t b) { return b == -1 ? em_ineg(a) : a / b; }
static inline int32_t em_irem(int32_t a, int32_t b) { return b == -1 ? 0 : a % b; }

static inline int64_t em_ladd(int64_t a, int64_t b) { return (int64_t)((uint64_t)a + (uint64_t)b); }
static inline int64_t em_lsub(int64_t a, int64_t b) { return (int64_t)((uint64_t)a - (uint64_t)b); }
static inline int64_t em_lmul(int64_t a, int64_t b) { return (int64_t)((uint64_t)a * (uint64_t)b); }
static inline int64_t em_lneg(int64_t a) { return (int64_t)(0u - (uint64_t)a); }
static inline int64_t em_ldiv(int64_t a, int64_t b) { return b == -1 ? em_lneg(a) : a / b; }
static inline int64_t em_lrem(int64_t a, int64_t b) { return b == -1 ? 0 : a % b; }

double em_fmod(double a, double b);

/* Shifts: a negative amount is a defect; an amount at or above the width shifts every bit out. */
int32_t em_ishl(int32_t a, int32_t by);
int32_t em_ishr(int32_t a, int32_t by);
int32_t em_iushr(int32_t a, int32_t by);
int64_t em_lshl(int64_t a, int32_t by);
int64_t em_lshr(int64_t a, int32_t by);
int64_t em_lushr(int64_t a, int32_t by);

/* ---- Builtins (arguments borrowed, results owned) ---- */

/* A String or a Bytes is an EM_KIND_STRING object: the byte length, then the bytes and a NUL. */
#define EM_STR_LEN(s) ((size_t)(s)->slots[0].l)
#define EM_STR_BYTES(s) ((char *)&(s)->slots[1])
int32_t em_str_eq(em_ref a, em_ref b);
/* Code point order (the same as UTF-8 byte order): negative, 0 or positive. */
int32_t em_str_cmp(em_ref a, em_ref b);
/* `String.length`: the number of grapheme clusters (emela_unicode.inc). */
int32_t em_string_length(em_ref s);
int32_t em_string_byte_size(em_ref s);
em_ref em_string_append(em_ref a, em_ref b);
/* The parts joined in order in one allocation (at least two): each part is borrowed and the result
 * is owned. At most one non-empty part returns a reference to that part, as `em_string_append`. */
em_ref em_string_concat(const em_ref *parts, size_t n);
/* The same, but the first part is consumed: it grows in place when nothing else holds it. */
em_ref em_string_concat_owned(const em_ref *parts, size_t n);
int32_t em_string_contains(em_ref s, em_ref sub);
int32_t em_string_starts_with(em_ref s, em_ref prefix);
int32_t em_string_ends_with(em_ref s, em_ref suffix);
em_ref em_string_split(em_ref s, em_ref sep);
/* `String.chars`: one String per grapheme cluster (emela_unicode.inc). */
em_ref em_string_chars(em_ref s);
em_ref em_string_join(em_ref parts, em_ref sep);
em_ref em_string_trim(em_ref s);
em_ref em_string_code_points(em_ref s);
em_ref em_string_from_code_point(int32_t n);
/* `String.ascii_lower` and `String.ascii_upper`, the builtins under `to_ascii_lowercase` and
 * `to_ascii_uppercase`: only the ASCII letters change case, and every other byte, including each
 * byte of a multi-byte UTF-8 sequence, is copied as it is, so the result has the byte length of
 * the argument. */
em_ref em_string_ascii_lower(em_ref s);
em_ref em_string_ascii_upper(em_ref s);
/* A Bytes (`[api.std.bytes]`) is an EM_KIND_STRING object whose bytes need not be UTF-8. */
em_ref em_bytes_from_list(em_ref xs);
em_ref em_bytes_to_list(em_ref b);
em_ref em_bytes_get(em_ref b, int32_t index);
/* The Core IR fusion of `Option.or` and of a `match` on `Bytes.get(b, index)`. */
static inline int32_t em_bytes_get_or(em_ref b, int32_t index, int32_t d) {
  if (EM_UNLIKELY((uint64_t)(int64_t)index >= EM_STR_LEN(b))) return d;
  return (unsigned char)EM_STR_BYTES(b)[index];
}
#ifdef EM_CHECK_ARRAYS
int32_t em_proved_bytes_read(em_ref b, int32_t index);
#define EM_BYTES_READ_AT(b, index) em_proved_bytes_read((b), (index))
#else
#define EM_BYTES_READ_AT(b, index) (index)
#endif
static inline int32_t em_bytes_load_unchecked(em_ref b, int32_t index) {
  return (unsigned char)EM_STR_BYTES(b)[EM_BYTES_READ_AT(b, index)];
}
em_ref em_bytes_slice(em_ref b, int32_t from, int32_t to);
em_ref em_bytes_concat(em_ref parts);
/* The same object, owned once more: `encode_utf8`, and `decode_utf8` of bytes already checked. */
em_ref em_bytes_same(em_ref b);
/* Arrays (`[api.std.array]`). `desc` is the descriptor of the array to make: its `refs[0]` says
 * whether the elements are references, and its `value_size` is the size of one element where the
 * elements are values (0: one `em_word`). Every function borrows its arguments except
 * `em_array_set`, which consumes the array: it writes in place when that was the last reference
 * (a count of 1), and copies otherwise. */
extern const em_desc em_desc_array_val;
extern const em_desc em_desc_array_ref;
em_ref em_array_from_list(em_ref xs, const em_desc *desc);
/* `count` copies of `value`, or none if `count` is negative. */
em_ref em_array_fill(em_word value, int32_t count, const em_desc *desc);
/* A new array of `n` elements, uninitialized: what `$Array.map_range` fills. `desc` is the
 * descriptor of the array to make, as for `em_array_from_list`, so that an array of values gets
 * the size of one element. Its loop writes each element before the next call; a defect from the
 * mapped function stops the loop there, shortens the array to the elements already written and
 * releases it, so no unwritten slot is ever released. An element type with no representation
 * writes nothing, and such an array has no reference elements to drop. */
em_ref em_array_new(int64_t n, const em_desc *desc);
em_ref em_array_to_list(em_ref a);
/* An array is an EM_KIND_ARRAY object: slot 0 the length n, then the n elements, one after
 * another in the slots. An element is one `em_word`, or, in an array of a record or tuple that the
 * emitter holds by value, the bytes of the value: `value_size` in the array's descriptor says
 * which. The layout and the word reads are here rather than in `emela_runtime.c` because a
 * program's inner loops call them once per element. Through a call, neither the length nor a
 * bounds test folds into the loop around it, and neither the C compiler nor the LIR can then
 * hoist or merge them.
 *
 * These reads are for an array whose elements are one `em_word`. An array of values held by value
 * is read by the `_agg` functions below, which copy the element out; the emitter picks between
 * the two from the element type (`layout::element`).
 *
 * The reads are told whether their elements are references (`ref`) instead of reading that from
 * the descriptor, as `em_array_get` and `em_array_set` still do: the caller knows the element type
 * statically, and the flag lets the inlined body omit a load and a branch per element. An array is
 * made with a descriptor that says the same (`em_array_from_list`, `em_array_concat`), so both
 * ways agree. */
#define EM_ARRAY_LEN(a) ((a)->slots[0].l)
#define EM_ARRAY_REFS(a) ((a)->hdr.desc->refs[0] != 0)
static inline int32_t em_array_size(em_ref a) { return (int32_t)EM_ARRAY_LEN(a); }
em_ref em_array_get(em_ref a, int32_t index);
/* The Core IR fusion of `Option.or(Array.get(a, index), d)`. `d` is borrowed; a reference
 * result (the element or `d`) is owned once more. */
static inline em_word em_array_get_or(em_ref a, int32_t index, bool ref, em_word d) {
  if (EM_UNLIKELY((uint64_t)(int64_t)index >= (uint64_t)EM_ARRAY_LEN(a))) {
    if (ref) em_dup(d.p);
    return d;
  }
  if (ref) em_dup(a->slots[1 + index].p);
  return a->slots[1 + index];
}
/* The position of an element that is read or written without a test, because the compiler has
 * proved that it is in range and, for a write, that nothing else holds the array. A build with
 * `EM_CHECK_ARRAYS` (the tests of the compiler) looks, and stops at a wrong proof. */
#ifdef EM_CHECK_ARRAYS
int32_t em_proved_read(em_ref a, int32_t index);
int32_t em_proved_write(em_ref a, int32_t index);
#define EM_READ_AT(a, index) em_proved_read((a), (index))
#define EM_WRITE_AT(a, index) em_proved_write((a), (index))
#else
#define EM_READ_AT(a, index) (index)
#define EM_WRITE_AT(a, index) (index)
#endif
/* The Core IR fusion of `match Array.get(a, index)`: the caller has checked that `index` is in
 * range. A reference result is owned once more. */
static inline em_word em_array_load_unchecked(em_ref a, int32_t index, bool ref) {
  if (ref) em_dup(a->slots[1 + EM_READ_AT(a, index)].p);
  return a->slots[1 + EM_READ_AT(a, index)];
}
EM_COLD em_ref em_array_set(em_ref a, int32_t index, em_word value);
/* Whether `Array.set` may write in place: `index` is in range and nothing else holds the array.
 * The emitter tests this inline and calls the runtime for the copy and for the defect. */
static inline bool em_array_owned_at(em_ref a, int32_t index) {
  return EM_LIKELY(a->hdr.u.h.rc == 1 && (uint64_t)(int64_t)index < (uint64_t)EM_ARRAY_LEN(a));
}
/* The elements of an array of Float or Int64, as numbers rather than as the words that hold them.
 * A loop over the words reads and writes a member of a union, and GCC then gives up on finding out
 * whether two arrays overlap, which it has to know to run several turns of the loop at once. The
 * bytes are the same either way (`-fno-strict-aliasing` is among the flags). */
#define EM_ARRAY_F64(a) ((double *)&(a)->slots[1])
#define EM_ARRAY_I64(a) ((int64_t *)&(a)->slots[1])
/* `max(0, hi - lo)`, the number of positions from `lo` to `hi`. */
static inline int64_t em_range_size(int32_t lo, int32_t hi) {
  return hi > lo ? (int64_t)hi - (int64_t)lo : 0;
}
/* The array held by the result alone: `a` when nothing else holds it, and a copy otherwise. What
 * a loop that writes the array in place asks once, before it starts. Consumes `a`. */
EM_COLD em_ref em_array_own_copy(em_ref a);
static inline em_ref em_array_own(em_ref a) {
  return EM_LIKELY(a->hdr.u.h.rc == 1) ? a : em_array_own_copy(a);
}
/* Element `index` of an array of values whose C size is `size`, a constant for the C compiler. */
static inline void *em_array_at_agg(em_ref a, int32_t index, size_t size) {
  return (char *)&a->slots[1] + (size_t)index * size;
}
em_ref em_array_slice(em_ref a, int32_t from, int32_t to);
em_ref em_array_concat(em_ref parts, const em_desc *desc);
/* The same for an array whose elements are records or tuples held by value (`em_a3` in
 * `main.c`): the bytes of each element are stored inline. `elem` is the descriptor of one element,
 * for the box that takes it out of the array (a box is an object whose slots are the bytes). */
em_ref em_array_fill_agg(const void *value, int32_t count, const em_desc *desc);
em_ref em_array_get_agg(em_ref a, int32_t index, const em_desc *elem);
em_ref em_array_to_list_agg(em_ref a, const em_desc *elem);
void em_array_get_or_agg(em_ref a, int32_t index, const void *d, void *out);
void em_array_load_unchecked_agg(em_ref a, int32_t index, void *out);
EM_COLD em_ref em_array_set_agg(em_ref a, int32_t index, const void *value);
/* The box of a value held by value: slots that are the bytes of the value. */
em_ref em_box_value(const void *value, const em_desc *desc);
em_ref em_int_to_string(int32_t n);
em_ref em_int_parse(em_ref s);
int64_t em_int_parse_i64_slow(em_ref s);
static inline int64_t em_int_parse_i64(em_ref s) {
  const char *p = EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s);
  if (n >= 1 && n <= 9) {
    unsigned char d0 = (unsigned char)(p[0] - '0');
    if (d0 <= 9) {
      uint32_t v = d0;
      for (size_t i = 1; i < n; i++) {
        unsigned char d = (unsigned char)(p[i] - '0');
        if (d > 9) return INT64_MIN;
        v = v * 10u + d;
      }
      return (int64_t)v;
    }
  }
  return em_int_parse_i64_slow(s);
}
em_ref em_int_checked_add(int32_t a, int32_t b);
em_ref em_int_checked_sub(int32_t a, int32_t b);
em_ref em_int64_to_string(int64_t n);
em_ref em_int64_checked_add(int64_t a, int64_t b);
em_ref em_int64_checked_sub(int64_t a, int64_t b);
/* The unsigned types (`[api.uint8]`, `[api.uint]`, `[api.uint64]`). A UInt8 or a UInt is held as
 * its bits in an `int32_t`, and a UInt64 in an `int64_t`. */
em_ref em_uint_to_string(int32_t n);
em_ref em_uint64_to_string(int64_t n);
/* `parse` of UInt8 and UInt: decimal digits with an optional `+`, at most `max`. */
em_ref em_uint_parse(em_ref s, uint32_t max);
em_ref em_uint64_parse(em_ref s);
/* `Some(n)` if `lo <= n <= hi`, else `None`; for the conversions that give an Option. */
em_ref em_int_in_range(int32_t n, int32_t lo, int32_t hi);
em_ref em_int64_to_uint_in_range(int64_t n, int64_t lo, int64_t hi);
/* `Some(n)` if `n` is not negative as an `int64_t`: `UInt64.from_int64` and `UInt64.to_int64`. */
em_ref em_int64_if_nonnegative(int64_t n);
em_ref em_uint64_to_uint(int64_t n);
em_ref em_uint8_checked_add(int32_t a, int32_t b);
em_ref em_uint_checked_add(int32_t a, int32_t b);
em_ref em_uint_checked_sub(int32_t a, int32_t b);
em_ref em_uint64_checked_add(int64_t a, int64_t b);
em_ref em_uint64_checked_sub(int64_t a, int64_t b);
em_ref em_float_to_string(double x);
em_ref em_float_parse(em_ref s);
/* The defect of a Float that has no Int, out of line. */
int32_t em_float_to_int_defect(double x);
static inline int32_t em_float_floor(double x) {
  /* `floor(x)` is in the range of an Int exactly when `x` is in this one. NaN is not. */
  if (x >= -2147483648.0 && x < 2147483648.0) {
#if defined(__aarch64__) || defined(__SSE4_1__)
    return (int32_t)floor(x);
#else
    /* `floor` is a library call without an instruction for it. The conversion truncates. */
    int32_t r = (int32_t)x;
    return r - (x < (double)r);
#endif
  }
  return em_float_to_int_defect(x);
}
int32_t em_float_ceil(double x);
int32_t em_float_round(double x);
int32_t em_float_truncate(double x);
double em_float_sqrt(double x);
int64_t em_float_to_bits(double x);
double em_float_from_bits(int64_t bits);
int32_t em_float_to_f32_bits(double x);
double em_float_from_f32_bits(int32_t bits);
em_ref em_show_string(em_ref s);
void em_debug_print(em_ref s);
/* Writes `n` bytes, and `\n` when `newline`, to standard output or standard error, handling a
 * closed one as `[api.std.process]` says. Also called by the bundled `std/console.c` and
 * `std/process.c`, which declare them, since they are not part of `emela.h`. */
void em_write_stdout(const char *bytes, size_t n, bool newline);
void em_write_stderr(const char *bytes, size_t n, bool newline);

/* ---- The host boundary (`[ext.boundary]`, `[ext.exception]`) ---- */

/* The bytes of a String for C, or NULL (with a pending defect) if it contains U+0000. */
const char *em_cstr(em_ref s);
/* A String from a host string (`malloc`ed, freed here); invalid UTF-8 becomes U+FFFD. NULL is a
 * defect naming the external function. */
em_ref em_from_host_string(char *s, const char *function);
/* The bytes and the number of bytes of a Bytes, for a host function's two parameters. */
const uint8_t *em_bytes_data(em_ref b);
size_t em_bytes_len(em_ref b);
/* A Bytes from a host's `em_bytes` (`data` is `malloc`ed, freed here). A NULL `data` with a
 * length, and a length above 2^31 - 1, are defects naming the external function, and return
 * NULL. */
em_ref em_from_host_bytes(em_bytes r, const char *function);

/* ---- `suspend fn` external functions (`[ext.c-host]`) ----
 *
 * The wrapper of such a function makes a task (`em_task_new`, with the kind of host value it
 * returns and the function's name), calls the host function with it and then calls
 * `em_task_end`: if the task was completed in place, that returns the value (or leaves a defect
 * pending); otherwise it starts a suspension that waits for the completion. */

enum {
  EM_HOST_UNIT = 0,
  EM_HOST_INT = 1,
  EM_HOST_INT64 = 2,
  EM_HOST_FLOAT = 3,
  EM_HOST_BOOL = 4,
  EM_HOST_STRING = 5,
  EM_HOST_HANDLE = 6,
  EM_HOST_BYTES = 7,
  EM_HOST_UINT8 = 8,
  EM_HOST_UINT = 9,
  EM_HOST_UINT64 = 10,
};

em_task *em_task_new(int32_t kind, const char *function);
/* Keeps `s` (a String or Bytes argument, borrowed) alive until the task is freed after its
 * completion: the host may use its bytes until then (`[ext.boundary]`). */
void em_task_keep(em_task *task, em_ref s);
em_word em_task_end(em_task *task);

/* ---- Suspension (`[dyn.suspend]`; the Heap IR's state machines) ----
 *
 * A suspending function returns as usual, or comes back suspended: then `em_suspending` is set
 * and each suspending function on the way out pushes a frame of its own (`em_frame_push`) onto
 * the continuation being captured, innermost first, and returns. The runtime's driver loop takes
 * the continuation and later resumes it frame by frame: it pops a frame and calls its resume
 * function with the input (a value; a failure or defect in the pending slots), so resuming never
 * nests on the C stack.
 *
 * A frame is an object of `3 + n` slots: slot 0 its resume function, slot 1 the state (the
 * resume point), slot 2 the next (outer) frame, then the n saved variables. */

/* Whether a suspension is bubbling up. */
extern bool em_suspending;

/* The value representations, for the runtime functions that move values of any type. */
enum { EM_REPR_VOID = 0, EM_REPR_I32 = 1, EM_REPR_I64 = 2, EM_REPR_F64 = 3, EM_REPR_REF = 4 };

typedef em_word (*em_resume_fn)(em_ref frame, em_word in);

em_ref em_frame_new(const em_desc *desc, em_resume_fn resume, int32_t state, size_t nsaved);
/* Pushes the frame onto the continuation being captured (as the outermost so far). */
void em_frame_push(em_ref frame);
/* Frees a frame whose saved variables were moved out: only the shell, since only the
 * continuation points to a frame. A frame dropped without being resumed goes through `em_drop`. */
void em_frame_free(em_ref frame);

/* RuntimeOp::Point: a call of a `suspend fn` operation follows, where a pending interruption
 * takes effect (`[task.interrupt]`). */
void em_point(void);
/* RuntimeOp::Hold, Unhold and Released: a release that may suspend is not interrupted
 * (`[task.interrupt]`). `defect` is what the code inside ended with. */
void em_hold(void);
void em_unhold(void);
void em_released(em_ref defect, em_ref name);
/* RuntimeOp::ReleaseFailed and ReleaseRaised: the pending defect is that of the release of the handler
 * `name`. Leaves what the with ends with pending. Consumes `defect`. */
void em_release_failed(em_ref defect, em_ref name);
void em_release_raised(em_ref name);

/* ---- The scheduler (`Rootstock.Scheduler`, `[task]`) ----
 *
 * The functions of the scheduler that the runtime calls (`Scheduler` of emela-core). They consume
 * their arguments. */
typedef struct em_scheduler {
  em_ref (*start)(em_ref run, em_ref done);
  void (*stalled)(em_ref launch);
  void (*crash)(em_ref launch, em_ref cause);
  em_ref (*crashed)(em_ref launch, em_ref thrown);
  void (*interrupt_launch)(em_ref launch);
  int32_t (*is_interrupting)(void);
  void (*checkpoint)(void);
  void (*host_wait)(em_ref call, em_ref name);
  void (*hold)(void);
  void (*released)(em_ref thrown, em_ref name);
  em_ref (*release_failed)(em_ref thrown, em_ref failure, em_ref name);
} em_scheduler;
/* The generated program defines it: NULL if it neither suspends nor starts tasks. */
extern const em_scheduler *const em_sched;

/* What the scheduler needs (`Rootstock.Kernel`, `KernelOp`). Arguments are borrowed. The functions
 * among them take no arguments, or a Bool. `repr` is the representation of the value of `f`. */
em_ref em_kernel_code(em_ref run);
void em_kernel_run_code(em_ref code);
void em_kernel_stop(void);
em_ref em_kernel_launch(em_ref make);
void em_kernel_enter(em_ref state);
em_ref em_kernel_capture(em_ref f, int32_t repr);
em_ref em_kernel_interruption(void);
int32_t em_kernel_is_interruption(em_ref c);
void em_kernel_add_note(em_ref c, em_ref note);
em_ref em_kernel_copy(em_ref c);
em_ref em_kernel_marks(em_ref c, em_ref make);
void em_kernel_when_done(em_ref call, em_ref done);
void em_kernel_cancel(em_ref call);
void em_kernel_later(em_ref f);
int32_t em_cause_kind(em_ref c);
em_ref em_cause_to_string(em_ref c);
void em_cause_raise(em_ref c);

/* Runs `entry` (main or a test function, returning a value of representation `repr`) as the
 * main code of a launch until it ends (`[dyn.suspend]`). `suspends`: whether it may wait.
 * Afterwards a failure or defect that ended it is pending (an interruption is a defect of its own kind). */
void em_run(em_word (*entry)(void), int32_t repr, bool suspends);

/* ---- The program ---- */

/* Starts the runtime. Later calls do nothing: an exported function called before main starts it
 * (`[target.native.export]`). `argv[1]` and after are the arguments that `Args` of `Std.Process`
 * returns; the test executable passes none (`[cmd.test.output]`). */
void em_start(int argc, char **argv);

/* ---- Exported functions (`[target.native.export]`) ----
 *
 * The C function of an exported function calls `em_export_enter`, stores its arguments, runs a
 * thunk with `em_run` (one launch) and then calls `em_export_leave`. The thunk converts the
 * arguments, calls the Emela function and converts its value back, so a defect while converting
 * is a defect of the launch. */

/* A call while a launch is running on this thread is a defect, reported as main's defect is
 * (`defect: ...`, exit code 101). Otherwise starts the runtime if it has not started. */
void em_export_enter(const char *function);
/* Ends the process as main's end does if the launch ended with a defect. */
void em_export_leave(void);
/* A String from a string the host owns (copied; invalid UTF-8 becomes U+FFFD). NULL is a defect
 * naming the exported function, and returns NULL. */
em_ref em_from_export_string(const char *s, const char *function);
/* A `malloc`ed NUL-terminated copy of `s` for the host, consuming `s`. U+0000 is a defect, and
 * returns NULL. */
char *em_to_export_string(em_ref s);
/* A Bytes from bytes the host owns (copied). A NULL `data` with a length, and a length above
 * 2^31 - 1, are defects naming the exported function, and return NULL. */
em_ref em_from_export_bytes(const uint8_t *data, size_t len, const char *function);
/* A `malloc`ed copy of `b` for the host (NULL `data` for no bytes), consuming `b`. */
em_bytes em_to_export_bytes(em_ref b);
/* Reports how the test function that just returned ended, as a line of the test runner protocol
 * on stdout, and clears a pending defect or failure. */
/* Marks the start of the first test, in a profiling build (`[cmd.profile]`). */
void em_test_start(void);
void em_test_result(const char *name);
void em_test_done(void);
/* Ends the run: reports a pending defect (`defect: ...`, 101) or failure (`error: ...`, 1),
 * releases what the runtime holds and, with the environment variable EMELA_LEAK_CHECK set (or
 * the runtime compiled with -DEMELA_LEAK_CHECK), reports live allocations (exit code 99).
 * Returns the exit code: otherwise 0, or the `ExitCode` that main returned (`em_set_exit_code`).
 * `cleanup` releases the program's const values. */
int em_exit(void (*cleanup)(void));

/* ---- Measurement builds ----
 *
 * Two preprocessor definitions add diagnostics for measurements to the runtime's compilation (a
 * build passes them to the C compiler, for example in EMELA_CC_ARGS). Neither is part of the
 * language; a normal build has neither.
 *
 * - `-DEMELA_LEAK_CHECK` makes the leak check of `em_exit` unconditional. Without it the check
 *   runs only when the environment variable EMELA_LEAK_CHECK is set.
 * - `-DEMELA_ALLOC_STATS` counts the objects allocated for each descriptor name and, at exit,
 *   prints the counts on standard error, the most numerous first and ties by name, then their
 *   total: one `emela-alloc NAME COUNT` line per name and a last `emela-alloc-total COUNT`. The
 *   report is a diagnostic, so the build pays for it: a table and a call in `em_alloc` that a
 *   normal build does not have. */

#endif
