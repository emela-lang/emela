/* The Emela C runtime. See emela_runtime.h for the value representation.
 *
 * Builtins follow the JS runtime (crates/emela-codegen-js/src/runtime.mjs) exactly: the same
 * results, the same defect messages. */
/* poll(2), pipe(2), clock_gettime and pthreads for the event loop (`[ext.c-host]`). */
#define _POSIX_C_SOURCE 200809L
#if defined(__APPLE__)
#define _DARWIN_C_SOURCE
#endif

#include "emela_runtime.h"

#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <locale.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#ifdef __APPLE__
#include <xlocale.h>
#endif

/* The exit codes of `[cmd]`. */
#define EM_EXIT_ERROR 1
#define EM_EXIT_DEFECT 101
/* A leak found by the check at exit (EMELA_LEAK_CHECK). */
#define EM_EXIT_LEAK 99
/* The run was unwound as interrupted. */
#define EM_EXIT_INTERRUPTED 130
/* A write to a standard output whose reader has closed it ended the program
 * (`[api.std.process]`): 128 + SIGPIPE, which the runtime ignores. */
#define EM_EXIT_CLOSED_STDOUT 141

em_ref em_defect = NULL;
em_ref em_failure = NULL;

/* The number of live heap objects, for the leak check. */
int64_t em_live = 0;

/* ---- Allocation ---- */

static _Noreturn void em_out_of_memory(void) {
  fputs("emela: out of memory\n", stderr);
  abort();
}

/* ---- Allocation statistics (-DEMELA_ALLOC_STATS) ----
 *
 * A measurement build reports at exit, on standard error, how many objects it allocated for each
 * descriptor name, the most numerous first and ties by name, and then the total. The report is
 * printed once, after everything else, so that it does not mix with a program's own output or with
 * the leak check. A normal build has neither the table nor a test in `em_alloc`: the report is a
 * diagnostic for measurements, not part of the cost of the program. */
#ifdef EMELA_ALLOC_STATS

#define EM_STAT_NAMES 256

typedef struct em_stat {
  const char *name;
  uint64_t count;
} em_stat;

static em_stat em_stats[EM_STAT_NAMES];
static size_t em_stat_len = 0;
static uint64_t em_stat_total = 0;
/* Whether the report is registered, which happens on the first allocation. */
static bool em_stat_registered = false;

static int em_stat_order(const void *a, const void *b) {
  const em_stat *x = a;
  const em_stat *y = b;
  if (x->count != y->count) return x->count > y->count ? -1 : 1;
  return strcmp(x->name, y->name);
}

static void em_stat_report(void) {
  /* Sorted in place: nothing else reads the table. */
  qsort(em_stats, em_stat_len, sizeof(em_stats[0]), em_stat_order);
  for (size_t i = 0; i < em_stat_len; i++) {
    fprintf(stderr, "emela-alloc %s %" PRIu64 "\n", em_stats[i].name, em_stats[i].count);
  }
  fprintf(stderr, "emela-alloc-total %" PRIu64 "\n", em_stat_total);
  fflush(stderr);
}

static void em_stat_count(const em_desc *desc) {
  if (!em_stat_registered) {
    em_stat_registered = true;
    atexit(em_stat_report);
  }
  em_stat_total++;
  const char *name = desc->name != NULL ? desc->name : "?";
  for (size_t i = 0; i < em_stat_len; i++) {
    if (em_stats[i].name == name || strcmp(em_stats[i].name, name) == 0) {
      em_stats[i].count++;
      return;
    }
  }
  /* More names than the table holds: the total still counts them, and leaving the name out keeps
   * the report bounded. */
  if (em_stat_len < EM_STAT_NAMES) {
    em_stats[em_stat_len].name = name;
    em_stats[em_stat_len].count = 1;
    em_stat_len++;
  }
}

#endif

/* ---- Size-class bins ----
 *
 * The header is 16 bytes with no room for a size class, and `aux` belongs to defects, so a block
 * records its class only while it is free, in the first 8 bytes of the header (the reference
 * count of a live object); `em_free` already links its free stack there. A block's class is the
 * number of slots its descriptor has, because that is all `em_free` knows. Only
 * objects with fields and the handles of runtime objects (one slot) therefore come from a bin:
 * strings, arrays, evidence tables and host boxes keep malloc and free.
 *
 * There is one bin per slot count from 0 to EM_BIN_MAX, so blocks of 16 to 256 bytes in steps of
 * 8. A bin is LIFO, and blocks are neither split nor merged. em_live counts objects, not blocks,
 * and does not change.
 *
 * A block in a bin is still allocated for the address sanitizer, so a read after the release would
 * not be reported. Under the sanitizer the slots of such a block are therefore poisoned. The
 * header is not: it links the bin, and the leak checker follows the link. */
#ifdef EM_ASAN
void __asan_poison_memory_region(void const volatile *addr, size_t size);
void __asan_unpoison_memory_region(void const volatile *addr, size_t size);
#define EM_POISON(o, n) __asan_poison_memory_region((o)->slots, (n) * sizeof(em_word))
#define EM_UNPOISON(o, n) __asan_unpoison_memory_region((o)->slots, (n) * sizeof(em_word))
#else
#define EM_POISON(o, n) ((void)0)
#define EM_UNPOISON(o, n) ((void)0)
#endif

em_ref em_bins[EM_BIN_MAX + 1];
#if !defined(EM_ASAN)
/* Per-size-class contiguous bump slabs (mimalloc-style, MSR-TR-2019-18). Each slab is carved
 * into exact `stride`-byte blocks (`em_obj_bytes(slots)`, a multiple of 8
 * bytes matching `em_obj` alignment) and is never passed to `free` or `realloc`: dead blocks
 * always return to `em_bins[slots]`. Disabled under ASan so per-object redzones and poisoning
 * catch every overflow and use-after-free. */
#define EM_SLAB_BYTES 16384
char *em_slab_cur[EM_BIN_MAX + 1];
char *em_slab_end[EM_BIN_MAX + 1];
#endif

/* Whether the objects of the descriptor come from a bin. */
static bool em_binned(const em_desc *d) {
  return (d->kind == EM_KIND_FIELDS || d->kind == EM_KIND_RUNTIME) && d->nfields <= EM_BIN_MAX;
}

/* Returns the dead block `x` to its bin, or to malloc. */
static inline void em_release_block(em_ref x) {
  const em_desc *d = x->hdr.desc;
  if (em_binned(d)) {
    x->hdr.u.next = em_bins[d->nfields];
    em_bins[d->nfields] = x;
    EM_POISON(x, d->nfields);
  } else if (d->kind == EM_KIND_STRING) {
    size_t slots = em_str_slots(EM_STR_LEN(x));
    if (slots <= EM_STR_BIN_MAX) {
      x->hdr.u.next = em_bins[slots];
      em_bins[slots] = x;
      EM_POISON(x, slots);
    } else {
      free(x);
    }
  } else {
    free(x);
  }
}

em_ref em_alloc_slow(const em_desc *desc, size_t nslots) {
#ifdef EMELA_ALLOC_STATS
  em_stat_count(desc);
#endif
  /* A fixed-size object takes the bin of its descriptor's slot count. Short strings (`nslots <=
   * EM_STR_BIN_MAX`) share the small size-class bins; their slot count is recovered from
   * `slots[0].l` on release. */
  size_t slots = nslots;
  bool binned = false;
  if (em_binned(desc)) {
    binned = nslots == desc->nfields;
    slots = nslots > desc->nfields ? nslots : desc->nfields;
  } else if (desc->kind == EM_KIND_STRING && nslots <= EM_STR_BIN_MAX) {
    binned = true;
  }
  em_ref o = NULL;
  if (binned && em_bins[slots] != NULL) {
    o = em_bins[slots];
    em_bins[slots] = o->hdr.u.next;
    EM_UNPOISON(o, slots);
  } else {
#if !defined(EM_ASAN)
    if (binned) {
      size_t stride = em_obj_bytes(slots);
      char *cur = em_slab_cur[slots];
      if (cur != em_slab_end[slots]) {
        em_slab_cur[slots] = cur + stride;
        o = (em_ref)cur;
      } else {
        size_t count = EM_SLAB_BYTES / stride;
        char *slab = malloc(count * stride);
        if (slab == NULL) em_out_of_memory();
        em_slab_cur[slots] = slab + stride;
        em_slab_end[slots] = slab + count * stride;
        o = (em_ref)slab;
      }
    } else
#endif
    {
      o = malloc(em_obj_bytes(slots));
      if (o == NULL) em_out_of_memory();
    }
  }
  o->hdr.u.h.rc = 1;
  o->hdr.u.h.aux = 0;
  o->hdr.desc = desc;
  em_live++;
  return o;
}

/* Frees `o` (whose count reached 0) and every object that only it kept alive, without
 * recursion: the objects to free form a stack linked through their first 8 bytes, which hold
 * the count while the object is alive. */
void em_free(em_ref o) {
  em_ref stack = NULL;
  em_ref x = o;
  int64_t freed = 0;
  for (;;) {
    const em_desc *d = x->hdr.desc;
    em_ref next = NULL;
#define EM_RELEASE_CHILD(c)                                           \
  do {                                                               \
    em_ref c_ = (c);                                                 \
    if (c_ != NULL && c_->hdr.u.h.rc != 0 && --c_->hdr.u.h.rc == 0) { \
      if (next == NULL) {                                            \
        next = c_;                                                   \
      } else {                                                       \
        c_->hdr.u.next = stack;                                      \
        stack = c_;                                                  \
      }                                                              \
    }                                                                \
  } while (0)
    switch (d->kind) {
      case EM_KIND_FIELDS: {
        const uint8_t *refs = d->refs;
        uint32_t n = d->nfields;
        if (EM_LIKELY(n == 2)) {
          if (refs[0]) EM_RELEASE_CHILD(x->slots[0].p);
          if (refs[1]) EM_RELEASE_CHILD(x->slots[1].p);
          x->hdr.u.next = em_bins[2];
          em_bins[2] = x;
          EM_POISON(x, 2);
          freed++;
          if (next != NULL) {
            x = next;
            continue;
          }
          if (stack == NULL) {
            em_live -= freed;
            return;
          }
          x = stack;
          stack = x->hdr.u.next;
          continue;
        }
        if (n == 1) {
          if (refs[0]) EM_RELEASE_CHILD(x->slots[0].p);
          x->hdr.u.next = em_bins[1];
          em_bins[1] = x;
          EM_POISON(x, 1);
          freed++;
          if (next != NULL) {
            x = next;
            continue;
          }
          if (stack == NULL) {
            em_live -= freed;
            return;
          }
          x = stack;
          stack = x->hdr.u.next;
          continue;
        }
        if (n == 5) {
          if (refs[0]) EM_RELEASE_CHILD(x->slots[0].p);
          if (refs[1]) EM_RELEASE_CHILD(x->slots[1].p);
          if (refs[2]) EM_RELEASE_CHILD(x->slots[2].p);
          if (refs[3]) EM_RELEASE_CHILD(x->slots[3].p);
          if (refs[4]) EM_RELEASE_CHILD(x->slots[4].p);
          x->hdr.u.next = em_bins[5];
          em_bins[5] = x;
          EM_POISON(x, 5);
          freed++;
          if (next != NULL) {
            x = next;
            continue;
          }
          if (stack == NULL) {
            em_live -= freed;
            return;
          }
          x = stack;
          stack = x->hdr.u.next;
          continue;
        }
        for (uint32_t i = 0; i < n; i++) {
          if (refs[i]) EM_RELEASE_CHILD(x->slots[i].p);
        }
        break;
      }
      case EM_KIND_EVIDENCE: {
        int64_t n = x->slots[0].l;
        for (int64_t k = 0; k < n; k++) EM_RELEASE_CHILD(x->slots[2 + 2 * k].p);
        break;
      }
      case EM_KIND_RUNTIME:
        if (d->fin != NULL) d->fin(x);
        break;
      case EM_KIND_ARRAY:
        if (d->refs[0]) {
          int64_t n = x->slots[0].l;
          for (int64_t i = 1; i <= n; i++) EM_RELEASE_CHILD(x->slots[i].p);
        }
        break;
      default:
        break;
    }
#undef EM_RELEASE_CHILD
    em_release_block(x);
    freed++;
    if (next != NULL) {
      x = next;
      continue;
    }
    if (stack == NULL) {
      em_live -= freed;
      return;
    }
    x = stack;
    stack = x->hdr.u.next;
  }
}

/* Drop specialisation (C3/PR-027): the block of a value whose payload holds no reference and has
 * no finalizer, so there is nothing to walk. */
void em_free_block(em_ref o) {
  em_release_block(o);
  em_live--;
}

static const uint8_t em_refs_none[2] = {0, 0};
static const uint8_t em_refs_cons_ref[2] = {1, 1};
static const uint8_t em_refs_cons_val[2] = {0, 1};
static const uint8_t em_refs_one[1] = {1};

const em_desc em_desc_string = {EM_KIND_STRING, 0, 0, -1, "String", NULL, em_refs_none};
const em_desc em_desc_cons_val = {EM_KIND_FIELDS, 2, 0, -1, "cons", NULL, em_refs_cons_val};
const em_desc em_desc_cons_ref = {EM_KIND_FIELDS, 2, 0, -1, "cons", NULL, em_refs_cons_ref};
const em_desc em_desc_box_val = {EM_KIND_FIELDS, 1, 0, -1, "box", NULL, em_refs_none};
const em_desc em_desc_box_ref = {EM_KIND_FIELDS, 1, 0, -1, "box", NULL, em_refs_one};
const em_desc em_desc_cell_val = {EM_KIND_FIELDS, 1, 0, -1, "cell", NULL, em_refs_none};
const em_desc em_desc_cell_ref = {EM_KIND_FIELDS, 1, 0, -1, "cell", NULL, em_refs_one};
static const em_desc em_desc_evidence = {EM_KIND_EVIDENCE, 0, 0, -1, "evidence", NULL,
                                         em_refs_none};
static const em_desc em_desc_host = {EM_KIND_HOST, 1, 0, -1, "host", NULL, em_refs_none};
/* Prelude's Option as the builtins make it (`Some` is 0, `None` is 1). */
static const em_desc em_desc_some_val = {EM_KIND_FIELDS, 1, 0, -1, "Some", NULL, em_refs_none};
static const em_desc em_desc_some_ref = {EM_KIND_FIELDS, 1, 0, -1, "Some", NULL, em_refs_one};
static const em_desc em_desc_none = {EM_KIND_FIELDS, 0, 1, -1, "None", NULL, em_refs_none};
static em_hdr em_none_obj = EM_STATIC_HDR(&em_desc_none);
#define EM_NONE ((em_ref)&em_none_obj)

/* The empty evidence table: `em_ev_new(NULL, 0)` is the evidence of a call that needs none, and
 * it costs no allocation. Static data (count 0) is never counted or freed, as `EM_NONE` is. */
static struct {
  em_hdr hdr;
  em_word slots[1];
} em_empty_evidence_obj = {EM_STATIC_HDR(&em_desc_evidence), {{0}}};
#define EM_EMPTY_EVIDENCE ((em_ref)&em_empty_evidence_obj)

static em_ref em_some(em_word w, bool ref) {
  em_ref o = em_alloc(ref ? &em_desc_some_ref : &em_desc_some_val, 1);
  o->slots[0] = w;
  return o;
}

em_ref em_box(em_word w) {
  em_ref o = em_alloc(&em_desc_box_val, 1);
  o->slots[0] = w;
  return o;
}

/* An `Any` box whose slot 0 is a reference it owns. A value held by value is boxed into its own
 * object before it is wrapped for `Any`; this box releases that object when it is dropped. */
em_ref em_box_ref(em_word w) {
  em_ref o = em_alloc(&em_desc_box_ref, 1);
  o->slots[0] = w;
  return o;
}

em_ref em_host_box(void *h) {
  em_ref o = em_alloc(&em_desc_host, 1);
  o->slots[0].h = h;
  return o;
}

/* ---- Strings ---- */

static struct {
  em_hdr hdr;
  int64_t len;
  char bytes[1];
} em_empty_string_obj = {EM_STATIC_HDR(&em_desc_string), 0, ""};
#define EM_EMPTY_STRING ((em_ref)&em_empty_string_obj)

static inline em_ref em_str_alloc(size_t len) {
  if (len == 0) return EM_EMPTY_STRING;
  size_t slots = em_str_slots(len);
  em_ref s = em_alloc(&em_desc_string, slots);
  s->slots[0].l = (int64_t)len;
  EM_STR_BYTES(s)[len] = '\0';
  return s;
}

static inline em_ref em_str_from(const char *bytes, size_t len) {
  if (len == 0) return EM_EMPTY_STRING;
  em_ref s = em_str_alloc(len);
  memcpy(EM_STR_BYTES(s), bytes, len);
  return s;
}

static em_ref em_str_cstr(const char *bytes) { return em_str_from(bytes, strlen(bytes)); }

/* A growable byte buffer. */
typedef struct em_buf {
  char *data;
  size_t len;
  size_t cap;
} em_buf;

static void em_buf_reserve(em_buf *b, size_t extra) {
  if (b->len + extra <= b->cap) return;
  size_t cap = b->cap == 0 ? 64 : b->cap;
  while (cap < b->len + extra) cap *= 2;
  char *data = realloc(b->data, cap);
  if (data == NULL) em_out_of_memory();
  b->data = data;
  b->cap = cap;
}

static void em_buf_put(em_buf *b, const char *bytes, size_t len) {
  /* An empty buffer has no data yet, and memcpy must not be given a null pointer even for 0 bytes. */
  if (len == 0) return;
  em_buf_reserve(b, len);
  memcpy(b->data + b->len, bytes, len);
  b->len += len;
}

static void em_buf_puts(em_buf *b, const char *s) { em_buf_put(b, s, strlen(s)); }

static em_ref em_buf_finish(em_buf *b) {
  em_ref s = em_str_from(b->data == NULL ? "" : b->data, b->len);
  free(b->data);
  return s;
}

/* Decodes the code point at `s[i]` of a valid UTF-8 string; returns its length. */
static size_t em_utf8_next(const unsigned char *s, size_t i, uint32_t *cp) {
  unsigned char b = s[i];
  if (b < 0x80) {
    *cp = b;
    return 1;
  }
  if (b < 0xE0) {
    *cp = ((uint32_t)(b & 0x1F) << 6) | (s[i + 1] & 0x3F);
    return 2;
  }
  if (b < 0xF0) {
    *cp = ((uint32_t)(b & 0x0F) << 12) | ((uint32_t)(s[i + 1] & 0x3F) << 6) | (s[i + 2] & 0x3F);
    return 3;
  }
  *cp = ((uint32_t)(b & 0x07) << 18) | ((uint32_t)(s[i + 1] & 0x3F) << 12) |
        ((uint32_t)(s[i + 2] & 0x3F) << 6) | (s[i + 3] & 0x3F);
  return 4;
}

static size_t em_utf8_encode(uint32_t cp, char *out) {
  if (cp < 0x80) {
    out[0] = (char)cp;
    return 1;
  }
  if (cp < 0x800) {
    out[0] = (char)(0xC0 | (cp >> 6));
    out[1] = (char)(0x80 | (cp & 0x3F));
    return 2;
  }
  if (cp < 0x10000) {
    out[0] = (char)(0xE0 | (cp >> 12));
    out[1] = (char)(0x80 | ((cp >> 6) & 0x3F));
    out[2] = (char)(0x80 | (cp & 0x3F));
    return 3;
  }
  out[0] = (char)(0xF0 | (cp >> 18));
  out[1] = (char)(0x80 | ((cp >> 12) & 0x3F));
  out[2] = (char)(0x80 | ((cp >> 6) & 0x3F));
  out[3] = (char)(0x80 | (cp & 0x3F));
  return 4;
}

/* The length of the well-formed UTF-8 sequence at `s[i]` (of `n` bytes), or 0 if it is not one;
 * then `*bad` is the length of the maximal subpart to replace with U+FFFD (at least 1). */
static size_t em_utf8_valid(const unsigned char *s, size_t n, size_t i, size_t *bad) {
  unsigned char b = s[i];
  size_t need;
  unsigned char lo = 0x80, hi = 0xBF;
  if (b < 0x80) return 1;
  if (b >= 0xC2 && b <= 0xDF) {
    need = 1;
  } else if (b >= 0xE0 && b <= 0xEF) {
    need = 2;
    if (b == 0xE0) lo = 0xA0;
    if (b == 0xED) hi = 0x9F;
  } else if (b >= 0xF0 && b <= 0xF4) {
    need = 3;
    if (b == 0xF0) lo = 0x90;
    if (b == 0xF4) hi = 0x8F;
  } else {
    *bad = 1;
    return 0;
  }
  for (size_t k = 1; k <= need; k++) {
    if (i + k >= n) {
      *bad = k;
      return 0;
    }
    unsigned char c = s[i + k];
    unsigned char l = k == 1 ? lo : 0x80, h = k == 1 ? hi : 0xBF;
    if (c < l || c > h) {
      *bad = k;
      return 0;
    }
  }
  return need + 1;
}

int32_t em_str_eq(em_ref a, em_ref b) {
  if (a == b) return 1;
  size_t n = EM_STR_LEN(a);
  return n == EM_STR_LEN(b) && memcmp(EM_STR_BYTES(a), EM_STR_BYTES(b), n) == 0;
}

/* By bytes: the order of UTF-8 bytes is the order of code points (`[target.string]`). */
int32_t em_str_cmp(em_ref a, em_ref b) {
  size_t na = EM_STR_LEN(a), nb = EM_STR_LEN(b);
  int c = memcmp(EM_STR_BYTES(a), EM_STR_BYTES(b), na < nb ? na : nb);
  if (c != 0) return c < 0 ? -1 : 1;
  return na < nb ? -1 : na > nb ? 1 : 0;
}

int32_t em_string_byte_size(em_ref s) { return (int32_t)EM_STR_LEN(s); }

em_ref em_string_append(em_ref a, em_ref b) {
  size_t na = EM_STR_LEN(a), nb = EM_STR_LEN(b);
  if (nb == 0) {
    em_dup(a);
    return a;
  }
  if (na == 0) {
    em_dup(b);
    return b;
  }
  em_ref s = em_str_alloc(na + nb);
  memcpy(EM_STR_BYTES(s), EM_STR_BYTES(a), na);
  memcpy(EM_STR_BYTES(s) + na, EM_STR_BYTES(b), nb);
  return s;
}

/* The usable size of a malloc block, so that a String knows how far it can grow in place. Zero
 * where the C library does not say: such a String is always reallocated, and whether an append loop
 * is linear is then up to `realloc`. */
#if defined(__APPLE__)
#include <malloc/malloc.h>
#define EM_USABLE_SIZE(p) malloc_size(p)
#elif defined(__GLIBC__)
#include <malloc.h>
#define EM_USABLE_SIZE(p) malloc_usable_size(p)
#else
#define EM_USABLE_SIZE(p) ((size_t)0)
#endif

/* The parts joined in order: their byte lengths are added up once, one String is allocated and
 * each part is copied into it. At most one non-empty part gives a reference to a part, as
 * `em_string_append` does, so that empty parts allocate nothing. The bytes are copied as they
 * are: a NUL byte in a part stays a NUL byte, and the length is the sum. */
em_ref em_string_concat(const em_ref *parts, size_t n) {
  if (n == 0) return em_str_alloc(0);
  size_t total = 0, nonempty = 0, last = 0;
  for (size_t i = 0; i < n; i++) {
    size_t len = EM_STR_LEN(parts[i]);
    total += len;
    if (len != 0) {
      nonempty++;
      last = i;
    }
  }
  if (nonempty < 2) {
    em_ref only = parts[nonempty == 0 ? 0 : last];
    em_dup(only);
    return only;
  }
  em_ref s = em_str_alloc(total);
  char *dst = EM_STR_BYTES(s);
  for (size_t i = 0; i < n; i++) {
    size_t len = EM_STR_LEN(parts[i]);
    memcpy(dst, EM_STR_BYTES(parts[i]), len);
    dst += len;
  }
  return s;
}

/* Allocates a replacement block for `em_string_concat_owned` when growing a uniquely owned short
 * string out of its current slab/bin slot class. Mirrors `realloc` for `EMELA_ALLOC_STATS` (does
 * not count internal buffer growth as a new logical String allocation) and keeps `em_live`
 * unchanged because the caller immediately recycles `a` via `em_release_block`. */
static em_ref em_str_grow_alloc(size_t nslots, size_t len) {
  em_ref o = NULL;
  if (nslots <= EM_STR_BIN_MAX) {
    if (em_bins[nslots] != NULL) {
      o = em_bins[nslots];
      em_bins[nslots] = o->hdr.u.next;
      EM_UNPOISON(o, nslots);
    } else {
#if !defined(EM_ASAN)
      size_t stride = em_obj_bytes(nslots);
      if (em_slab_cur[nslots] == em_slab_end[nslots]) {
        size_t count = EM_SLAB_BYTES / stride;
        if (count < 1) count = 1;
        char *slab = malloc(count * stride);
        if (slab == NULL) em_out_of_memory();
        em_slab_cur[nslots] = slab;
        em_slab_end[nslots] = slab + count * stride;
      }
      o = (em_ref)em_slab_cur[nslots];
      em_slab_cur[nslots] += stride;
#endif
    }
  }
  if (o == NULL) {
    o = malloc(em_obj_bytes(nslots));
    if (o == NULL) em_out_of_memory();
  }
  o->hdr.u.h.rc = 1;
  o->hdr.u.h.aux = 0;
  o->hdr.desc = &em_desc_string;
  o->slots[0].l = (int64_t)len;
  return o;
}

/* `em_string_concat`, consuming the first part (the caller drops its reference to it here). A
 * uniquely owned heap String (count 1) grows in place: short strings (`<= EM_STR_BIN_MAX` slots)
 * may live in a bump slab and are never passed to `EM_USABLE_SIZE` or `realloc` — they append in
 * place when `total` stays in the same slot class and otherwise allocate a fresh string (using
 * geometric malloc headroom once past `EM_STR_BIN_MAX`) and recycle `a` to its bin. Longer strings
 * come from `malloc` and extend geometrically with `realloc`, keeping an append loop linear. A
 * shared or static `a`, or one that also appears in a later part, is copied and released. */
em_ref em_string_concat_owned(const em_ref *parts, size_t n) {
  em_ref a = parts[0];
  size_t na = EM_STR_LEN(a), total = na;
  bool again = false;
  for (size_t i = 1; i < n; i++) {
    total += EM_STR_LEN(parts[i]);
    again |= parts[i] == a;
  }
  if (total == na) return a;
  if (a->hdr.u.h.rc != 1 || na == 0 || again) {
    em_ref s = em_string_concat(parts, n);
    em_drop(a);
    return s;
  }
  size_t old_slots = em_str_slots(na);
  size_t new_slots = em_str_slots(total);
  if (old_slots <= EM_STR_BIN_MAX) {
    if (new_slots == old_slots) {
      char *dst = EM_STR_BYTES(a) + na;
      for (size_t i = 1; i < n; i++) {
        size_t len = EM_STR_LEN(parts[i]);
        memcpy(dst, EM_STR_BYTES(parts[i]), len);
        dst += len;
      }
      *dst = '\0';
      a->slots[0].l = (int64_t)total;
      return a;
    }
    size_t alloc_slots = new_slots;
    if (new_slots > EM_STR_BIN_MAX) {
      size_t grow_len = (na <= SIZE_MAX / 2 && 2 * na > total) ? 2 * na : total;
      alloc_slots = em_str_slots(grow_len);
    }
    em_ref s = em_str_grow_alloc(alloc_slots, total);
    char *dst = EM_STR_BYTES(s);
    memcpy(dst, EM_STR_BYTES(a), na);
    dst += na;
    for (size_t i = 1; i < n; i++) {
      size_t len = EM_STR_LEN(parts[i]);
      memcpy(dst, EM_STR_BYTES(parts[i]), len);
      dst += len;
    }
    *dst = '\0';
    em_release_block(a);
    return s;
  }
  size_t fixed = em_obj_bytes(1) + 1;
  if (EM_USABLE_SIZE(a) < fixed + total) {
    size_t grow_len = (na <= SIZE_MAX / 2 && 2 * na > total) ? 2 * na : total;
    size_t grow_slots = em_str_slots(grow_len);
    size_t grow = em_obj_bytes(grow_slots);
    em_ref s = realloc(a, grow);
    if (s == NULL) em_out_of_memory();
    a = s;
  }
  char *dst = EM_STR_BYTES(a) + na;
  for (size_t i = 1; i < n; i++) {
    size_t len = EM_STR_LEN(parts[i]);
    memcpy(dst, EM_STR_BYTES(parts[i]), len);
    dst += len;
  }
  *dst = '\0';
  a->slots[0].l = (int64_t)total;
  return a;
}

/* The byte offset of the first `sub` in `s` at or after `from`, or -1. */
static int64_t em_find(em_ref s, em_ref sub, size_t from) {
  size_t n = EM_STR_LEN(s), m = EM_STR_LEN(sub);
  const char *hay = EM_STR_BYTES(s), *needle = EM_STR_BYTES(sub);
  if (m == 0) return (int64_t)from;
  if (m > n || from > n - m) return -1;
  unsigned char first = (unsigned char)needle[0];
  if (m == 1) {
    const char *p = memchr(hay + from, first, n - from);
    return p == NULL ? -1 : (int64_t)(p - hay);
  }
  const char *cur = hay + from;
  const char *limit = hay + (n - m + 1);
  while (cur < limit) {
    const char *p = memchr(cur, first, (size_t)(limit - cur));
    if (p == NULL) return -1;
    if (memcmp(p + 1, needle + 1, m - 1) == 0) return (int64_t)(p - hay);
    cur = p + 1;
  }
  return -1;
}

int32_t em_string_contains(em_ref s, em_ref sub) { return em_find(s, sub, 0) >= 0; }

int32_t em_string_starts_with(em_ref s, em_ref prefix) {
  size_t n = EM_STR_LEN(s), m = EM_STR_LEN(prefix);
  return m <= n && memcmp(EM_STR_BYTES(s), EM_STR_BYTES(prefix), m) == 0;
}

int32_t em_string_ends_with(em_ref s, em_ref suffix) {
  size_t n = EM_STR_LEN(s), m = EM_STR_LEN(suffix);
  return m <= n && memcmp(EM_STR_BYTES(s) + n - m, EM_STR_BYTES(suffix), m) == 0;
}

/* Builds a list front to back. */
typedef struct em_list_builder {
  em_ref head;
  em_ref last;
} em_list_builder;

static void em_list_push(em_list_builder *b, em_word w, bool ref) {
  em_ref c = em_cons(w, ref, NULL);
  if (b->last == NULL) {
    b->head = c;
  } else {
    b->last->slots[1].p = c;
  }
  b->last = c;
}

static void em_push_str(em_list_builder *b, const char *bytes, size_t len) {
  em_word w;
  w.p = em_str_from(bytes, len);
  em_list_push(b, w, true);
}

em_ref em_string_split(em_ref s, em_ref sep) {
  size_t n = EM_STR_LEN(s), m = EM_STR_LEN(sep);
  const char *bytes = EM_STR_BYTES(s);
  /* Grapheme clusters (`[target.string]`), the same as `String.chars`. */
  if (m == 0) return em_string_chars(s);
  if (m == 1) {
    /* A 1-byte UTF-8 separator is always ASCII (< 0x80) and can never match a continuation byte
     * of a multi-byte character, so `memchr` finds exact boundaries directly. */
    unsigned char delim = (unsigned char)EM_STR_BYTES(sep)[0];
    em_ref head = NULL;
    em_ref *tail = &head;
    const char *cur = bytes;
    const char *end = bytes + n;
    for (;;) {
      const char *hit = cur < end ? memchr(cur, delim, (size_t)(end - cur)) : NULL;
      size_t part_len = hit != NULL ? (size_t)(hit - cur) : (size_t)(end - cur);
      em_ref part;
      if (part_len == 0) {
        part = EM_EMPTY_STRING;
      } else {
        part = em_str_alloc(part_len);
        memcpy(EM_STR_BYTES(part), cur, part_len);
      }
      em_ref c = em_alloc(&em_desc_cons_ref, 2);
      c->slots[0].p = part;
      c->slots[1].p = NULL;
      *tail = c;
      tail = &c->slots[1].p;
      if (hit == NULL) break;
      cur = hit + 1;
    }
    return head;
  }
  em_list_builder b = {NULL, NULL};
  size_t start = 0;
  for (;;) {
    int64_t at = em_find(s, sep, start);
    if (at < 0) break;
    em_push_str(&b, bytes + start, (size_t)at - start);
    start = (size_t)at + m;
  }
  em_push_str(&b, bytes + start, n - start);
  return b.head;
}

em_ref em_string_join(em_ref parts, em_ref sep) {
  size_t sep_len = EM_STR_LEN(sep);
  size_t total = 0;
  for (em_ref p = parts; p != NULL; p = p->slots[1].p) {
    if (p != parts) total += sep_len;
    total += EM_STR_LEN(p->slots[0].p);
  }
  em_ref out = em_str_alloc(total);
  char *dst = EM_STR_BYTES(out);
  const char *sep_bytes = EM_STR_BYTES(sep);
  for (em_ref p = parts; p != NULL; p = p->slots[1].p) {
    if (p != parts && sep_len > 0) {
      memcpy(dst, sep_bytes, sep_len);
      dst += sep_len;
    }
    em_ref part = p->slots[0].p;
    size_t len = EM_STR_LEN(part);
    if (len > 0) {
      memcpy(dst, EM_STR_BYTES(part), len);
      dst += len;
    }
  }
  return out;
}

/* The 25 characters with the Unicode White_Space property (`[target.string]`). */
static bool em_is_white_space(uint32_t c) {
  return (c >= 0x09 && c <= 0x0D) || c == 0x20 || c == 0x85 || c == 0xA0 || c == 0x1680 ||
         (c >= 0x2000 && c <= 0x200A) || c == 0x2028 || c == 0x2029 || c == 0x202F ||
         c == 0x205F || c == 0x3000;
}

em_ref em_string_trim(em_ref s) {
  const unsigned char *bytes = (const unsigned char *)EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s), start = 0, end = n;
  while (start < end) {
    unsigned char b = bytes[start];
    if (b < 0x80) {
      if (b == 0x20 || (b >= 0x09 && b <= 0x0D)) {
        start++;
        continue;
      }
      break;
    }
    uint32_t cp;
    size_t len = em_utf8_next(bytes, start, &cp);
    if (!em_is_white_space(cp)) break;
    start += len;
  }
  while (end > start) {
    unsigned char b = bytes[end - 1];
    if (b < 0x80) {
      if (b == 0x20 || (b >= 0x09 && b <= 0x0D)) {
        end--;
        continue;
      }
      break;
    }
    size_t at = end - 1;
    while (at > start && (bytes[at] & 0xC0) == 0x80) at--;
    uint32_t cp;
    em_utf8_next(bytes, at, &cp);
    if (!em_is_white_space(cp)) break;
    end = at;
  }
  if (start == 0 && end == n) {
    em_dup(s);
    return s;
  }
  return em_str_from((const char *)bytes + start, end - start);
}

em_ref em_string_code_points(em_ref s) {
  em_list_builder b = {NULL, NULL};
  const unsigned char *bytes = (const unsigned char *)EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s);
  for (size_t i = 0; i < n;) {
    uint32_t cp;
    i += em_utf8_next(bytes, i, &cp);
    em_word w;
    w.i = (int32_t)cp;
    em_list_push(&b, w, false);
  }
  return b.head;
}

em_ref em_string_from_code_point(int32_t n) {
  if (n < 0 || n > 0x10FFFF || (n >= 0xD800 && n <= 0xDFFF)) return EM_NONE;
  char buf[4];
  size_t len = em_utf8_encode((uint32_t)n, buf);
  em_word w;
  w.p = em_str_from(buf, len);
  return em_some(w, true);
}

/* Copies `s`, replacing the bytes from `lo` to `hi` with themselves plus `delta`. Every other
 * byte, including each byte of a multi-byte UTF-8 sequence, is copied as it is, so the result has
 * the byte length of `s`. The bytes are written once, into one String. */
static em_ref em_ascii_case(em_ref s, unsigned char lo, unsigned char hi, int delta) {
  size_t n = EM_STR_LEN(s);
  const unsigned char *from = (const unsigned char *)EM_STR_BYTES(s);
  em_ref out = em_str_alloc(n);
  unsigned char *to = (unsigned char *)EM_STR_BYTES(out);
  for (size_t i = 0; i < n; i++) {
    unsigned char c = from[i];
    to[i] = (unsigned char)(c >= lo && c <= hi ? c + delta : c);
  }
  return out;
}

em_ref em_string_ascii_lower(em_ref s) { return em_ascii_case(s, 'A', 'Z', 'a' - 'A'); }

em_ref em_string_ascii_upper(em_ref s) { return em_ascii_case(s, 'a', 'z', 'A' - 'a'); }

/* ---- Bytes (`[api.std.bytes]`) ----
 *
 * A Bytes is a String object (slot 0 the length, then the bytes and a NUL that is not part of
 * them) whose bytes need not be UTF-8. Nothing changes one after it is made. */

em_ref em_bytes_from_list(em_ref xs) {
  size_t n = 0;
  for (em_ref p = xs; p != NULL; p = p->slots[1].p) {
    int32_t x = p->slots[0].i;
    if (x < 0 || x > 255) return EM_NONE;
    n++;
  }
  em_ref b = em_str_alloc(n);
  unsigned char *bytes = (unsigned char *)EM_STR_BYTES(b);
  size_t i = 0;
  for (em_ref p = xs; p != NULL; p = p->slots[1].p) bytes[i++] = (unsigned char)p->slots[0].i;
  em_word w;
  w.p = b;
  return em_some(w, true);
}

em_ref em_bytes_from_array(em_ref a) {
  size_t n = (size_t)a->slots[0].l;
  em_ref b = em_str_alloc(n);
  unsigned char *bytes = (unsigned char *)EM_STR_BYTES(b);
  /* The bits of every element: one outside 0 to 255 sets a bit above the low 8. */
  int32_t all = 0;
  for (size_t i = 0; i < n; i++) {
    int32_t x = a->slots[1 + i].i;
    all |= x;
    bytes[i] = (unsigned char)x;
  }
  if ((all & ~255) != 0) {
    em_drop(b);
    return EM_NONE;
  }
  em_word w;
  w.p = b;
  return em_some(w, true);
}

em_ref em_bytes_to_list(em_ref b) {
  em_list_builder out = {NULL, NULL};
  const unsigned char *bytes = (const unsigned char *)EM_STR_BYTES(b);
  size_t n = EM_STR_LEN(b);
  for (size_t i = 0; i < n; i++) {
    em_word w;
    w.i = bytes[i];
    em_list_push(&out, w, false);
  }
  return out.head;
}

em_ref em_bytes_get(em_ref b, int32_t index) {
  if (index < 0 || (size_t)index >= EM_STR_LEN(b)) return EM_NONE;
  em_word w;
  w.i = ((const unsigned char *)EM_STR_BYTES(b))[index];
  return em_some(w, false);
}

/* Both ends are clamped to 0 to the size; empty if `from` is not less than `to`. */
em_ref em_bytes_slice(em_ref b, int32_t from, int32_t to) {
  int64_t n = (int64_t)EM_STR_LEN(b);
  int64_t f = from < 0 ? 0 : from > n ? n : from;
  int64_t t = to < 0 ? 0 : to > n ? n : to;
  if (f == 0 && t == n) {
    em_dup(b);
    return b;
  }
  return em_str_from(EM_STR_BYTES(b) + f, f < t ? (size_t)(t - f) : 0);
}

em_ref em_bytes_concat(em_ref parts) {
  size_t total = 0;
  for (em_ref p = parts; p != NULL; p = p->slots[1].p) {
    total += EM_STR_LEN(p->slots[0].p);
  }
  em_ref out = em_str_alloc(total);
  char *dst = EM_STR_BYTES(out);
  for (em_ref p = parts; p != NULL; p = p->slots[1].p) {
    em_ref part = p->slots[0].p;
    size_t len = EM_STR_LEN(part);
    if (len > 0) {
      memcpy(dst, EM_STR_BYTES(part), len);
      dst += len;
    }
  }
  return out;
}

em_ref em_bytes_same(em_ref b) {
  em_dup(b);
  return b;
}

/* ---- Array (`[api.std.array]`) ----
 *
 * An EM_KIND_ARRAY object: slot 0 the length n, then the n elements, one after another in the
 * slots. An element is one `em_word`, or, in an array of a record or tuple that the emitter holds
 * by value (`em_a3` in `main.c`), the bytes of the value: `value_size` in the array's descriptor
 * says which. A value has no references, so `refs[0]` is 0 for such an array.
 *
 * The length macros and the word element reads a program's inner loops call once per element are
 * in `emela_runtime.h`, so that they are inline. The program never sees an array change:
 * `em_array_set` writes in place only into an array whose count is 1, which its caller has given
 * up (the Heap IR moves the last reference into the call). */

const em_desc em_desc_array_val = {EM_KIND_ARRAY, 0, 0, -1, "Array", NULL, em_refs_none};
const em_desc em_desc_array_ref = {EM_KIND_ARRAY, 0, 0, -1, "Array", NULL, em_refs_one};

#define EM_ARRAY_SIZE(a) ((size_t)(a)->hdr.desc->value_size)
#define EM_ARRAY_STRIDE(a) (EM_ARRAY_SIZE(a) != 0 ? EM_ARRAY_SIZE(a) : sizeof(em_word))

/* The bytes of element `i`. */
static void *em_array_at(em_ref a, int64_t i) {
  return (char *)&a->slots[1] + (size_t)i * EM_ARRAY_STRIDE(a);
}

static em_ref em_array_alloc(int64_t n, const em_desc *desc) {
  size_t stride = desc->value_size != 0 ? desc->value_size : sizeof(em_word);
  /* A stride is a multiple of the slot size, so the count is exact. */
  em_ref a = em_alloc(desc, 1 + (size_t)n * (stride / sizeof(em_word)));
  a->slots[0].l = n;
  return a;
}

/* A new array of the `n` elements from `from`, each reference owned once more. */
static em_ref em_array_copy(em_ref a, int64_t from, int64_t n) {
  bool ref = EM_ARRAY_REFS(a);
  em_ref out = em_array_alloc(n, a->hdr.desc);
  if (n > 0) memcpy(em_array_at(out, 0), em_array_at(a, from), (size_t)n * EM_ARRAY_STRIDE(a));
  if (ref) {
    for (int64_t i = 0; i < n; i++) em_dup(*(em_ref *)em_array_at(out, i));
  }
  return out;
}

/* A box of a value that the emitter holds by value: an object whose slots are the bytes of the
 * value, so that it can be passed where a reference is needed. */
em_ref em_box_value(const void *value, const em_desc *desc) {
  em_ref o = em_alloc(desc, desc->value_size / sizeof(em_word));
  memcpy(o->slots, value, desc->value_size);
  return o;
}

em_ref em_array_own_copy(em_ref a) {
  em_ref out = em_array_copy(a, 0, EM_ARRAY_LEN(a));
  em_drop(a);
  return out;
}

#ifdef EM_CHECK_ARRAYS
static void em_unproved(const char *what, em_ref a, int32_t index) {
  fprintf(stderr, "the compiler was wrong about a %s: position %" PRId32 ", size %" PRId64
          ", count %" PRIu32 "\n", what, index, EM_ARRAY_LEN(a), a->hdr.u.h.rc);
  abort();
}
int32_t em_proved_read(em_ref a, int32_t index) {
  if (index < 0 || index >= EM_ARRAY_LEN(a)) em_unproved("read", a, index);
  return index;
}
int32_t em_proved_bytes_read(em_ref b, int32_t index) {
  if (index < 0 || (size_t)index >= EM_STR_LEN(b)) em_unproved("bytes read", b, index);
  return index;
}
int32_t em_proved_write(em_ref a, int32_t index) {
  if (!em_array_owned_at(a, index)) em_unproved("write", a, index);
  return index;
}
#endif

em_ref em_array_from_list(em_ref xs, const em_desc *desc) {
  int64_t n = 0;
  for (em_ref p = xs; p != NULL; p = p->slots[1].p) n++;
  bool ref = desc->refs[0] != 0;
  size_t size = desc->value_size;
  em_ref a = em_array_alloc(n, desc);
  int64_t i = 0;
  for (em_ref p = xs; p != NULL; p = p->slots[1].p, i++) {
    if (size != 0) {
      memcpy(em_array_at(a, i), p->slots[0].p->slots, size);
    } else {
      a->slots[1 + i] = p->slots[0];
      if (ref) em_dup(p->slots[0].p);
    }
  }
  return a;
}

em_ref em_array_fill(em_word value, int32_t count, const em_desc *desc) {
  int64_t n = count > 0 ? count : 0;
  em_ref a = em_array_alloc(n, desc);
  for (int64_t i = 1; i <= n; i++) a->slots[i] = value;
  if (desc->refs[0] != 0) {
    for (int64_t i = 0; i < n; i++) em_dup(value.p);
  }
  return a;
}

/* A new array of `n` elements, uninitialized: what `$Array.map_range` fills. Its loop writes each
 * element before the next call; a defect from the mapped function stops the loop there, shortens
 * the array to the elements already written and releases it, so no uninitialized slot is ever
 * released. An element type with no representation writes nothing, and such an array has no
 * reference elements to drop (its descriptor's `refs[0]` is 0). No failure, suspension or
 * interruption point lies between the allocation and the last element, because `f` is pure. */
em_ref em_array_new(int64_t n, const em_desc *desc) { return em_array_alloc(n, desc); }

em_ref em_array_to_list(em_ref a) {
  bool ref = EM_ARRAY_REFS(a);
  em_ref list = NULL;
  for (int64_t i = EM_ARRAY_LEN(a); i >= 1; i--) {
    if (ref) em_dup(a->slots[i].p);
    list = em_cons(a->slots[i], ref, list);
  }
  return list;
}

em_ref em_array_get(em_ref a, int32_t index) {
  if (index < 0 || index >= EM_ARRAY_LEN(a)) return EM_NONE;
  bool ref = EM_ARRAY_REFS(a);
  if (ref) em_dup(a->slots[1 + index].p);
  return em_some(a->slots[1 + index], ref);
}

em_ref em_array_set(em_ref a, int32_t index, em_word value) {
  int64_t n = EM_ARRAY_LEN(a);
  if (index < 0 || index >= n) {
    char msg[96];
    snprintf(msg, sizeof msg, "Array.set was given position %" PRId32 " in an array of size %" PRId64,
             index, n);
    em_drop(a);
    em_raise_cstr(msg);
    return NULL;
  }
  bool ref = EM_ARRAY_REFS(a);
  em_ref out;
  if (a->hdr.u.h.rc == 1) {
    out = a;
    if (ref) em_drop(out->slots[1 + index].p);
  } else {
    out = em_array_copy(a, 0, n);
    if (ref) em_drop(out->slots[1 + index].p);
    em_drop(a);
  }
  if (ref) em_dup(value.p);
  out->slots[1 + index] = value;
  return out;
}

/* Both ends are clamped to 0 to the size; empty if `from` is not less than `to`. */
em_ref em_array_slice(em_ref a, int32_t from, int32_t to) {
  int64_t n = EM_ARRAY_LEN(a);
  int64_t f = from < 0 ? 0 : from > n ? n : from;
  int64_t t = to < 0 ? 0 : to > n ? n : to;
  return em_array_copy(a, f, f < t ? t - f : 0);
}

em_ref em_array_concat(em_ref parts, const em_desc *desc) {
  int64_t n = 0;
  for (em_ref p = parts; p != NULL; p = p->slots[1].p) n += EM_ARRAY_LEN(p->slots[0].p);
  bool ref = desc->refs[0] != 0;
  size_t size = desc->value_size;
  em_ref out = em_array_alloc(n, desc);
  int64_t at = 0;
  for (em_ref p = parts; p != NULL; p = p->slots[1].p) {
    em_ref part = p->slots[0].p;
    int64_t m = EM_ARRAY_LEN(part);
    if (m > 0) memcpy(em_array_at(out, at), em_array_at(part, 0), (size_t)m * EM_ARRAY_STRIDE(part));
    if (ref) {
      for (int64_t i = 0; i < m; i++) em_dup(*(em_ref *)em_array_at(out, at + i));
    }
    at += m;
  }
  return out;
}

/* ---- Arrays of values held by value ---- */

em_ref em_array_fill_agg(const void *value, int32_t count, const em_desc *desc) {
  int64_t n = count > 0 ? count : 0;
  em_ref a = em_array_alloc(n, desc);
  char *elems = em_array_at(a, 0);
  size_t size = desc->value_size;
  size_t end = (size_t)n * size;
  if (n > 0) memcpy(elems, value, size);
  /* The bytes written so far are copied behind themselves until the array is full. */
  for (size_t done = size; done < end; done *= 2) {
    memcpy(elems + done, elems, done < end - done ? done : end - done);
  }
  return a;
}

em_ref em_array_get_agg(em_ref a, int32_t index, const em_desc *elem) {
  if (index < 0 || index >= EM_ARRAY_LEN(a)) return EM_NONE;
  em_ref o = em_alloc(elem, elem->value_size / sizeof(em_word));
  memcpy(o->slots, em_array_at(a, index), elem->value_size);
  return em_some((em_word){.p = o}, true);
}

em_ref em_array_to_list_agg(em_ref a, const em_desc *elem) {
  em_ref list = NULL;
  for (int64_t i = EM_ARRAY_LEN(a); i >= 1; i--) {
    em_ref o = em_box_value(em_array_at(a, i - 1), elem);
    list = em_cons((em_word){.p = o}, true, list);
  }
  return list;
}

void em_array_get_or_agg(em_ref a, int32_t index, const void *d, void *out) {
  if (index < 0 || index >= EM_ARRAY_LEN(a)) {
    memcpy(out, d, EM_ARRAY_SIZE(a));
    return;
  }
  memcpy(out, em_array_at(a, index), EM_ARRAY_SIZE(a));
}

void em_array_load_unchecked_agg(em_ref a, int32_t index, void *out) {
  memcpy(out, em_array_at(a, index), EM_ARRAY_SIZE(a));
}

em_ref em_array_set_agg(em_ref a, int32_t index, const void *value) {
  int64_t n = EM_ARRAY_LEN(a);
  if (index < 0 || index >= n) {
    char msg[96];
    snprintf(msg, sizeof msg, "Array.set was given position %" PRId32 " in an array of size %" PRId64,
             index, n);
    em_drop(a);
    em_raise_cstr(msg);
    return NULL;
  }
  size_t size = EM_ARRAY_SIZE(a);
  em_ref out;
  if (a->hdr.u.h.rc == 1) {
    out = a;
  } else {
    out = em_array_copy(a, 0, n);
    em_drop(a);
  }
  memcpy(em_array_at(out, index), value, size);
  return out;
}

/* ---- Numbers ---- */

/* The decimal digits of `n`, after a `-` if `negative`, written from the last digit. Not
 * `snprintf`, which reads its format on every call: that was about half of the time of a loop that
 * builds short strings from numbers. */
static em_ref em_str_decimal(uint64_t n, bool negative) {
  /* 2^64 - 1 has 20 digits, and -2^63 has 19 and the sign. */
  char buf[20];
  size_t at = sizeof buf;
  do {
    buf[--at] = (char)('0' + n % 10);
    n /= 10;
  } while (n != 0);
  if (negative) buf[--at] = '-';
  return em_str_from(buf + at, sizeof buf - at);
}

/* The magnitude is taken without overflow, also of the smallest Int64. */
static em_ref em_str_signed(int64_t n) {
  return em_str_decimal(n < 0 ? 0 - (uint64_t)n : (uint64_t)n, n < 0);
}

em_ref em_int_to_string(int32_t n) { return em_str_signed(n); }

em_ref em_int64_to_string(int64_t n) { return em_str_signed(n); }

/* `Int.parse`: decimal digits with an optional sign, within the Int range. Short unsigned ASCII
 * integers (1..9 digits) are handled inline in `em_int_parse_i64`; everything else lands here. */
EM_COLD int64_t em_int_parse_i64_slow(em_ref s) {
  const char *p = EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s), i = 0;
  bool negative = false;
  if (i < n && (p[i] == '+' || p[i] == '-')) negative = p[i++] == '-';
  if (i == n) return INT64_MIN;
  size_t digits = n - i;
  if (EM_LIKELY(digits <= 9)) {
    uint32_t v = 0;
    for (; i < n; i++) {
      unsigned char d = (unsigned char)(p[i] - '0');
      if (EM_UNLIKELY(d > 9)) return INT64_MIN;
      v = v * 10u + d;
    }
    return negative ? -(int64_t)v : (int64_t)v;
  }
  int64_t v = 0;
  for (; i < n; i++) {
    unsigned char d = (unsigned char)(p[i] - '0');
    if (EM_UNLIKELY(d > 9)) return INT64_MIN;
    if (v <= 2147483648LL) v = v * 10 + d;
  }
  if (negative) v = -v;
  if (v < -2147483648LL || v > 2147483647LL) return INT64_MIN;
  return v;
}

em_ref em_int_parse(em_ref s) {
  int64_t v = em_int_parse_i64(s);
  if (v == INT64_MIN) return EM_NONE;
  em_word w;
  w.i = (int32_t)v;
  return em_some(w, false);
}

em_ref em_int_checked_add(int32_t a, int32_t b) {
  int64_t r = (int64_t)a + (int64_t)b;
  if (r < -2147483648LL || r > 2147483647LL) return EM_NONE;
  em_word w;
  w.i = (int32_t)r;
  return em_some(w, false);
}

em_ref em_int_checked_sub(int32_t a, int32_t b) {
  int64_t r = (int64_t)a - (int64_t)b;
  if (r < -2147483648LL || r > 2147483647LL) return EM_NONE;
  em_word w;
  w.i = (int32_t)r;
  return em_some(w, false);
}

static em_ref em_some_l(int64_t n) {
  em_word w;
  w.l = n;
  return em_some(w, false);
}

static em_ref em_some_i(int32_t n) {
  em_word w;
  w.i = n;
  return em_some(w, false);
}

em_ref em_int64_checked_add(int64_t a, int64_t b) {
  if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b)) return EM_NONE;
  return em_some_l(a + b);
}

em_ref em_int64_checked_sub(int64_t a, int64_t b) {
  if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b)) return EM_NONE;
  return em_some_l(a - b);
}

em_ref em_uint_to_string(int32_t n) { return em_str_decimal((uint32_t)n, false); }

em_ref em_uint64_to_string(int64_t n) { return em_str_decimal((uint64_t)n, false); }

/* Reads decimal digits with an optional leading `+` into `*out`, `false` if there are none, if
 * anything else is in `s`, or if the value is above `max`. */
static bool em_parse_unsigned(em_ref s, uint64_t max, uint64_t *out) {
  const char *p = EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s), i = 0;
  if (i < n && p[i] == '+') i++;
  if (i == n) return false;
  uint64_t v = 0;
  bool over = false;
  for (; i < n; i++) {
    if (p[i] < '0' || p[i] > '9') return false;
    unsigned d = (unsigned)(p[i] - '0');
    if (v > (max - d) / 10) over = true;
    else v = v * 10 + d;
  }
  if (over) return false;
  *out = v;
  return true;
}

em_ref em_uint_parse(em_ref s, uint32_t max) {
  uint64_t v;
  if (!em_parse_unsigned(s, max, &v)) return EM_NONE;
  return em_some_i((int32_t)(uint32_t)v);
}

em_ref em_uint64_parse(em_ref s) {
  uint64_t v;
  if (!em_parse_unsigned(s, UINT64_MAX, &v)) return EM_NONE;
  return em_some_l((int64_t)v);
}

em_ref em_int_in_range(int32_t n, int32_t lo, int32_t hi) {
  return n < lo || n > hi ? EM_NONE : em_some_i(n);
}

em_ref em_int64_to_uint_in_range(int64_t n, int64_t lo, int64_t hi) {
  return n < lo || n > hi ? EM_NONE : em_some_i((int32_t)(uint32_t)n);
}

em_ref em_int64_if_nonnegative(int64_t n) { return n < 0 ? EM_NONE : em_some_l(n); }

em_ref em_uint64_to_uint(int64_t n) {
  return (uint64_t)n > UINT32_MAX ? EM_NONE : em_some_i((int32_t)(uint32_t)(uint64_t)n);
}

em_ref em_uint8_checked_add(int32_t a, int32_t b) {
  int32_t r = a + b;
  return r > 255 ? EM_NONE : em_some_i(r);
}

em_ref em_uint_checked_add(int32_t a, int32_t b) {
  uint32_t r = (uint32_t)a + (uint32_t)b;
  return r < (uint32_t)a ? EM_NONE : em_some_i((int32_t)r);
}

/* Also UInt8's: its values are those of a UInt below 256. */
em_ref em_uint_checked_sub(int32_t a, int32_t b) {
  return (uint32_t)a < (uint32_t)b ? EM_NONE : em_some_i((int32_t)((uint32_t)a - (uint32_t)b));
}

em_ref em_uint64_checked_add(int64_t a, int64_t b) {
  uint64_t r = (uint64_t)a + (uint64_t)b;
  return r < (uint64_t)a ? EM_NONE : em_some_l((int64_t)r);
}

em_ref em_uint64_checked_sub(int64_t a, int64_t b) {
  return (uint64_t)a < (uint64_t)b ? EM_NONE
                                   : em_some_l((int64_t)((uint64_t)a - (uint64_t)b));
}

/* Writes the decimal `s` produced by `%.*e` with one added to its last mantissa digit, in a
 * form `strtod` reads back (the exponent is not padded). `digits` holds the at most 17 digits
 * a binary64 needs. A carry turns 9...9 into 1.000... and raises the exponent by one (9.9e+05
 * and one unit are 1.0e+06). `em_format_float` never reaches the carry: when the nearest
 * p-digit decimal is all 9s, the next one up (10^(e+1)) is no farther and is a candidate too. */
static void em_next_decimal(const char *s, char *out, size_t size) {
  const char *p = s;
  bool negative = *p == '-';
  if (negative) p++;
  char digits[24];
  int k = 0;
  while (*p != 'e') {
    if (*p != '.') digits[k++] = *p;
    p++;
  }
  int e = atoi(p + 1);
  int i = k - 1;
  while (i >= 0 && digits[i] == '9') {
    digits[i] = '0';
    i--;
  }
  if (i < 0) {
    digits[0] = '1';
    e++;
  } else {
    digits[i]++;
  }
  digits[k] = '\0';
  if (k == 1) {
    snprintf(out, size, "%s%ce%c%d", negative ? "-" : "", digits[0], e < 0 ? '-' : '+',
             e < 0 ? -e : e);
  } else {
    snprintf(out, size, "%s%c.%se%c%d", negative ? "-" : "", digits[0], digits + 1,
             e < 0 ? '-' : '+', e < 0 ? -e : e);
  }
}

/* Makes "C" the locale of this thread and returns the one it replaces, to be given back with
 * `uselocale`. `snprintf` and `strtod` write and read the decimal point of the locale, which host
 * code may have changed with `setlocale`; the text of a Float always has `.` (spec 10.6). */
static locale_t em_use_c_locale(void) {
  static locale_t c = (locale_t)0;
  if (c == (locale_t)0) {
    c = newlocale(LC_ALL_MASK, "C", (locale_t)0);
    if (c == (locale_t)0) em_out_of_memory();
  }
  return uselocale(c);
}

/* JS `Number.prototype.toString` (the shortest digits that read back as the same number), with
 * `.0` added to a finite integral value (`[trait.builtin]`). For a precision p, `%.*e` writes the
 * nearest p-digit decimal, but that is not always the shortest round-tripping one. At a power
 * of two x the rounding interval reaches half an ulp above x and only a quarter of an ulp
 * below, so the nearest p-digit decimal can sit just below x while the p-digit decimal one
 * unit up lies inside. That asymmetry exists only at a normal power of two: elsewhere the
 * interval is symmetric, and a nearest candidate outside it has both neighbours outside. Each
 * precision therefore tests the nearest candidate first and then, at a normal power of two,
 * its upward neighbour; testing the nearest first also keeps the tie-break on the closest
 * value.
 *
 * The precisions start at 15 for a normal number. A decimal that reads back as x is at most half
 * an ulp away, 2^-53 of x, and neighbouring 15-digit decimals are at least 10^-15 of x apart. So
 * a decimal of 15 digits or fewer that reads back as x is the nearest 15-digit one, and the
 * zeros at its end are removed below. A subnormal has fewer bits, so it starts at 1. */
static void em_format_float(double x, char *out, size_t size) {
  if (isnan(x)) {
    snprintf(out, size, "NaN");
    return;
  }
  if (isinf(x)) {
    snprintf(out, size, x > 0 ? "Infinity" : "-Infinity");
    return;
  }
  if (x == 0) {
    snprintf(out, size, "0.0");
    return;
  }
  unsigned long long bits;
  memcpy(&bits, &x, sizeof bits);
  bool normal = ((bits >> 52) & 0x7ff) != 0;
  bool power_of_two = (bits & ((1ULL << 52) - 1)) == 0 && normal;
  char buf[40], up[40];
  locale_t locale = em_use_c_locale();
  for (int p = normal ? 15 : 1; p <= 17; p++) {
    snprintf(buf, sizeof buf, "%.*e", p - 1, x);
    if (strtod(buf, NULL) == x) break;
    if (!power_of_two) continue;
    em_next_decimal(buf, up, sizeof up);
    if (strtod(up, NULL) == x) {
      memcpy(buf, up, sizeof up);
      break;
    }
  }
  uselocale(locale);
  /* buf is `[-]d[.ddd]e(+|-)xx`. */
  const char *q = buf;
  bool negative = *q == '-';
  if (negative) q++;
  char digits[24];
  int k = 0;
  while (*q != 'e') {
    if (*q != '.') digits[k++] = *q;
    q++;
  }
  while (k > 1 && digits[k - 1] == '0') k--;
  digits[k] = '\0';
  int n = atoi(q + 1) + 1; /* The position of the decimal point. */
  char *o = out;
  size_t left = size;
#define EM_PUT(...)                                  \
  do {                                               \
    int w_ = snprintf(o, left, __VA_ARGS__);         \
    if (w_ > 0 && (size_t)w_ < left) {               \
      o += w_;                                       \
      left -= (size_t)w_;                            \
    }                                                \
  } while (0)
  if (negative) EM_PUT("-");
  if (k <= n && n <= 21) {
    EM_PUT("%s", digits);
    for (int i = k; i < n; i++) EM_PUT("0");
    EM_PUT(".0");
  } else if (0 < n && n <= 21) {
    EM_PUT("%.*s.%s", n, digits, digits + n);
  } else if (-6 < n && n <= 0) {
    EM_PUT("0.");
    for (int i = n; i < 0; i++) EM_PUT("0");
    EM_PUT("%s", digits);
  } else {
    int e = n - 1;
    if (k == 1) {
      EM_PUT("%c", digits[0]);
    } else {
      EM_PUT("%c.%s", digits[0], digits + 1);
    }
    EM_PUT("e%c%d", e < 0 ? '-' : '+', e < 0 ? -e : e);
  }
#undef EM_PUT
}

em_ref em_float_to_string(double x) {
  char buf[64];
  em_format_float(x, buf, sizeof buf);
  return em_str_cstr(buf);
}

static bool em_digits(const char *p, size_t n, size_t *i) {
  size_t start = *i;
  while (*i < n && p[*i] >= '0' && p[*i] <= '9') (*i)++;
  return *i > start;
}

/* `Float.parse`: the forms `Float.to_string` writes. */
em_ref em_float_parse(em_ref s) {
  const char *p = EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s), i = 0;
  bool ok;
  if (n == 3 && memcmp(p, "NaN", 3) == 0) {
    ok = true;
  } else {
    if (i < n && (p[i] == '+' || p[i] == '-')) i++;
    if (n - i == 8 && memcmp(p + i, "Infinity", 8) == 0) {
      ok = true;
    } else {
      ok = em_digits(p, n, &i);
      if (ok && i < n && p[i] == '.') {
        i++;
        ok = em_digits(p, n, &i);
      }
      if (ok && i < n && (p[i] == 'e' || p[i] == 'E')) {
        i++;
        if (i < n && (p[i] == '+' || p[i] == '-')) i++;
        ok = em_digits(p, n, &i);
      }
      ok = ok && i == n;
    }
  }
  if (!ok) return EM_NONE;
  em_word w;
  locale_t locale = em_use_c_locale();
  w.f = strtod(p, NULL);
  uselocale(locale);
  return em_some(w, false);
}

static int32_t em_float_to_int(double x, double r) {
  if (!(r >= -2147483648.0 && r <= 2147483647.0)) {
    char buf[64], msg[96];
    em_format_float(x, buf, sizeof buf);
    snprintf(msg, sizeof msg, "cannot convert %s to Int", buf);
    em_raise_cstr(msg);
    return 0;
  }
  return (int32_t)r;
}

int32_t em_float_to_int_defect(double x) { return em_float_to_int(x, NAN); }
int32_t em_float_ceil(double x) { return em_float_to_int(x, ceil(x)); }
/* 0.5 rounds away from zero (`[target.number]`). */
int32_t em_float_round(double x) { return em_float_to_int(x, round(x)); }
int32_t em_float_truncate(double x) { return em_float_to_int(x, trunc(x)); }

double em_fmod(double a, double b) { return fmod(a, b); }

static bool em_shift_ok(int32_t by) {
  if (by >= 0) return true;
  char msg[48];
  snprintf(msg, sizeof msg, "negative shift amount: %" PRId32, by);
  em_raise_cstr(msg);
  return false;
}

int32_t em_ishl(int32_t a, int32_t by) {
  if (!em_shift_ok(by)) return 0;
  return by >= 32 ? 0 : (int32_t)((uint32_t)a << by);
}

int32_t em_ishr(int32_t a, int32_t by) {
  if (!em_shift_ok(by)) return 0;
  return a >> (by > 31 ? 31 : by);
}

int32_t em_iushr(int32_t a, int32_t by) {
  if (!em_shift_ok(by)) return 0;
  return by >= 32 ? 0 : (int32_t)((uint32_t)a >> by);
}

int64_t em_lshl(int64_t a, int32_t by) {
  if (!em_shift_ok(by)) return 0;
  return by >= 64 ? 0 : (int64_t)((uint64_t)a << by);
}

int64_t em_lshr(int64_t a, int32_t by) {
  if (!em_shift_ok(by)) return 0;
  return a >> (by > 63 ? 63 : by);
}

int64_t em_lushr(int64_t a, int32_t by) {
  if (!em_shift_ok(by)) return 0;
  return by >= 64 ? 0 : (int64_t)((uint64_t)a >> by);
}

/* ---- Showing ---- */

/* A string as written in source (`[trait.builtin]`): `"`, `\`, `#` before `{`, and control
 * characters are escaped as the JS runtime's `$showString` does. */
em_ref em_show_string(em_ref s) {
  em_buf b = {NULL, 0, 0};
  const char *p = EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s);
  em_buf_put(&b, "\"", 1);
  for (size_t i = 0; i < n; i++) {
    unsigned char c = (unsigned char)p[i];
    switch (c) {
      case '"':
        em_buf_puts(&b, "\\\"");
        break;
      case '\\':
        em_buf_puts(&b, "\\\\");
        break;
      case '#':
        em_buf_puts(&b, i + 1 < n && p[i + 1] == '{' ? "\\#" : "#");
        break;
      case '\n':
        em_buf_puts(&b, "\\n");
        break;
      case '\t':
        em_buf_puts(&b, "\\t");
        break;
      case '\r':
        em_buf_puts(&b, "\\r");
        break;
      default:
        if (c < 0x20 || c == 0x7F) {
          char esc[16];
          snprintf(esc, sizeof esc, "\\u{%x}", c);
          em_buf_puts(&b, esc);
        } else {
          em_buf_put(&b, (const char *)&p[i], 1);
        }
    }
  }
  em_buf_put(&b, "\"", 1);
  return em_buf_finish(&b);
}

void em_debug_print(em_ref s) {
  em_write_stderr(EM_STR_BYTES(s), EM_STR_LEN(s), true);
}

/* ---- Defects ---- */

/* The pending defect is an object of `em_desc_defect` or, for an interruption, of
 * `em_desc_interrupted`. It is one object from where it is raised until the program ends with it, so
 * a note, or what the scheduler notes about it (`em_kernel_marks`), is seen wherever it goes. */
enum {
  /* The message, a String. */
  EM_DEFECT_MESSAGE,
  /* What the scheduler notes about it, or NULL. */
  EM_DEFECT_MARKS,
  /* The location of a failed assert (`[test.assert]`), a static String, or NULL. */
  EM_DEFECT_LOCATION,
  /* Whether it is a const's reference to itself (`[data.const]`). */
  EM_DEFECT_SELF_REFERENCE,
  EM_DEFECT_SLOTS,
};

static const uint8_t em_refs_defect[EM_DEFECT_SLOTS] = {1, 1, 0, 0};
static const em_desc em_desc_defect = {EM_KIND_FIELDS, EM_DEFECT_SLOTS, 0, -1, "defect", NULL,
                                       em_refs_defect, 0, NULL};
/* A continuation unwound as interrupted (`[task.interrupt]`), without a message. It unwinds like
 * a defect, but `Exit.attempt` does not catch it. */
static const em_desc em_desc_interrupted = {EM_KIND_FIELDS, EM_DEFECT_SLOTS, 0, -1, "interrupted",
                                            NULL, em_refs_defect, 0, NULL};

static bool em_is_interrupted(em_ref d) { return d != NULL && d->hdr.desc == &em_desc_interrupted; }

/* Takes `message`. */
static em_ref em_defect_new(const em_desc *desc, em_ref message, em_ref location) {
  em_ref d = em_alloc(desc, EM_DEFECT_SLOTS);
  d->slots[EM_DEFECT_MESSAGE].p = message;
  d->slots[EM_DEFECT_MARKS].p = NULL;
  d->slots[EM_DEFECT_LOCATION].p = location;
  d->slots[EM_DEFECT_SELF_REFERENCE].l = 0;
  return d;
}

static em_ref em_interrupted_new(void) { return em_defect_new(&em_desc_interrupted, NULL, NULL); }

/* The message of the defect `d`, not counted once more. */
static em_ref em_defect_message(em_ref d) { return d->slots[EM_DEFECT_MESSAGE].p; }

/* Replaces the message with `prefix`, the message, `middle` and `rest` (NULL for nothing). */
static void em_defect_extend(em_ref d, const char *prefix, const char *middle, em_ref rest) {
  em_ref message = em_defect_message(d);
  em_buf b = {NULL, 0, 0};
  em_buf_puts(&b, prefix);
  em_buf_put(&b, EM_STR_BYTES(message), EM_STR_LEN(message));
  em_buf_puts(&b, middle);
  if (rest != NULL) em_buf_put(&b, EM_STR_BYTES(rest), EM_STR_LEN(rest));
  d->slots[EM_DEFECT_MESSAGE].p = em_buf_finish(&b);
  em_drop(message);
}

/* Makes `d` (taken) the pending defect. None is pending: a cleanup runs without one. */
static void em_throw(em_ref d) {
  em_drop(em_defect);
  em_defect = d;
}

/* Takes `message`. */
static void em_raise_take(em_ref message) {
  em_throw(em_defect_new(&em_desc_defect, message, NULL));
}

void em_raise(em_ref message) {
  em_dup(message);
  em_raise_take(message);
}

void em_raise_at(em_ref message, em_ref at) {
  em_dup(message);
  em_throw(em_defect_new(&em_desc_defect, message, at));
}

void em_raise_cstr(const char *message) { em_raise_take(em_str_cstr(message)); }

em_ref em_defect_take(void) {
  em_ref d = em_defect;
  em_defect = NULL;
  return d != NULL ? d : em_defect_new(&em_desc_defect, em_str_cstr(""), NULL);
}

void em_defect_resume(em_ref d) { em_throw(d); }

_Noreturn void em_unreachable(void) {
  fflush(stdout);
  fputs("emela: internal error: reached unreachable code\n", stderr);
  abort();
}

/* ---- Constants ---- */

bool em_const_enter_slow(em_const *c, em_word *out) {
  out->l = 0;
  switch (c->state) {
    case 2:
      *out = c->value;
      if (c->ref) em_dup(c->value.p);
      return false;
    case 3:
      em_dup(em_defect_message(c->defect));
      em_throw(em_defect_new(&em_desc_defect, em_defect_message(c->defect),
                             c->defect->slots[EM_DEFECT_LOCATION].p));
      return false;
    case 1: {
      char msg[256];
      snprintf(msg, sizeof msg, "const %s refers to itself while being evaluated", c->name);
      em_raise_cstr(msg);
      em_defect->slots[EM_DEFECT_SELF_REFERENCE].i = 1;
      return false;
    }
    default:
      c->state = 1;
      return true;
  }
}

void em_const_leave(em_const *c, em_word value) {
  if (em_defect == NULL) {
    c->value = value;
    if (c->ref) em_dup(value.p);
    c->state = 2;
    return;
  }
  if (em_is_interrupted(em_defect) || em_defect->slots[EM_DEFECT_SELF_REFERENCE].i != 0) {
    c->state = 0;
    return;
  }
  char prefix[256];
  snprintf(prefix, sizeof prefix, "while evaluating const %s: ", c->name);
  em_defect_extend(em_defect, prefix, "", NULL);
  /* The remembered defect is not the raised one, which may get notes. */
  em_ref message = em_defect_message(em_defect);
  em_dup(message);
  c->defect = em_defect_new(&em_desc_defect, message, em_defect->slots[EM_DEFECT_LOCATION].p);
  c->state = 3;
}

void em_const_release(em_const *c) {
  if (c->state == 2 && c->ref) em_drop(c->value.p);
  em_drop(c->defect);
  c->defect = NULL;
  c->state = 0;
}

/* ---- Evidence tables ---- */

em_ref em_ev_new(em_ref base, int64_t n) {
  int64_t len = base == NULL ? 0 : base->slots[0].l;
  if (len + n == 0) {
    /* An empty table is one static object; consuming `base` drops nothing, since it is static
     * (a count of 0) or empty too. */
    em_drop(base);
    return EM_EMPTY_EVIDENCE;
  }
  em_ref ev = em_alloc(&em_desc_evidence, (size_t)(1 + 2 * (len + n)));
  ev->slots[0].l = len + n;
  for (int64_t k = 0; k < len; k++) {
    ev->slots[1 + 2 * k] = base->slots[1 + 2 * k];
    ev->slots[2 + 2 * k] = base->slots[2 + 2 * k];
    em_dup(ev->slots[2 + 2 * k].p);
  }
  for (int64_t k = len; k < len + n; k++) {
    ev->slots[1 + 2 * k].i = -1;
    ev->slots[2 + 2 * k].p = NULL;
  }
  em_drop(base);
  return ev;
}

em_ref em_ev_lookup(em_ref ev, int32_t effect) {
  if (ev != NULL) {
    for (int64_t k = ev->slots[0].l - 1; k >= 0; k--) {
      if (ev->slots[1 + 2 * k].i == effect) return ev->slots[2 + 2 * k].p;
    }
  }
  em_unreachable();
}

/* ---- The host boundary ---- */

const char *em_cstr(em_ref s) {
  const char *bytes = EM_STR_BYTES(s);
  if (memchr(bytes, 0, EM_STR_LEN(s)) != NULL) {
    em_raise_cstr("a string passed to C contains U+0000");
    return NULL;
  }
  return bytes;
}

/* The string that a bundled host function is about to return, and its length in bytes (see
 * `em_host_string_length`). */
static const char *em_sized_string = NULL;
static size_t em_sized_length = 0;

/* For the bundled `std/process.c`: the string `s` that the host function returns next has `n`
 * bytes, which may include U+0000 (standard input is read as is, `[api.std.process]`). Called
 * right before returning `s`, so that the conversion of that return value reads `n` bytes instead
 * of stopping at the first NUL. Not part of `emela.h`: the public form of a String returned by C
 * stays NUL-terminated (`[ext.boundary]`). */
void em_host_string_length(const char *s, size_t n) {
  em_sized_string = s;
  em_sized_length = n;
}

em_ref em_from_host_string(char *s, const char *function) {
  if (s == NULL) {
    em_sized_string = NULL;
    char msg[256];
    snprintf(msg, sizeof msg, "external function `%s` returned NULL", function);
    em_raise_cstr(msg);
    return NULL;
  }
  const unsigned char *p = (const unsigned char *)s;
  size_t n = s == em_sized_string ? em_sized_length : strlen(s);
  em_sized_string = NULL;
  em_buf b = {NULL, 0, 0};
  for (size_t i = 0; i < n;) {
    size_t bad = 0, len = em_utf8_valid(p, n, i, &bad);
    if (len > 0) {
      em_buf_put(&b, s + i, len);
      i += len;
    } else {
      em_buf_puts(&b, "\xEF\xBF\xBD");
      i += bad;
    }
  }
  free(s);
  return em_buf_finish(&b);
}

/* A Bytes is an EM_KIND_STRING object, so a host function gets its own bytes, without a copy. */
const uint8_t *em_bytes_data(em_ref b) { return (const uint8_t *)EM_STR_BYTES(b); }

size_t em_bytes_len(em_ref b) { return EM_STR_LEN(b); }

/* The defect of bytes that cannot become a Bytes (`[ext.boundary]`, `[target.native.export]`):
 * `who` is `external function` or `exported function`, `what` the rest of the message. */
static void em_bytes_defect(const char *who, const char *function, const char *what) {
  char msg[512];
  snprintf(msg, sizeof msg, "%s `%s` %s", who, function, what);
  em_raise_cstr(msg);
}

/* The largest number of bytes of a Bytes (its size is an Int). */
#define EM_BYTES_MAX ((size_t)INT32_MAX)

em_ref em_from_host_bytes(em_bytes r, const char *function) {
  if (r.data == NULL && r.len > 0) {
    em_bytes_defect("external function", function, "returned NULL");
    return NULL;
  }
  if (r.len > EM_BYTES_MAX) {
    free(r.data);
    em_bytes_defect("external function", function, "returned more bytes than a Bytes can hold");
    return NULL;
  }
  em_ref b = em_str_from(r.data == NULL ? "" : (const char *)r.data, r.len);
  free(r.data);
  return b;
}

/* ---- Suspension (`[dyn.suspend]`) ----
 *
 * The rules of tasks, interruptions and exhaustion are in the scheduler written in Emela
 * (`Rootstock.Scheduler`), whose functions the program gives in `em_sched`. What it needs of the
 * target is here (`Rootstock.Kernel`): code that can stop, the state of the running launch, causes
 * with what is noted about them, and the operations of the host.
 *
 * Code that stopped is a list of frames (see the header). A stop starts at `em_kernel_stop`, which
 * sets `em_suspending`; the frames bubble up to `em_kernel_run_code`, which keeps them in the code
 * object until it runs that code again. A continuation that is dropped releases what its frames
 * hold. */

enum { EM_VALUE = 0, EM_FAIL = 1, EM_THROW = 2 };

/* What a continuation goes on with, or how code ended: a value, a failure (the error) or a defect or
 * interruption. `ref`: the value is a reference the input owns. */
typedef struct em_input {
  int32_t mode;
  bool ref;
  em_word value;
} em_input;

static em_input em_in_value(em_word w, bool ref) {
  em_input in = {EM_VALUE, ref, w};
  return in;
}

static em_input em_in_ref(int32_t mode, em_ref p) {
  em_input in = {mode, true, {.p = p}};
  return in;
}

/* A defect with the message `message` (taken). */
static em_input em_in_defect(em_ref message) {
  return em_in_ref(EM_THROW, em_defect_new(&em_desc_defect, message, NULL));
}

static em_word em_zero(void) {
  em_word w;
  w.l = 0;
  return w;
}

static void em_input_drop(em_input in) {
  if (in.ref) em_drop(in.value.p);
}

/* The input after a call returned `w`: the pending defect or failure, taken, or the value. */
static em_input em_input_taken(em_word w, bool ref) {
  if (em_defect != NULL) {
    em_ref d = em_defect;
    em_defect = NULL;
    return em_in_ref(EM_THROW, d);
  }
  if (em_failure != NULL) {
    em_ref e = em_failure;
    em_failure = NULL;
    return em_in_ref(EM_FAIL, e);
  }
  return em_in_value(w, ref);
}

/* Makes the input the result of the current call: the value returned, or a pending slot. */
static em_word em_input_put(em_input in) {
  switch (in.mode) {
    case EM_FAIL:
      em_failure = in.value.p;
      return em_zero();
    case EM_THROW:
      em_defect = in.value.p;
      return em_zero();
    default:
      return in.value;
  }
}

/* Runtime structures not reachable as Emela values are counted as live allocations too. */
static void *em_rt_alloc(size_t size) {
  void *p = calloc(1, size);
  if (p == NULL) em_out_of_memory();
  em_live++;
  return p;
}

static void em_rt_free(void *p) {
  free(p);
  em_live--;
}

typedef struct em_vec {
  void **items;
  size_t len;
  size_t cap;
} em_vec;

static void em_vec_push(em_vec *v, void *x) {
  if (v->len == v->cap) {
    size_t cap = v->cap == 0 ? 4 : v->cap * 2;
    void **items = realloc(v->items, cap * sizeof(void *));
    if (items == NULL) em_out_of_memory();
    v->items = items;
    v->cap = cap;
  }
  v->items[v->len++] = x;
}

static void em_vec_free(em_vec *v) {
  free(v->items);
  v->items = NULL;
  v->len = v->cap = 0;
}

/* Calls the closure `f` with no arguments, returning a value of `repr`. */
static em_word em_call0(em_ref f, int32_t repr) {
  em_fnptr fn = em_closure_fn(f);
  em_word w = em_zero();
  switch (repr) {
    case EM_REPR_I32:
      w.i = ((int32_t (*)(em_ref))fn)(f);
      break;
    case EM_REPR_I64:
      w.l = ((int64_t (*)(em_ref))fn)(f);
      break;
    case EM_REPR_F64:
      w.f = ((double (*)(em_ref))fn)(f);
      break;
    case EM_REPR_REF:
      w.p = ((em_ref (*)(em_ref))fn)(f);
      break;
    default:
      ((void (*)(em_ref))fn)(f);
      break;
  }
  return w;
}

bool em_suspending = false;
static em_ref em_susp_head = NULL, em_susp_tail = NULL;

em_ref em_frame_new(const em_desc *desc, em_resume_fn resume, int32_t state, size_t nsaved) {
  em_ref fr = em_alloc(desc, 3 + nsaved);
  fr->slots[0].fn = (em_fnptr)resume;
  fr->slots[1].l = 0;
  fr->slots[1].i = state;
  fr->slots[2].p = NULL;
  return fr;
}

void em_frame_push(em_ref fr) {
  fr->slots[2].p = NULL;
  if (em_susp_tail == NULL) {
    em_susp_head = fr;
  } else {
    em_susp_tail->slots[2].p = fr;
  }
  em_susp_tail = fr;
}

void em_frame_free(em_ref fr) {
  em_release_block(fr);
  em_live--;
}

/* Takes the frames that bubbled up, innermost first, with `rest` around them. */
static em_ref em_take_suspension(em_ref rest) {
  em_ref chain = rest;
  if (em_susp_tail != NULL) {
    em_susp_tail->slots[2].p = rest;
    chain = em_susp_head;
  }
  em_suspending = false;
  em_susp_head = em_susp_tail = NULL;
  return chain;
}

/* Code: slot 0 the function that starts it, or NULL once it began; slot 1 the frames where it
 * stopped, or NULL. */
static const uint8_t em_refs_code[2] = {1, 1};
static const em_desc em_desc_code = {EM_KIND_FIELDS, 2, 0, -1, "Code", NULL, em_refs_code, 0, NULL};

em_ref em_kernel_code(em_ref run) {
  em_ref code = em_alloc(&em_desc_code, 2);
  em_dup(run);
  code->slots[0].p = run;
  code->slots[1].p = NULL;
  return code;
}

void em_kernel_run_code(em_ref code) {
  em_ref run = code->slots[0].p, chain = code->slots[1].p;
  code->slots[0].p = code->slots[1].p = NULL;
  if (run != NULL) {
    em_call0(run, EM_REPR_VOID);
    em_drop(run);
    if (em_suspending) code->slots[1].p = em_take_suspension(NULL);
    return;
  }
  em_input in = em_in_value(em_zero(), false);
  while (chain != NULL) {
    em_ref fr = chain;
    chain = fr->slots[2].p;
    fr->slots[2].p = NULL;
    em_word out = ((em_resume_fn)fr->slots[0].fn)(fr, em_input_put(in));
    if (em_suspending) {
      code->slots[1].p = em_take_suspension(chain);
      return;
    }
    in = em_input_taken(out, false);
  }
}

void em_kernel_stop(void) {
  em_suspending = true;
  em_susp_head = em_susp_tail = NULL;
}

/* The state of the running launch (`Scheduler.Launch`), or NULL. */
static em_ref em_state = NULL;

em_ref em_kernel_launch(em_ref make) {
  if (em_state == NULL) em_state = em_call0(make, EM_REPR_REF).p;
  em_dup(em_state);
  return em_state;
}

void em_kernel_enter(em_ref state) {
  em_ref old = em_state;
  em_dup(state);
  em_state = state;
  em_drop(old);
}

/* The functions to call after a turn of the event loop (`em_run`). */
static em_vec em_laters = {NULL, 0, 0};
/* How many were taken from its start so far. */
static uint64_t em_laters_taken = 0;

void em_kernel_later(em_ref f) {
  em_dup(f);
  em_vec_push(&em_laters, f);
}

/* ---- Causes and Exit ---- */

/* A `Cause[E]`: slot 0 the kind (CauseKind's tag), slot 1 the error (Fail) or the defect (Die). An
 * interruption is a third kind, which only the scheduler sees and which is never a value of
 * `CauseKind` (an interruption is not a cause, `[task.cause]`). */
enum { EM_CAUSE_FAIL = 0, EM_CAUSE_DIE = 1, EM_CAUSE_INTERRUPT = 2 };

static const uint8_t em_refs_cause[2] = {0, 1};
static const em_desc em_desc_cause = {EM_KIND_FIELDS, 2, 0, -1, "Cause", NULL, em_refs_cause,
                                      0, NULL};
/* `Exit`: `Success(A)` is 0, `Failure(Cause[E])` is 1. */
static const em_desc em_desc_success_val = {EM_KIND_FIELDS, 1, 0, -1, "Success", NULL,
                                            em_refs_none, 0, NULL};
static const em_desc em_desc_success_ref = {EM_KIND_FIELDS, 1, 0, -1, "Success", NULL,
                                            em_refs_one, 0, NULL};
static const em_desc em_desc_failure = {EM_KIND_FIELDS, 1, 1, -1, "Failure", NULL, em_refs_one,
                                        0, NULL};

/* Takes `value`, the error or the defect. */
static em_ref em_cause_new(int32_t kind, em_ref value) {
  em_ref c = em_alloc(&em_desc_cause, 2);
  c->slots[0].l = 0;
  c->slots[0].i = kind;
  c->slots[1].p = value;
  return c;
}

/* The cause of the defect or the interruption `d` (taken). */
static em_ref em_cause_of(em_ref d) {
  return em_cause_new(em_is_interrupted(d) ? EM_CAUSE_INTERRUPT : EM_CAUSE_DIE, d);
}

static em_ref em_exit_new(int32_t tag, em_word value, bool ref) {
  em_ref o = em_alloc(tag == 0 ? (ref ? &em_desc_success_ref : &em_desc_success_val)
                               : &em_desc_failure,
                      1);
  o->slots[0] = value;
  return o;
}

/* Notes of later failures shown after a failure (`[task.group]`): the error values they belong to,
 * and the lines, for the rest of the run. JS keeps them in the `$Fail` wrapper, which C does
 * not have. */
static em_vec em_note_errors;
static em_vec em_note_lines;

static em_ref em_notes_of(em_ref error) {
  for (size_t i = 0; i < em_note_errors.len; i++) {
    if (em_note_errors.items[i] == error) return em_note_lines.items[i];
  }
  return NULL;
}

/* Another object for the error `e`, with the lines noted about it. Takes both. */
static em_ref em_noted(em_ref e, em_ref lines) {
  const em_desc *d = e->hdr.desc;
  em_ref copy = em_alloc(d, d->nfields);
  for (uint32_t i = 0; i < d->nfields; i++) {
    copy->slots[i] = e->slots[i];
    if (d->refs[i]) em_dup(copy->slots[i].p);
  }
  em_drop(e);
  em_dup(copy);
  em_vec_push(&em_note_errors, copy);
  em_vec_push(&em_note_lines, lines);
  return copy;
}

/* Adds the note to the error in `*slot`. The notes stay with this failure, so the error is replaced by
 * another object if another failure may have the same one: the program may fail with the same value
 * again, and `em_kernel_copy` gives the error of a cause to another. */
static void em_notes_add(em_ref *slot, em_ref note) {
  em_ref e = *slot;
  for (size_t i = 0; i < em_note_errors.len; i++) {
    if (em_note_errors.items[i] == e) {
      em_ref old = em_note_lines.items[i];
      em_buf b = {NULL, 0, 0};
      em_buf_put(&b, EM_STR_BYTES(old), EM_STR_LEN(old));
      em_buf_puts(&b, "\n");
      em_buf_put(&b, EM_STR_BYTES(note), EM_STR_LEN(note));
      em_ref lines = em_buf_finish(&b);
      if (e->hdr.u.h.rc == 2) {
        /* Only `*slot` and the table have it. */
        em_note_lines.items[i] = lines;
        em_drop(old);
      } else {
        *slot = em_noted(e, lines);
      }
      return;
    }
  }
  em_dup(note);
  *slot = em_noted(e, note);
}

static void em_notes_clear(void) {
  for (size_t i = 0; i < em_note_errors.len; i++) {
    em_drop(em_note_errors.items[i]);
    em_drop(em_note_lines.items[i]);
  }
  em_vec_free(&em_note_errors);
  em_vec_free(&em_note_lines);
}

/* `error: NotFound(id: 1)` without the prefix, with its notes; consumes `e`. NULL when it cannot
 * be shown. */
static em_ref em_show_failure(em_ref e) {
  em_ref notes = em_notes_of(e);
  if (notes != NULL) em_dup(notes);
  em_ref (*show)(em_ref) = e->hdr.desc->show;
  em_ref s = NULL;
  if (show != NULL) {
    s = show(e);
    if (em_defect != NULL) {
      em_drop(s);
      s = NULL;
    }
  } else {
    em_drop(e);
  }
  if (notes == NULL) return s;
  em_buf b = {NULL, 0, 0};
  if (s != NULL) em_buf_put(&b, EM_STR_BYTES(s), EM_STR_LEN(s));
  em_buf_puts(&b, "\n");
  em_buf_put(&b, EM_STR_BYTES(notes), EM_STR_LEN(notes));
  em_drop(s);
  em_drop(notes);
  return em_buf_finish(&b);
}

/* NULL when the `show` of the error raised a defect, which stays pending for the caller. */
em_ref em_cause_to_string(em_ref c) {
  em_buf b = {NULL, 0, 0};
  em_ref v = c->slots[1].p;
  if (c->slots[0].i == EM_CAUSE_FAIL) {
    em_dup(v);
    em_ref shown = em_show_failure(v);
    if (em_defect != NULL) {
      em_drop(shown);
      return NULL;
    }
    em_buf_puts(&b, "error: ");
    if (shown != NULL) em_buf_put(&b, EM_STR_BYTES(shown), EM_STR_LEN(shown));
    em_drop(shown);
  } else {
    em_ref message = em_defect_message(v);
    em_buf_puts(&b, "defect: ");
    em_buf_put(&b, EM_STR_BYTES(message), EM_STR_LEN(message));
  }
  return em_buf_finish(&b);
}

int32_t em_cause_kind(em_ref c) { return c->slots[0].i; }

void em_cause_raise(em_ref c) {
  em_ref v = c->slots[1].p;
  em_dup(v);
  if (c->slots[0].i == EM_CAUSE_FAIL) em_failure = v;
  else em_throw(v);
}

em_ref em_kernel_interruption(void) { return em_cause_of(em_interrupted_new()); }

int32_t em_kernel_is_interruption(em_ref c) { return c->slots[0].i == EM_CAUSE_INTERRUPT; }

void em_kernel_add_note(em_ref c, em_ref note) {
  if (c->slots[0].i == EM_CAUSE_FAIL) em_notes_add(&c->slots[1].p, note);
  else em_defect_extend(c->slots[1].p, "", "\n", note);
}

em_ref em_kernel_copy(em_ref c) {
  em_ref v = c->slots[1].p;
  if (c->slots[0].i == EM_CAUSE_FAIL) {
    /* The error is copied when one of the two gets a note (`em_notes_add`). */
    em_dup(v);
    return em_cause_new(EM_CAUSE_FAIL, v);
  }
  em_dup(em_defect_message(v));
  em_ref copy = em_defect_new(v->hdr.desc, em_defect_message(v), v->slots[EM_DEFECT_LOCATION].p);
  copy->slots[EM_DEFECT_SELF_REFERENCE] = v->slots[EM_DEFECT_SELF_REFERENCE];
  return em_cause_new(c->slots[0].i, copy);
}

em_ref em_kernel_marks(em_ref c, em_ref make) {
  if (c->slots[0].i == EM_CAUSE_FAIL) em_unreachable();
  em_ref *marks = &c->slots[1].p->slots[EM_DEFECT_MARKS].p;
  if (*marks == NULL) *marks = em_call0(make, EM_REPR_REF).p;
  em_dup(*marks);
  return *marks;
}

/* `Kernel.capture`: how `in` ended. */
static em_ref em_captured(int32_t repr, em_input in) {
  em_word v;
  switch (in.mode) {
    case EM_THROW:
      v.p = em_cause_of(in.value.p);
      return em_exit_new(1, v, true);
    case EM_FAIL:
      v.p = em_cause_new(EM_CAUSE_FAIL, in.value.p);
      return em_exit_new(1, v, true);
    default:
      return em_exit_new(0, in.value, repr == EM_REPR_REF);
  }
}

/* The frames of the runtime itself: slot 3 is a word, or a reference. */
static const uint8_t em_refs_frame_val[4] = {0, 0, 1, 0};
static const uint8_t em_refs_frame_ref[4] = {0, 0, 1, 1};
static const em_desc em_desc_frame_val = {EM_KIND_FIELDS, 4, 0, -1, "frame", NULL,
                                          em_refs_frame_val, 0, NULL};
static const em_desc em_desc_frame_ref = {EM_KIND_FIELDS, 4, 0, -1, "frame", NULL,
                                          em_refs_frame_ref, 0, NULL};

static em_word em_capture_resume(em_ref fr, em_word in) {
  int32_t repr = fr->slots[3].i;
  em_frame_free(fr);
  em_word out;
  out.p = em_captured(repr, em_input_taken(in, repr == EM_REPR_REF));
  return out;
}

em_ref em_kernel_capture(em_ref f, int32_t repr) {
  em_word out = em_call0(f, repr);
  if (em_suspending) {
    em_ref fr = em_frame_new(&em_desc_frame_val, em_capture_resume, 0, 1);
    fr->slots[3].l = 0;
    fr->slots[3].i = repr;
    em_frame_push(fr);
    return NULL;
  }
  return em_captured(repr, em_input_taken(out, repr == EM_REPR_REF));
}

/* ---- Releases and suspension points ---- */

/* `Option[Cause]` of the defect or the interruption `d` that the code inside a with ended with. */
static em_ref em_thrown(em_ref d) {
  em_word w;
  em_dup(d);
  w.p = em_cause_of(d);
  return em_some(w, true);
}

void em_point(void) {
  if (em_sched != NULL && em_sched->is_interrupting()) em_sched->checkpoint();
}

void em_hold(void) { em_sched->hold(); }

void em_unhold(void) { em_sched->released(EM_NONE, em_str_cstr("")); }

void em_released(em_ref d, em_ref name) {
  em_dup(name);
  em_sched->released(em_thrown(d), name);
}

/* The with ends with what the scheduler says. A program without one has no exhaustions: the first
 * defect stays the result, and the later one becomes a note on it (`[dyn.defect]`). */
static void em_release_ended(em_ref d, em_ref name) {
  em_ref failure = em_defect;
  em_defect = NULL;
  if (em_sched != NULL) {
    em_dup(name);
    em_ref thrown = d != NULL ? em_thrown(d) : EM_NONE;
    em_ref c = em_sched->release_failed(thrown, em_cause_of(failure), name);
    em_cause_raise(c);
    em_drop(c);
    em_drop(d);
  } else if (d == NULL || em_is_interrupted(d)) {
    em_drop(d);
    em_defect = failure;
  } else {
    if (!em_is_interrupted(failure)) {
      em_defect_extend(d, "", "\nnote: the release of handler ", name);
      em_defect_extend(d, "", " also failed: ", em_defect_message(failure));
    }
    em_drop(failure);
    em_defect = d;
  }
}

void em_release_failed(em_ref d, em_ref name) { em_release_ended(d, name); }

void em_release_raised(em_ref name) { em_release_ended(NULL, name); }

/* ---- `suspend fn` external functions and the event loop (`[ext.c-host]`) ----
 *
 * A task (`em_task`) stands for a call of a `suspend fn` external function. The wrapper makes it,
 * calls the host function and then `em_task_end`: a task completed in place gives its value at
 * once; otherwise the code waits in `host_wait` of the scheduler for a `HostCall`, and the completion
 * calls the function that the scheduler gave to `Kernel.when_done`.
 *
 * The event loop runs when the scheduler has nothing to run (`em_run`). It
 * waits with poll(2) for the file descriptors registered with `em_on_readable` and
 * `em_on_writable`, for the earliest timer of `em_after` (a min-heap ordered by time, then by the
 * order of registration, like Node's timers) and for completions from other threads, which go
 * into a locked inbox and wake the loop through a self-pipe. Callbacks run on the runtime's
 * thread. When nothing is registered and the inbox is empty, the run has stalled, which the
 * scheduler is told. poll(2) rather than epoll or kqueue: it behaves the same on macOS and Linux.
 *
 * The host never sees a task's record (`em_htask`): it gets a handle (`em_task *`, never
 * dereferenced) that names a slot of a table and the slot's generation. A completed task is freed
 * once the runtime is back in its event loop (a second completion inside the same external
 * function call or callback still finds the record: a defect); freeing empties its slot, and the
 * next task in the slot gets the next generation. A completion through a handle whose slot is
 * empty or holds a later generation finds no record, so a late second completion is a defect too
 * and never touches freed memory. Free slots are reused oldest first, so a slot only comes back to
 * the same generation after 2^32 reuses (2^12 where pointers have 32 bits). The table only grows
 * to the most tasks alive at once. Handles were chosen over delaying the frees: the memory stays
 * bounded and every late completion is caught. */

enum { EM_HOST_DEFECT = -1 };

typedef struct em_reg em_reg;

/* A call of a `suspend fn` external function. */
typedef struct em_htask {
  /* The external function's name (a static string), for messages. */
  const char *function;
  /* What the host gets (`em_slot_take`). */
  em_task *handle;
  uint32_t slot;
  /* The kind of host value the external function returns (EM_HOST_*). */
  int32_t kind;
  /* Only on the runtime's thread: */
  /* The host function is being called: a completion now is picked up by `em_task_end`. */
  bool in_place;
  bool cancelled;
  /* The `HostCall` while code waits for it (counted), else NULL. */
  em_ref call;
  em_callback on_cancel;
  void *cancel_ctx;
  /* The registrations with the event loop (`em_after`, ...). */
  em_reg *regs;
  /* Retired (delivered or discarded): freed when the runtime is back in its event loop. */
  struct em_htask *retired_next;
  /* The String and Bytes arguments (`em_task_keep`), dropped when the task is freed. */
  em_ref *kept;
  size_t kept_len;
  /* Guarded by `em_inbox_lock`: */
  bool completed;
  /* Completed by another thread: in the inbox until the runtime's thread takes it. */
  bool queued;
  /* Completed a second time while the host function was being called (in place). */
  bool twice;
  /* What the completion gave: EM_HOST_* or EM_HOST_DEFECT, and the value. */
  int32_t got;
  em_word value;
  /* The string of em_complete_string, the bytes of em_complete_bytes or the message of
   * em_complete_defect (malloc'ed), and the number of bytes of em_complete_bytes. */
  char *str;
  size_t len;
  struct em_htask *inbox_next;
} em_htask;

enum { EM_REG_TIMER, EM_REG_READ, EM_REG_WRITE };

struct em_reg {
  int kind;
  int64_t at;
  uint64_t seq;
  int fd;
  em_htask *task;
  em_callback callback;
  void *ctx;
  /* The position in the timer heap or in the list of file descriptors. */
  size_t index;
  em_reg *task_next;
};

/* A second completion that happened on another thread (the task may be freed by now). */
typedef struct em_twice {
  /* NULL when not known any more (the task's slot was reused). */
  const char *function;
  struct em_twice *next;
} em_twice;

typedef struct em_regs {
  em_reg **items;
  size_t len;
  size_t cap;
} em_regs;

static em_regs em_timers = {NULL, 0, 0};
static em_regs em_fds = {NULL, 0, 0};
static uint64_t em_reg_seq = 0;
/* The loop's time in milliseconds (a monotonic clock), updated once per turn like libuv's. */
static int64_t em_loop_now = 0;
static em_htask *em_retired = NULL;

static pthread_mutex_t em_inbox_lock = PTHREAD_MUTEX_INITIALIZER;
static em_htask *em_inbox_head = NULL, *em_inbox_tail = NULL;
static em_twice *em_inbox_twice = NULL;

/* The task table (the handles of `[ext.c-host]`). Guarded by `em_inbox_lock`: completions look
 * handles up from any thread. */
typedef struct em_slot {
  /* The task, or NULL when the slot is free. */
  em_htask *task;
  /* The generation of the task in the slot, or of the last one. */
  uint32_t gen;
  /* The external function of the task in the slot, or of the last one (a static string). */
  const char *function;
  /* The next free slot (oldest first), or EM_NO_SLOT. */
  uint32_t next_free;
} em_slot;

#define EM_NO_SLOT UINT32_MAX
#if UINTPTR_MAX > 0xFFFFFFFFu
#define EM_GEN_BITS 32
#else
#define EM_GEN_BITS 12
#endif
#define EM_GEN_MASK ((uint32_t)((((uint64_t)1) << EM_GEN_BITS) - 1))

static em_slot *em_slots = NULL;
static uint32_t em_slots_len = 0, em_slots_cap = 0;
static uint32_t em_free_head = EM_NO_SLOT, em_free_tail = EM_NO_SLOT;
/* The self-pipe: another thread's completion writes a byte to [1] to wake the poll. */
static int em_wake_fds[2] = {-1, -1};
static pthread_t em_runtime_thread;

static int64_t em_now_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
}

static void em_regs_push(em_regs *v, em_reg *g) {
  if (v->len == v->cap) {
    v->cap = v->cap == 0 ? 8 : v->cap * 2;
    v->items = realloc(v->items, v->cap * sizeof(em_reg *));
    if (v->items == NULL) em_out_of_memory();
  }
  g->index = v->len;
  v->items[v->len++] = g;
}

static bool em_timer_before(const em_reg *a, const em_reg *b) {
  return a->at < b->at || (a->at == b->at && a->seq < b->seq);
}

static void em_heap_set(size_t i, em_reg *g) {
  em_timers.items[i] = g;
  g->index = i;
}

static void em_heap_up(size_t i) {
  em_reg *g = em_timers.items[i];
  while (i > 0) {
    size_t parent = (i - 1) / 2;
    if (!em_timer_before(g, em_timers.items[parent])) break;
    em_heap_set(i, em_timers.items[parent]);
    i = parent;
  }
  em_heap_set(i, g);
}

static void em_heap_down(size_t i) {
  em_reg *g = em_timers.items[i];
  for (;;) {
    size_t l = 2 * i + 1;
    if (l >= em_timers.len) break;
    size_t c = l;
    if (l + 1 < em_timers.len && em_timer_before(em_timers.items[l + 1], em_timers.items[l])) {
      c = l + 1;
    }
    if (!em_timer_before(em_timers.items[c], g)) break;
    em_heap_set(i, em_timers.items[c]);
    i = c;
  }
  em_heap_set(i, g);
}

/* Takes the registration out of the timer heap or the list of file descriptors and frees it
 * (the caller unlinks it from its task). */
static void em_reg_remove(em_reg *g) {
  if (g->kind == EM_REG_TIMER) {
    size_t i = g->index;
    em_reg *last = em_timers.items[--em_timers.len];
    if (i < em_timers.len) {
      em_heap_set(i, last);
      em_heap_down(i);
      em_heap_up(last->index);
    }
  } else {
    /* Keeps the order of registration. */
    for (size_t i = g->index + 1; i < em_fds.len; i++) {
      em_fds.items[i - 1] = em_fds.items[i];
      em_fds.items[i - 1]->index = i - 1;
    }
    em_fds.len--;
  }
  free(g);
}

static void em_reg_unlink(em_reg *g) {
  em_reg **p = &g->task->regs;
  while (*p != g) p = &(*p)->task_next;
  *p = g->task_next;
}

/* Removes every registration of the task. */
static void em_task_unregister(em_htask *t) {
  while (t->regs != NULL) {
    em_reg *g = t->regs;
    t->regs = g->task_next;
    em_reg_remove(g);
  }
}

static bool em_on_runtime_thread(void) {
  return pthread_equal(pthread_self(), em_runtime_thread) != 0;
}

/* Whether a callback of the event loop runs, and no Emela code in it: where the host may enter a
 * loop of its own (`em_run_ready`). */
static bool em_host_turn = false;

static void em_require_runtime_thread(const char *function) {
  if (!em_on_runtime_thread()) {
    fprintf(stderr, "emela: %s was called outside the runtime's thread\n", function);
    abort();
  }
}

static void em_loop_init(void) {
  em_runtime_thread = pthread_self();
  em_loop_now = em_now_ms();
  if (pipe(em_wake_fds) != 0) {
    perror("emela: pipe");
    abort();
  }
  for (int i = 0; i < 2; i++) {
    fcntl(em_wake_fds[i], F_SETFL, fcntl(em_wake_fds[i], F_GETFL) | O_NONBLOCK);
    fcntl(em_wake_fds[i], F_SETFD, FD_CLOEXEC);
  }
}

static void em_task_retire(em_htask *t) {
  t->retired_next = em_retired;
  em_retired = t;
}

/* Gives the task a slot and its handle: the slot's index + 1 above the generation (never NULL). */
static void em_slot_take(em_htask *t) {
  pthread_mutex_lock(&em_inbox_lock);
  uint32_t i = em_free_head;
  if (i != EM_NO_SLOT) {
    em_free_head = em_slots[i].next_free;
    if (em_free_head == EM_NO_SLOT) em_free_tail = EM_NO_SLOT;
  } else {
    /* The index + 1 must fit above the generation (and in 32 bits). */
    uint64_t limit = sizeof(uintptr_t) * 8 - EM_GEN_BITS >= 32
                         ? (uint64_t)UINT32_MAX
                         : ((uint64_t)1 << (sizeof(uintptr_t) * 8 - EM_GEN_BITS)) - 1;
    if ((uint64_t)em_slots_len + 1 >= limit) em_out_of_memory();
    if (em_slots_len == em_slots_cap) {
      em_slots_cap = em_slots_cap == 0 ? 16 : em_slots_cap * 2;
      em_slots = realloc(em_slots, em_slots_cap * sizeof(em_slot));
      if (em_slots == NULL) em_out_of_memory();
    }
    i = em_slots_len++;
    em_slots[i].gen = 0;
  }
  em_slot *s = &em_slots[i];
  s->gen = (s->gen + 1) & EM_GEN_MASK;
  s->task = t;
  s->function = t->function;
  s->next_free = EM_NO_SLOT;
  t->slot = i;
  t->handle = (em_task *)((((uintptr_t)i + 1) << EM_GEN_BITS) | (uintptr_t)s->gen);
  pthread_mutex_unlock(&em_inbox_lock);
}

/* The task a handle names, or NULL if it has been freed (`*function` is then its external
 * function, or NULL if that is not known any more). A handle that never named a task is a bug of
 * the host: the program aborts. Under `em_inbox_lock`. */
static em_htask *em_slot_find(em_task *h, const char **function, const char *caller) {
  uintptr_t bits = (uintptr_t)h;
  uintptr_t index = bits >> EM_GEN_BITS;
  uint32_t gen = (uint32_t)(bits & EM_GEN_MASK);
  if (index == 0 || index > em_slots_len) {
    fprintf(stderr, "emela: %s was given %p, which is not a task\n", caller, (void *)h);
    abort();
  }
  em_slot *s = &em_slots[index - 1];
  if (s->gen == gen && s->task != NULL) return s->task;
  *function = s->gen == gen ? s->function : NULL;
  return NULL;
}

/* Frees the retired tasks (back in the event loop). Their slots become free, after the others.
 * The arguments they kept are dropped then: a retired task has completed, so the host no longer
 * uses their bytes (`[ext.boundary]`). */
static void em_loop_collect(void) {
  if (em_retired == NULL) return;
  em_htask *freed = em_retired;
  em_retired = NULL;
  pthread_mutex_lock(&em_inbox_lock);
  for (em_htask *t = freed; t != NULL; t = t->retired_next) {
    em_slots[t->slot].task = NULL;
    if (em_free_tail == EM_NO_SLOT) em_free_head = t->slot;
    else em_slots[em_free_tail].next_free = t->slot;
    em_free_tail = t->slot;
  }
  pthread_mutex_unlock(&em_inbox_lock);
  while (freed != NULL) {
    em_htask *t = freed;
    freed = t->retired_next;
    for (size_t i = 0; i < t->kept_len; i++) em_drop(t->kept[i]);
    free(t->kept);
    free(t);
  }
}

static const char *em_complete_name(int32_t got) {
  switch (got) {
    case EM_HOST_INT:
      return "em_complete_int";
    case EM_HOST_INT64:
      return "em_complete_int64";
    case EM_HOST_UINT8:
      return "em_complete_uint8";
    case EM_HOST_UINT:
      return "em_complete_uint";
    case EM_HOST_UINT64:
      return "em_complete_uint64";
    case EM_HOST_FLOAT:
      return "em_complete_float";
    case EM_HOST_BOOL:
      return "em_complete_bool";
    case EM_HOST_STRING:
      return "em_complete_string";
    case EM_HOST_BYTES:
      return "em_complete_bytes";
    case EM_HOST_HANDLE:
      return "em_complete_handle";
    default:
      return "em_complete_unit";
  }
}

/* `function` is NULL when not known any more (a late completion after the slot was reused). */
static em_ref em_twice_message(const char *function) {
  em_buf b = {NULL, 0, 0};
  if (function == NULL) {
    em_buf_puts(&b, "the task of an external function was completed twice");
    return em_buf_finish(&b);
  }
  em_buf_puts(&b, "the task of external function `");
  em_buf_puts(&b, function);
  em_buf_puts(&b, "` was completed twice");
  return em_buf_finish(&b);
}

/* The `HostCall` of a task whose completion code waits for. */
typedef struct em_call {
  em_htask *task;
  /* The function of `Kernel.when_done`, called once, or NULL. */
  em_ref done;
  /* What the completion gave. */
  em_input result;
} em_call;

static em_call *em_call_of(em_ref o) { return o->slots[0].h; }

static void em_call_fin(em_ref o) {
  em_call *c = em_call_of(o);
  em_drop(c->done);
  em_input_drop(c->result);
  em_rt_free(c);
}

static const em_desc em_desc_call = {EM_KIND_RUNTIME, 1, 0, -1, "HostCall", NULL, em_refs_none,
                                     0, em_call_fin};

/* What the completion passes to the waiting code (on the runtime's thread). */
static em_input em_task_input(em_htask *t) {
  em_word w = em_zero();
  if (t->got == EM_HOST_DEFECT) {
    em_ref msg = em_str_cstr(t->str);
    free(t->str);
    t->str = NULL;
    return em_in_defect(msg);
  }
  if (t->got != t->kind) {
    free(t->str);
    t->str = NULL;
    em_buf b = {NULL, 0, 0};
    em_buf_puts(&b, "external function `");
    em_buf_puts(&b, t->function);
    em_buf_puts(&b, "` was completed with `");
    em_buf_puts(&b, em_complete_name(t->got));
    em_buf_puts(&b, "`, which does not match its return type");
    return em_in_defect(em_buf_finish(&b));
  }
  switch (t->kind) {
    case EM_HOST_STRING: {
      char *s = t->str;
      t->str = NULL;
      em_ref v = em_from_host_string(s, t->function);
      if (v == NULL) {
        em_ref d = em_defect;
        em_defect = NULL;
        return em_in_ref(EM_THROW, d);
      }
      w.p = v;
      return em_in_value(w, true);
    }
    case EM_HOST_BYTES: {
      em_bytes r = {(uint8_t *)t->str, t->len};
      t->str = NULL;
      em_ref v = em_from_host_bytes(r, t->function);
      if (v == NULL) {
        em_ref d = em_defect;
        em_defect = NULL;
        return em_in_ref(EM_THROW, d);
      }
      w.p = v;
      return em_in_value(w, true);
    }
    case EM_HOST_HANDLE:
      w.p = em_host_box(t->value.h);
      return em_in_value(w, true);
    case EM_HOST_UNIT:
      return em_in_value(w, false);
    default:
      return em_in_value(t->value, false);
  }
}

static void em_task_fail_run(em_ref message);

/* The completion reached the runtime's thread: it goes to the waiting code, or the value is left to
 * `em_task_end`, or it is discarded (the call was cancelled). */
static void em_task_deliver(em_htask *t) {
  em_task_unregister(t);
  if (t->in_place) return;
  em_ref o = t->call;
  t->call = NULL;
  em_task_retire(t);
  if (o == NULL) {
    free(t->str);
    t->str = NULL;
    return;
  }
  em_call *c = em_call_of(o);
  c->task = NULL;
  c->result = em_task_input(t);
  em_ref done = c->done;
  c->done = NULL;
  if (done != NULL) {
    bool was = em_host_turn;
    em_host_turn = false;
    ((void (*)(em_ref, int32_t))em_closure_fn(done))(done, c->result.mode == EM_THROW);
    em_drop(done);
    em_host_turn = was;
  }
  em_drop(o);
}

static void em_wake(void) {
  char byte = 1;
  ssize_t n = write(em_wake_fds[1], &byte, 1);
  (void)n;
}

static void em_complete(em_task *h, const char *caller, int32_t got, em_word value, char *str,
                        size_t len) {
  bool here = em_on_runtime_thread();
  pthread_mutex_lock(&em_inbox_lock);
  const char *function = NULL;
  em_htask *t = em_slot_find(h, &function, caller);
  /* A second completion: of a task completed before, or freed after its completion was
   * delivered. */
  if (t == NULL || t->completed) {
    free(str);
    if (t != NULL) function = t->function;
    if (here) {
      bool in_place = t != NULL && t->in_place;
      if (in_place) t->twice = true;
      pthread_mutex_unlock(&em_inbox_lock);
      if (!in_place) em_task_fail_run(em_twice_message(function));
      return;
    }
    em_twice *tw = malloc(sizeof(em_twice));
    if (tw == NULL) em_out_of_memory();
    tw->function = function;
    tw->next = em_inbox_twice;
    em_inbox_twice = tw;
    pthread_mutex_unlock(&em_inbox_lock);
    em_wake();
    return;
  }
  t->completed = true;
  t->got = got;
  t->value = value;
  t->str = str;
  t->len = len;
  if (!here) {
    t->queued = true;
    t->inbox_next = NULL;
    if (em_inbox_tail == NULL) em_inbox_head = t;
    else em_inbox_tail->inbox_next = t;
    em_inbox_tail = t;
    pthread_mutex_unlock(&em_inbox_lock);
    em_wake();
    return;
  }
  pthread_mutex_unlock(&em_inbox_lock);
  em_task_deliver(t);
}

void em_complete_int(em_task *t, int32_t v) {
  em_word w = em_zero();
  w.i = v;
  em_complete(t, "em_complete_int", EM_HOST_INT, w, NULL, 0);
}

void em_complete_int64(em_task *t, int64_t v) {
  em_word w;
  w.l = v;
  em_complete(t, "em_complete_int64", EM_HOST_INT64, w, NULL, 0);
}

/* An unsigned value is kept as its bits in the signed type of its representation (UInt8 and UInt
 * in 32 bits, UInt64 in 64). */
void em_complete_uint8(em_task *t, uint8_t v) {
  em_word w = em_zero();
  w.i = (int32_t)v;
  em_complete(t, "em_complete_uint8", EM_HOST_UINT8, w, NULL, 0);
}

void em_complete_uint(em_task *t, uint32_t v) {
  em_word w = em_zero();
  w.i = (int32_t)v;
  em_complete(t, "em_complete_uint", EM_HOST_UINT, w, NULL, 0);
}

void em_complete_uint64(em_task *t, uint64_t v) {
  em_word w;
  w.l = (int64_t)v;
  em_complete(t, "em_complete_uint64", EM_HOST_UINT64, w, NULL, 0);
}

void em_complete_float(em_task *t, double v) {
  em_word w;
  w.f = v;
  em_complete(t, "em_complete_float", EM_HOST_FLOAT, w, NULL, 0);
}

void em_complete_bool(em_task *t, bool v) {
  em_word w = em_zero();
  w.i = v ? 1 : 0;
  em_complete(t, "em_complete_bool", EM_HOST_BOOL, w, NULL, 0);
}

void em_complete_string(em_task *t, char *v) {
  em_complete(t, "em_complete_string", EM_HOST_STRING, em_zero(), v, 0);
}

void em_complete_bytes(em_task *t, uint8_t *data, size_t len) {
  em_complete(t, "em_complete_bytes", EM_HOST_BYTES, em_zero(), (char *)data, len);
}

void em_complete_unit(em_task *t) {
  em_complete(t, "em_complete_unit", EM_HOST_UNIT, em_zero(), NULL, 0);
}

void em_complete_handle(em_task *t, void *v) {
  em_word w;
  w.h = v;
  em_complete(t, "em_complete_handle", EM_HOST_HANDLE, w, NULL, 0);
}

void em_complete_defect(em_task *t, const char *message) {
  const char *m = message != NULL ? message : "";
  size_t n = strlen(m);
  char *copy = malloc(n + 1);
  if (copy == NULL) em_out_of_memory();
  memcpy(copy, m, n + 1);
  em_complete(t, "em_complete_defect", EM_HOST_DEFECT, em_zero(), copy, 0);
}

static bool em_task_done(em_htask *t) {
  pthread_mutex_lock(&em_inbox_lock);
  bool done = t->completed;
  pthread_mutex_unlock(&em_inbox_lock);
  return done;
}

/* The task of a handle given to a function that runs on the runtime's thread, or NULL if it has
 * been freed. */
static em_htask *em_task_of(em_task *h, const char *caller) {
  em_require_runtime_thread(caller);
  const char *function = NULL;
  pthread_mutex_lock(&em_inbox_lock);
  em_htask *t = em_slot_find(h, &function, caller);
  pthread_mutex_unlock(&em_inbox_lock);
  return t;
}

static void em_register(int kind, int64_t at, int fd, em_htask *t, em_callback cb, void *ctx) {
  /* A completed (or freed) task has nothing left to wait for. */
  if (t == NULL || em_task_done(t)) return;
  em_reg *g = malloc(sizeof(em_reg));
  if (g == NULL) em_out_of_memory();
  g->kind = kind;
  g->at = at;
  g->seq = em_reg_seq++;
  g->fd = fd;
  g->task = t;
  g->callback = cb;
  g->ctx = ctx;
  g->task_next = t->regs;
  t->regs = g;
  if (kind == EM_REG_TIMER) {
    em_regs_push(&em_timers, g);
    em_heap_up(g->index);
  } else {
    em_regs_push(&em_fds, g);
  }
}

void em_after(int64_t ms, em_task *h, em_callback cb, void *ctx) {
  em_htask *t = em_task_of(h, "em_after");
  em_register(EM_REG_TIMER, em_loop_now + (ms < 0 ? 0 : ms), -1, t, cb, ctx);
}

void em_on_readable(int fd, em_task *h, em_callback cb, void *ctx) {
  em_register(EM_REG_READ, 0, fd, em_task_of(h, "em_on_readable"), cb, ctx);
}

void em_on_writable(int fd, em_task *h, em_callback cb, void *ctx) {
  em_register(EM_REG_WRITE, 0, fd, em_task_of(h, "em_on_writable"), cb, ctx);
}

/* Calls a callback of `em_on_cancel`. An interruption calls it from inside Emela code, so it is not a
 * place for a loop of the host, also when `em_on_cancel` calls it on the spot. */
static void em_call_cancelled(em_callback cb, em_task *h, void *ctx) {
  bool was = em_host_turn;
  em_host_turn = false;
  cb(h, ctx);
  em_host_turn = was;
}

void em_on_cancel(em_task *h, em_callback cb, void *ctx) {
  em_htask *t = em_task_of(h, "em_on_cancel");
  if (t == NULL) return;
  if (t->cancelled) {
    if (cb != NULL && !em_task_done(t)) em_call_cancelled(cb, h, ctx);
    return;
  }
  t->on_cancel = cb;
  t->cancel_ctx = ctx;
}

/* No code waits for the call any more. */
static void em_task_cancel(em_htask *t) {
  if (t->cancelled) return;
  t->cancelled = true;
  em_ref o = t->call;
  t->call = NULL;
  if (o != NULL) em_call_of(o)->task = NULL;
  em_callback cb = t->on_cancel;
  t->on_cancel = NULL;
  if (cb != NULL) em_call_cancelled(cb, t->handle, t->cancel_ctx);
  em_drop(o);
}

em_task *em_task_new(int32_t kind, const char *function) {
  em_htask *t = calloc(1, sizeof(em_htask));
  if (t == NULL) em_out_of_memory();
  t->function = function;
  t->kind = kind;
  t->in_place = true;
  em_slot_take(t);
  return t->handle;
}

void em_task_keep(em_task *h, em_ref s) {
  em_htask *t = em_task_of(h, "em_task_keep");
  em_ref *kept = realloc(t->kept, (t->kept_len + 1) * sizeof(em_ref));
  if (kept == NULL) em_out_of_memory();
  em_dup(s);
  kept[t->kept_len++] = s;
  t->kept = kept;
}

void em_kernel_when_done(em_ref call, em_ref done) {
  em_dup(done);
  em_call_of(call)->done = done;
}

void em_kernel_cancel(em_ref call) {
  em_call *c = em_call_of(call);
  em_ref done = c->done;
  c->done = NULL;
  if (c->task != NULL) em_task_cancel(c->task);
  em_drop(done);
}

/* The value of the call that the code waited for, or its defect. A defect or an interruption that
 * was raised at the wait is pending already. */
static em_word em_host_resume(em_ref fr, em_word in) {
  (void)in;
  em_call *c = em_call_of(fr->slots[3].p);
  em_input result = em_in_value(em_zero(), false);
  if (em_defect == NULL) {
    result = c->result;
    c->result = em_in_value(em_zero(), false);
  }
  em_drop(fr);
  return result.mode == EM_THROW ? em_input_put(result) : result.value;
}

em_word em_task_end(em_task *h) {
  /* Not freed: a task is only retired from here on (a completion in place leaves it alone). */
  em_htask *t = em_task_of(h, "em_task_end");
  t->in_place = false;
  pthread_mutex_lock(&em_inbox_lock);
  /* Completed in place, on this thread (another thread's completion goes through the inbox). */
  bool done = t->completed && !t->queued;
  bool twice = t->twice;
  pthread_mutex_unlock(&em_inbox_lock);
  if (done) {
    em_task_retire(t);
    if (twice) {
      free(t->str);
      t->str = NULL;
      em_raise_take(em_twice_message(t->function));
      return em_zero();
    }
    em_input in = em_task_input(t);
    if (in.mode == EM_THROW) return em_input_put(in);
    em_point();
    if (em_defect == NULL) return in.value;
    em_input_drop(in);
    return em_zero();
  }
  em_call *c = em_rt_alloc(sizeof(em_call));
  em_ref call = em_alloc(&em_desc_call, 1);
  call->slots[0].h = c;
  c->task = t;
  em_dup(call);
  t->call = call;
  em_dup(call);
  em_sched->host_wait(call, em_str_cstr(t->function));
  if (em_suspending) {
    em_ref fr = em_frame_new(&em_desc_frame_ref, em_host_resume, 0, 1);
    fr->slots[3].p = call;
    em_frame_push(fr);
    return em_zero();
  }
  /* Interrupted before it waited: `host_wait` has cancelled the call. */
  em_drop(call);
  return em_zero();
}

/* ---- The event loop ---- */

/* Whether the loop has something to wait for: a registration, or a completion from another
 * thread not taken yet. */
static bool em_loop_busy(void) {
  if (em_timers.len > 0 || em_fds.len > 0) return true;
  pthread_mutex_lock(&em_inbox_lock);
  bool any = em_inbox_head != NULL || em_inbox_twice != NULL;
  pthread_mutex_unlock(&em_inbox_lock);
  return any;
}

/* Reads what `em_wake` wrote. The inbox is looked at after this, not before: a completion is in the
 * inbox before its byte is written, so one that comes later leaves a byte. */
static void em_woken(void) {
  char buf[64];
  while (read(em_wake_fds[0], buf, sizeof buf) > 0) {
  }
}

/* Delivers the completions from other threads, in the order they came. */
static void em_loop_inbox(void) {
  em_woken();
  pthread_mutex_lock(&em_inbox_lock);
  em_htask *head = em_inbox_head;
  em_twice *tw = em_inbox_twice;
  em_inbox_head = em_inbox_tail = NULL;
  em_inbox_twice = NULL;
  for (em_htask *t = head; t != NULL; t = t->inbox_next) t->queued = false;
  pthread_mutex_unlock(&em_inbox_lock);
  while (tw != NULL) {
    em_twice *next = tw->next;
    em_task_fail_run(em_twice_message(tw->function));
    free(tw);
    tw = next;
  }
  while (head != NULL) {
    em_htask *t = head;
    head = t->inbox_next;
    t->inbox_next = NULL;
    em_task_deliver(t);
  }
}

/* Calls the registration's callback once: it is removed first. */
static void em_reg_fire(em_reg *g) {
  em_task *h = g->task->handle;
  em_callback cb = g->callback;
  void *ctx = g->ctx;
  em_reg_unlink(g);
  em_reg_remove(g);
  bool was = em_host_turn;
  em_host_turn = true;
  cb(h, ctx);
  em_host_turn = was;
}

static bool em_run_over;

/* One turn of the event loop: waits (unless `block` is false) for the first timer, a file
 * descriptor or a completion from another thread, and runs what is ready. */
static void em_loop_turn(bool block) {
  em_loop_collect();
  size_t n = em_fds.len + 1;
  struct pollfd *pfds = malloc(n * sizeof(struct pollfd));
  uint64_t *seqs = malloc(n * sizeof(uint64_t));
  if (pfds == NULL || seqs == NULL) em_out_of_memory();
  pfds[0].fd = em_wake_fds[0];
  pfds[0].events = POLLIN;
  pfds[0].revents = 0;
  for (size_t i = 0; i < em_fds.len; i++) {
    em_reg *g = em_fds.items[i];
    pfds[i + 1].fd = g->fd;
    pfds[i + 1].events = g->kind == EM_REG_READ ? POLLIN : POLLOUT;
    pfds[i + 1].revents = 0;
    seqs[i + 1] = g->seq;
  }
  int timeout = 0;
  if (block) {
    timeout = -1;
    if (em_timers.len > 0) {
      int64_t d = em_timers.items[0]->at - em_now_ms();
      timeout = d < 0 ? 0 : d > 1000000000 ? 1000000000 : (int)d;
    }
  }
  int ready;
  do {
    ready = poll(pfds, (nfds_t)n, timeout);
  } while (ready < 0 && errno == EINTR);
  if (ready < 0) {
    perror("emela: poll");
    abort();
  }
  em_loop_now = em_now_ms();
  /* Timers registered during this turn (from inbox delivery, fd callbacks or timer callbacks)
   * wait for the next turn. */
  uint64_t limit = em_reg_seq;
  em_loop_inbox();
  for (size_t i = 1; !em_run_over && ready > 0 && i < n; i++) {
    if (pfds[i].revents == 0) continue;
    /* Still registered? An earlier callback may have completed its task. */
    for (size_t k = 0; k < em_fds.len; k++) {
      if (em_fds.items[k]->seq == seqs[i]) {
        em_reg_fire(em_fds.items[k]);
        break;
      }
    }
  }
  free(pfds);
  free(seqs);
  while (!em_run_over && em_timers.len > 0) {
    em_reg *g = em_timers.items[0];
    if (g->at > em_loop_now || g->seq >= limit) break;
    em_reg_fire(g);
  }
}

/* Whether a turn of the loop that does not wait would find something. */
static bool em_loop_ready(void) {
  if (em_fds.len > 0) return true;
  if (em_timers.len > 0 && em_timers.items[0]->at <= em_loop_now) return true;
  pthread_mutex_lock(&em_inbox_lock);
  bool any = em_inbox_head != NULL || em_inbox_twice != NULL;
  pthread_mutex_unlock(&em_inbox_lock);
  return any;
}

/* The run ended: what is still registered is dropped. Tasks left uncompleted are not freed (the
 * host may still complete them from another thread; that completion is discarded). */
static void em_loop_reset(void) {
  while (em_timers.len > 0) {
    em_reg *g = em_timers.items[--em_timers.len];
    em_reg_unlink(g);
    free(g);
  }
  while (em_fds.len > 0) {
    em_reg *g = em_fds.items[--em_fds.len];
    em_reg_unlink(g);
    free(g);
  }
  em_loop_collect();
}

/* ---- The run ---- */

/* The running launch: its state once `start` returned, what it calls, and how that ended. */
static bool em_in_run = false;
static em_ref em_run_state = NULL;
static em_word (*em_run_entry)(void) = NULL;
static int32_t em_run_repr;
static em_input em_run_result;
static bool em_run_over = false;

/* Ends the launch with `in` (taken), unless it ended before. */
static void em_run_end(em_input in) {
  if (em_run_over) {
    em_input_drop(in);
    return;
  }
  em_input_drop(em_run_result);
  em_run_result = in;
}

static em_word em_main_resume(em_ref fr, em_word in) {
  em_frame_free(fr);
  em_run_end(em_input_taken(in, em_run_repr == EM_REPR_REF));
  return em_zero();
}

/* The main code of the launch, a function value of Emela: both take the evidence table. */
static void em_main_run(em_ref self, em_ref ev) {
  (void)self;
  em_drop(ev);
  em_word out = em_run_entry();
  if (em_suspending) {
    em_ref fr = em_frame_new(&em_desc_frame_val, em_main_resume, 0, 1);
    fr->slots[3].l = 0;
    em_frame_push(fr);
    return;
  }
  em_run_end(em_input_taken(out, em_run_repr == EM_REPR_REF));
}

static void em_main_done(em_ref self, em_ref ev) {
  (void)self;
  em_drop(ev);
  em_ref thrown = em_run_result.mode == EM_THROW ? em_thrown(em_run_result.value.p) : EM_NONE;
  em_dup(em_state);
  em_ref crash = em_sched->crashed(em_state, thrown);
  /* The code of Emela has a `None` of its own, so the constructor is compared, not the address. */
  if (crash->hdr.desc->tag != em_desc_none.tag) {
    em_ref defect = crash->slots[0].p->slots[1].p;
    em_dup(defect);
    em_run_end(em_in_ref(EM_THROW, defect));
  }
  em_drop(crash);
  em_run_over = true;
}

static const em_desc em_desc_main = {EM_KIND_FIELDS, 1, 0, -1, "main", NULL, em_refs_none, 0, NULL};
static struct {
  em_hdr hdr;
  em_word fn;
} em_main_run_value = {EM_STATIC_HDR(&em_desc_main), {.fn = (em_fnptr)em_main_run}},
  em_main_done_value = {EM_STATIC_HDR(&em_desc_main), {.fn = (em_fnptr)em_main_done}};

/* Ends the run with a defect: a second completion after the first one was delivered. The main code
 * unwinds first, which runs its releases. */
static void em_task_fail_run(em_ref message) {
  em_ref state = em_run_state != NULL ? em_run_state : em_state;
  if (!em_in_run || em_run_over || state == NULL) {
    em_drop(message);
    return;
  }
  em_dup(state);
  bool was = em_host_turn;
  em_host_turn = false;
  em_sched->crash(state, em_cause_of(em_defect_new(&em_desc_defect, message, NULL)));
  em_host_turn = was;
}

/* Calls what `Kernel.later` was given before the turn of the event loop.
 *
 * It stays in `em_laters` during the turn: a callback may enter a loop of the host
 * (`em_run_ready`), which then calls it, and the fibers that wait for it do not have to wait for
 * the end of that loop. */
static void em_run_laters(void) {
  uint64_t limit = em_laters_taken + em_laters.len;
  em_loop_turn(false);
  while (em_laters_taken < limit && em_laters.len > 0) {
    em_ref f = em_laters.items[0];
    em_laters.len--;
    memmove(em_laters.items, em_laters.items + 1, em_laters.len * sizeof(em_ref));
    em_laters_taken++;
    if (!em_run_over) em_call0(f, EM_REPR_VOID);
    em_drop(f);
  }
}

/* How long `em_run_ready` goes on while fibers let the host have a turn, in milliseconds. A part of
 * a frame, so that a window goes on being drawn. */
#define EM_READY_MS 4

/* Whether the host may run the event loop now. False outside of a launch and after it ended. */
static bool em_host_loop(const char *function) {
  em_require_runtime_thread(function);
  if (!em_in_run || em_run_over) return false;
  if (!em_host_turn) {
    fprintf(stderr, "emela: %s was called while Emela code is running\n", function);
    abort();
  }
  return true;
}

bool em_run_ready(void) {
  if (!em_host_loop("em_run_ready")) return false;
  em_host_turn = false;
  em_loop_now = em_now_ms();
  int64_t until = em_loop_now + EM_READY_MS;
  /* The byte of a completion that an earlier turn took before it was written. No turn may come to
   * read it, and the host would find the descriptor of `em_waits` readable until one does. */
  em_woken();
  do {
    /* Turns that find nothing to do are most of them, and each would ask the system. */
    if (em_laters.len > 0) em_run_laters();
    else if (em_loop_ready()) em_loop_turn(false);
    else em_loop_collect();
  } while (!em_run_over && em_laters.len > 0 && em_now_ms() < until);
  em_host_turn = true;
  return !em_run_over;
}

size_t em_waits(em_wait *to, size_t cap, int64_t *ms) {
  *ms = -1;
  if (!em_host_loop("em_waits")) return 0;
  size_t n = em_fds.len + 1;
  for (size_t i = 0; i < n && i < cap; i++) {
    to[i] = i == 0 ? (em_wait){em_wake_fds[0], false}
                   : (em_wait){em_fds.items[i - 1]->fd, em_fds.items[i - 1]->kind == EM_REG_WRITE};
  }
  if (em_laters.len > 0) {
    /* `em_run_ready` left some work. */
    *ms = 0;
  } else if (em_timers.len > 0) {
    int64_t d = em_timers.items[0]->at - em_now_ms();
    *ms = d < 0 ? 0 : d;
  }
  return n;
}

void em_run(em_word (*entry)(void), int32_t repr, bool suspends) {
  em_in_run = true;
  em_run_over = false;
  em_run_result = em_in_value(em_zero(), false);
  if (!suspends) {
    em_run_result = em_input_taken(entry(), repr == EM_REPR_REF);
  } else {
    em_run_entry = entry;
    em_run_repr = repr;
    em_run_state = em_sched->start((em_ref)&em_main_run_value, (em_ref)&em_main_done_value);
    while (!em_run_over) {
      if (em_laters.len > 0) {
        em_run_laters();
      } else if (em_loop_busy()) {
        em_loop_turn(true);
      } else {
        /* The event loop is empty: the host will complete nothing more. */
        em_dup(em_run_state);
        em_sched->stalled(em_run_state);
        if (!em_run_over && em_laters.len == 0 && !em_loop_busy()) break;
      }
    }
    for (size_t i = 0; i < em_laters.len; i++) em_drop(em_laters.items[i]);
    em_vec_free(&em_laters);
    em_drop(em_run_state);
    em_run_state = NULL;
    em_loop_reset();
  }
  em_in_run = false;
  em_input in = em_run_result;
  em_run_result = em_in_value(em_zero(), false);
  if (in.mode == EM_VALUE) em_input_drop(in);
  else em_input_put(in);
}

/* ---- Standard output and standard error (`[api.std.process]`) ----
 *
 * SystemStdout, SystemStderr, SystemConsole (`std/process.c`, `std/console.c`), `dbg` and the
 * lines of `em_exit` all write to the `FILE *` of `stdout` and `stderr` through these, so writes
 * keep their order. A write to standard error first flushes standard output, so that the two
 * keep the order written when they go to the same place.
 *
 * The runtime ignores SIGPIPE (`em_start`), so a write to a pipe whose reader has closed it fails
 * with EPIPE instead of ending the process. `stdout` is buffered, so the failure shows up at the
 * write or flush that hands the buffer to the host, which may be a later write than the one whose
 * text was lost, or the flush before a write to standard error. Either way, that write does not
 * return normally: the main code of the launch is interrupted (`[task.interrupt]`), the code that
 * wrote unwinds as interrupted, and later writes to standard output are discarded. `em_exit` then
 * writes nothing and exits with 141. A closed standard error discards the write. Other write
 * errors are ignored, as they were before these streams were specified. */

static bool em_stdout_closed = false;
static bool em_stderr_closed = false;
/* Standard output was found closed where no interruption can be raised (the flush before
 * SystemStdin waits, `em_flush_stdout_before_wait`). The next write to it raises the
 * interruption. */
static bool em_stdout_lost = false;

/* Whether `f` failed because its reader has closed it. Clears its error, so that a later write
 * is not taken for a failure too. */
static bool em_reader_gone(FILE *f) {
  bool failed = ferror(f) != 0;
  int error = errno;
  clearerr(f);
  return failed && error == EPIPE;
}

/* Standard output has been found closed. Raises the interruption that unwinds the running code
 * (the pending defect), unless the run has already ended. */
static void em_close_stdout(void) {
  em_stdout_closed = true;
  if (em_sched != NULL && em_state != NULL) {
    em_dup(em_state);
    em_sched->interrupt_launch(em_state);
  }
  em_throw(em_interrupted_new());
}

/* Hands what `stdout` holds to the host. False when standard output has been found closed. */
static bool em_flush_stdout(void) {
  if (em_stdout_closed) return false;
  if (em_stdout_lost) {
    em_close_stdout();
    return false;
  }
  errno = 0;
  if (fflush(stdout) != 0 && em_reader_gone(stdout)) {
    em_close_stdout();
    return false;
  }
  clearerr(stdout);
  return true;
}

void em_flush_stdout_before_wait(void) {
  if (em_stdout_closed || em_stdout_lost) return;
  errno = 0;
  if (fflush(stdout) != 0 && em_reader_gone(stdout)) em_stdout_lost = true;
  clearerr(stdout);
}

void em_write_stdout(const char *bytes, size_t n, bool newline) {
  if (em_stdout_closed) return;
  if (em_stdout_lost) {
    em_close_stdout();
    return;
  }
  errno = 0;
  fwrite(bytes, 1, n, stdout);
  if (newline) fputc('\n', stdout);
  if (em_reader_gone(stdout)) em_close_stdout();
}

void em_write_stderr(const char *bytes, size_t n, bool newline) {
  em_flush_stdout();
  if (em_stderr_closed) return;
  errno = 0;
  fwrite(bytes, 1, n, stderr);
  if (newline) fputc('\n', stderr);
  if (em_reader_gone(stderr)) em_stderr_closed = true;
}

/* ---- The program ---- */

static bool em_started = false;

/* Opens `/dev/null` for each standard stream that is closed: reading it gives an empty input, and what
 * is written to it is discarded. Otherwise the wake pipe, or a file opened later, would get its
 * number. */
static void em_open_closed_streams(void) {
  for (int fd = STDIN_FILENO; fd <= STDERR_FILENO; fd++) {
    if (fcntl(fd, F_GETFD) != -1 || errno != EBADF) continue;
    /* The streams below are open, so this is the lowest free number, which `open` gives. */
    if (open("/dev/null", O_RDWR) < 0) {
      perror("emela: /dev/null");
      abort();
    }
  }
}

/* The arguments of the process after the name of the program (`Args` of `Std.Process`). */
static int em_argc = 0;
static char **em_argv = NULL;

void em_start(int argc, char **argv) {
  if (em_started) return;
  em_started = true;
  /* A write to a closed pipe fails with EPIPE instead (`[target.native.run]`), also of the messages
   * below. */
  signal(SIGPIPE, SIG_IGN);
  em_open_closed_streams();
  if (argc > 1 && argv != NULL) {
    em_argc = argc - 1;
    em_argv = argv + 1;
  }
  em_loop_init();
}

/* For the bundled `std/process.c`: the number of arguments, and the argument at `i` (from 0). */
int32_t em_arg_count(void) { return em_argc > INT32_MAX ? INT32_MAX : (int32_t)em_argc; }

const char *em_arg_at(int32_t i) { return i >= 0 && i < em_argc ? em_argv[i] : ""; }

/* The exit code of a `main` that returns an `ExitCode` (`[dyn.error]`), set by the bundled
 * `std/process.c` after main has returned. `em_exit` returns it when the run did not end with an
 * error, a defect or an interruption, and the leak check (99) still wins. */
static int32_t em_main_exit_code = 0;

void em_set_exit_code(int32_t code) { em_main_exit_code = code; }

/* ---- Exported functions (`[target.native.export]`) ---- */

void em_export_enter(const char *function) {
  if (em_in_run) {
    fflush(stdout);
    fprintf(stderr, "defect: exported function `%s` was called while Emela code is running\n", function);
    fflush(stderr);
    exit(EM_EXIT_DEFECT);
  }
  em_start(0, NULL);
}

void em_export_leave(void) {
  if (em_defect != NULL) exit(em_exit(NULL));
}

em_ref em_from_export_string(const char *s, const char *function) {
  if (s == NULL) {
    char msg[256];
    snprintf(msg, sizeof msg, "exported function `%s` was given NULL", function);
    em_raise_cstr(msg);
    return NULL;
  }
  size_t n = strlen(s);
  char *copy = malloc(n + 1);
  if (copy == NULL) em_out_of_memory();
  memcpy(copy, s, n + 1);
  return em_from_host_string(copy, function);
}

em_ref em_from_export_bytes(const uint8_t *data, size_t len, const char *function) {
  if (data == NULL && len > 0) {
    em_bytes_defect("exported function", function, "was given NULL");
    return NULL;
  }
  if (len > EM_BYTES_MAX) {
    em_bytes_defect("exported function", function, "was given more bytes than a Bytes can hold");
    return NULL;
  }
  return em_str_from(data == NULL ? "" : (const char *)data, len);
}

em_bytes em_to_export_bytes(em_ref b) {
  em_bytes r = {NULL, EM_STR_LEN(b)};
  if (r.len > 0) {
    r.data = malloc(r.len);
    if (r.data == NULL) em_out_of_memory();
    memcpy(r.data, EM_STR_BYTES(b), r.len);
  }
  em_drop(b);
  return r;
}

char *em_to_export_string(em_ref s) {
  const char *bytes = em_cstr(s);
  if (bytes == NULL) {
    em_drop(s);
    return NULL;
  }
  size_t n = EM_STR_LEN(s);
  char *copy = malloc(n + 1);
  if (copy == NULL) em_out_of_memory();
  memcpy(copy, bytes, n + 1);
  em_drop(s);
  return copy;
}

/* ---- Tests (`[test.command]`) ---- */

#define EM_TEST_EVENT "\x1e" "emela-test "

static void em_json_string(const char *s, size_t n) {
  putchar('"');
  for (size_t i = 0; i < n; i++) {
    unsigned char c = (unsigned char)s[i];
    if (c == '"' || c == '\\') {
      putchar('\\');
      putchar(c);
    } else if (c == '\n') {
      fputs("\\n", stdout);
    } else if (c < 0x20 || c == 0x7F) {
      printf("\\u%04x", c);
    } else {
      putchar(c);
    }
  }
  putchar('"');
}

void em_test_start(void) {
  fputs(EM_TEST_EVENT "{\"event\":\"start\"}\n", stdout);
  fflush(stdout);
}

void em_test_result(const char *name) {
  const char *outcome = "ok";
  em_ref message = NULL, at = NULL;
  if (em_is_interrupted(em_defect)) {
    outcome = "interrupted";
    em_drop(em_defect);
    em_defect = NULL;
  } else if (em_defect != NULL) {
    outcome = "defect";
    em_dup(em_defect_message(em_defect));
    message = em_defect_message(em_defect);
    at = em_defect->slots[EM_DEFECT_LOCATION].p;
    em_drop(em_defect);
    em_defect = NULL;
  } else if (em_failure != NULL) {
    outcome = "error";
    em_ref e = em_failure;
    em_failure = NULL;
    message = em_show_failure(e);
    if (em_defect != NULL) {
      em_drop(message);
      em_dup(em_defect_message(em_defect));
      message = em_defect_message(em_defect);
      em_drop(em_defect);
      em_defect = NULL;
    }
  }
  em_notes_clear();
  fputs(EM_TEST_EVENT "{\"event\":\"result\",\"name\":", stdout);
  em_json_string(name, strlen(name));
  printf(",\"outcome\":\"%s\"", outcome);
  if (message != NULL) {
    fputs(",\"message\":", stdout);
    em_json_string(EM_STR_BYTES(message), EM_STR_LEN(message));
    if (at != NULL) {
      fputs(",\"location\":", stdout);
      em_json_string(EM_STR_BYTES(at), EM_STR_LEN(at));
    }
    em_drop(message);
  }
  fputs("}\n", stdout);
  fflush(stdout);
}

void em_test_done(void) {
  fputs(EM_TEST_EVENT "{\"event\":\"done\"}\n", stdout);
  fflush(stdout);
}

static void em_write_line(FILE *f, const char *prefix, em_ref s) {
  (void)f;
  em_write_stderr(prefix, strlen(prefix), s == NULL);
  if (s != NULL) em_write_stderr(EM_STR_BYTES(s), EM_STR_LEN(s), true);
}

int em_exit(void (*cleanup)(void)) {
  int code = em_main_exit_code;
  em_flush_stdout();
  if (em_stdout_closed) {
    /* However main ended, after a write to a closed standard output (`[api.std.process]`). */
    code = EM_EXIT_CLOSED_STDOUT;
    if (em_failure != NULL) {
      em_drop(em_failure);
      em_failure = NULL;
    }
  } else if (em_is_interrupted(em_defect)) {
    em_write_line(stderr, "interrupted", NULL);
    code = EM_EXIT_INTERRUPTED;
  } else if (em_defect != NULL) {
    em_write_line(stderr, "defect: ", em_defect_message(em_defect));
    code = EM_EXIT_DEFECT;
  } else if (em_failure != NULL) {
    em_ref e = em_failure;
    em_failure = NULL;
    em_ref s = em_show_failure(e);
    em_write_line(stderr, "error: ", s);
    em_drop(s);
    code = EM_EXIT_ERROR;
  }
  em_drop(em_defect);
  em_defect = NULL;
  em_notes_clear();
  if (cleanup != NULL) cleanup();
  em_drop(em_state);
  em_state = NULL;
  em_flush_stdout();
  if (em_stdout_closed) code = EM_EXIT_CLOSED_STDOUT;
#ifdef EMELA_LEAK_CHECK
  bool check = true;
#else
  const char *env = getenv("EMELA_LEAK_CHECK");
  bool check = env != NULL && *env != '\0';
#endif
  if (check && em_live != 0) {
    fprintf(stderr, "emela: leak check: %" PRId64 " allocations are still live\n", em_live);
    code = EM_EXIT_LEAK;
  }
  fflush(stderr);
  return code;
}

/* Last, since it uses the static helpers above. */
#include "emela_unicode.inc"
