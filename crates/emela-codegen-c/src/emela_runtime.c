/* The Emela C runtime. See emela_runtime.h for the value representation.
 *
 * Builtins follow the JS runtime (crates/emela-codegen-js/src/runtime.mjs) exactly: the same
 * results, the same defect messages. */
/* poll(2), pipe(2), clock_gettime and pthreads for the event loop (spec 12.6). */
#define _POSIX_C_SOURCE 200809L
#if defined(__APPLE__)
#define _DARWIN_C_SOURCE
#endif

#include "emela_runtime.h"

#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

/* The exit codes of spec appendix B. */
#define EM_EXIT_ERROR 1
#define EM_EXIT_DEFECT 101
/* A leak found by the check at exit (EMELA_LEAK_CHECK). */
#define EM_EXIT_LEAK 99
/* The run was unwound as interrupted (spec 14.5). */
#define EM_EXIT_INTERRUPTED 130
/* A write to a standard output whose reader has closed it ended the program
 * (`[api.std.process]`): 128 + SIGPIPE, which the runtime ignores. */
#define EM_EXIT_CLOSED_STDOUT 141

em_ref em_defect = NULL;
em_ref em_failure = NULL;

/* The number of live heap objects, for the leak check. */
static int64_t em_live = 0;
/* The name of the handler retired last: the release that raised a defect while another one was
 * unwinding names it in the note (spec 14.4). */
static em_ref em_last_retired = NULL;

/* Defined with the fibers below. */
static bool em_is_interrupted(em_ref x);
static em_ref em_show_failure(em_ref e);
static void em_notes_clear(void);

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
 * number of slots its descriptor has, because that is all `em_free` knows. Only fixed-size
 * objects therefore come from a bin: strings, arrays, evidence tables, runtime objects and host
 * boxes keep malloc and free.
 *
 * There is one bin per slot count from 0 to EM_BIN_MAX, so blocks of 16 to 256 bytes in steps of
 * 8. A bin is LIFO, and blocks are neither split nor merged. em_live counts objects, not blocks,
 * and does not change. */
#define EM_BIN_MAX 30

static em_ref em_bins[EM_BIN_MAX + 1];

/* Returns the dead block `x` to its bin, or to malloc. */
static void em_release_block(em_ref x) {
  const em_desc *d = x->hdr.desc;
  if (d->kind == EM_KIND_FIELDS && d->nfields <= EM_BIN_MAX) {
    x->hdr.u.next = em_bins[d->nfields];
    em_bins[d->nfields] = x;
  } else {
    free(x);
  }
}

em_ref em_alloc(const em_desc *desc, size_t nslots) {
#ifdef EMELA_ALLOC_STATS
  em_stat_count(desc);
#endif
  /* A fixed-size object takes the bin of its descriptor's slot count. `em_alloc` is called for
   * EM_KIND_FIELDS with nslots equal to nfields (cons cells, Some, boxes, records, tuples,
   * closures, error values, frame shells, and the copy of a defect); a call that disagrees is not
   * binned, and is allocated at least as large as the class it returns to. */
  size_t slots = nslots;
  bool binned = false;
  if (desc->kind == EM_KIND_FIELDS && desc->nfields <= EM_BIN_MAX) {
    binned = nslots == desc->nfields;
    slots = nslots > desc->nfields ? nslots : desc->nfields;
  }
  em_ref o = NULL;
  if (binned && em_bins[slots] != NULL) {
    o = em_bins[slots];
    em_bins[slots] = o->hdr.u.next;
  } else {
    o = malloc(sizeof(em_hdr) + slots * sizeof(em_word));
    if (o == NULL) em_out_of_memory();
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
  em_ref stack = o;
  o->hdr.u.next = NULL;
  while (stack != NULL) {
    em_ref x = stack;
    stack = x->hdr.u.next;
    const em_desc *d = x->hdr.desc;
#define EM_RELEASE_CHILD(c)                                           \
  do {                                                               \
    em_ref c_ = (c);                                                 \
    if (c_ != NULL && c_->hdr.u.h.rc != 0 && --c_->hdr.u.h.rc == 0) { \
      c_->hdr.u.next = stack;                                        \
      stack = c_;                                                    \
    }                                                                \
  } while (0)
    switch (d->kind) {
      case EM_KIND_FIELDS:
        for (uint32_t i = 0; i < d->nfields; i++) {
          if (d->refs[i]) EM_RELEASE_CHILD(x->slots[i].p);
        }
        break;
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
    em_live--;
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

em_ref em_host_box(void *h) {
  em_ref o = em_alloc(&em_desc_host, 1);
  o->slots[0].h = h;
  return o;
}

/* ---- Strings ---- */

#define EM_STR_LEN(s) ((size_t)(s)->slots[0].l)
#define EM_STR_BYTES(s) ((char *)&(s)->slots[1])

static em_ref em_str_alloc(size_t len) {
  em_ref s = em_alloc(&em_desc_string, 1 + (len + 1 + sizeof(em_word) - 1) / sizeof(em_word));
  s->slots[0].l = (int64_t)len;
  EM_STR_BYTES(s)[len] = '\0';
  return s;
}

static em_ref em_str_from(const char *bytes, size_t len) {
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

/* By bytes: the order of UTF-8 bytes is the order of code points (spec 16.2). */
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
 * where the C library does not say: such a String is always reallocated to the exact length
 * doubled, which keeps an append loop linear. */
#if defined(__APPLE__)
#include <malloc/malloc.h>
#define EM_USABLE_SIZE(p) malloc_size(p)
#elif defined(__GLIBC__)
#include <malloc.h>
#define EM_USABLE_SIZE(p) malloc_usable_size(p)
#else
#define EM_USABLE_SIZE(p) ((size_t)0)
#endif

/* `a` followed by `b`, consuming `a` (the caller drops its reference to `a` here). A uniquely
 * owned heap `a` (count 1) is grown in place: its block is extended geometrically, so a loop that
 * appends to an accumulator copies each byte a constant number of times. A shared or static `a`
 * is copied as `em_string_append` does and then released. `b` is borrowed. */
em_ref em_string_append_owned(em_ref a, em_ref b) {
  size_t na = EM_STR_LEN(a), nb = EM_STR_LEN(b);
  if (nb == 0) return a;
  if (a->hdr.u.h.rc != 1 || na == 0) {
    em_ref s = em_string_append(a, b);
    em_drop(a);
    return s;
  }
  size_t need = sizeof(em_hdr) + sizeof(em_word) + na + nb + 1;
  size_t have = EM_USABLE_SIZE(a);
  if (have < need) {
    size_t grow = sizeof(em_hdr) + sizeof(em_word) + 2 * (na + nb) + 1;
    em_ref s = realloc(a, grow);
    if (s == NULL) em_out_of_memory();
    a = s;
  }
  memcpy(EM_STR_BYTES(a) + na, EM_STR_BYTES(b), nb);
  a->slots[0].l = (int64_t)(na + nb);
  EM_STR_BYTES(a)[na + nb] = '\0';
  return a;
}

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

/* The byte offset of the first `sub` in `s` at or after `from`, or -1. */
static int64_t em_find(em_ref s, em_ref sub, size_t from) {
  size_t n = EM_STR_LEN(s), m = EM_STR_LEN(sub);
  const char *hay = EM_STR_BYTES(s), *needle = EM_STR_BYTES(sub);
  if (m == 0) return (int64_t)from;
  if (m > n) return -1;
  for (size_t i = from; i + m <= n; i++) {
    if (hay[i] == needle[0] && memcmp(hay + i, needle, m) == 0) return (int64_t)i;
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
  em_list_builder b = {NULL, NULL};
  size_t n = EM_STR_LEN(s), m = EM_STR_LEN(sep);
  const char *bytes = EM_STR_BYTES(s);
  /* Grapheme clusters (spec 16.2), the same as `String.chars`. */
  if (m == 0) return em_string_chars(s);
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
  em_buf b = {NULL, 0, 0};
  for (em_ref p = parts; p != NULL; p = p->slots[1].p) {
    if (p != parts) em_buf_put(&b, EM_STR_BYTES(sep), EM_STR_LEN(sep));
    em_ref part = p->slots[0].p;
    em_buf_put(&b, EM_STR_BYTES(part), EM_STR_LEN(part));
  }
  return em_buf_finish(&b);
}

/* The 25 characters with the Unicode White_Space property (spec 16.2). */
static bool em_is_white_space(uint32_t c) {
  return (c >= 0x09 && c <= 0x0D) || c == 0x20 || c == 0x85 || c == 0xA0 || c == 0x1680 ||
         (c >= 0x2000 && c <= 0x200A) || c == 0x2028 || c == 0x2029 || c == 0x202F ||
         c == 0x205F || c == 0x3000;
}

em_ref em_string_trim(em_ref s) {
  const unsigned char *bytes = (const unsigned char *)EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s), start = 0, end = n;
  while (start < end) {
    uint32_t cp;
    size_t len = em_utf8_next(bytes, start, &cp);
    if (!em_is_white_space(cp)) break;
    start += len;
  }
  while (end > start) {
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
  em_buf out = {NULL, 0, 0};
  for (em_ref p = parts; p != NULL; p = p->slots[1].p) {
    em_ref part = p->slots[0].p;
    em_buf_put(&out, EM_STR_BYTES(part), EM_STR_LEN(part));
  }
  return em_buf_finish(&out);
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

em_ref em_int_to_string(int32_t n) {
  char buf[16];
  snprintf(buf, sizeof buf, "%" PRId32, n);
  return em_str_cstr(buf);
}

em_ref em_int64_to_string(int64_t n) {
  char buf[24];
  snprintf(buf, sizeof buf, "%" PRId64, n);
  return em_str_cstr(buf);
}

/* `Int.parse`: decimal digits with an optional sign, within the Int range. */
em_ref em_int_parse(em_ref s) {
  const char *p = EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s), i = 0;
  bool negative = false;
  if (i < n && (p[i] == '+' || p[i] == '-')) negative = p[i++] == '-';
  if (i == n) return EM_NONE;
  int64_t v = 0;
  for (; i < n; i++) {
    if (p[i] < '0' || p[i] > '9') return EM_NONE;
    if (v <= 2147483648LL) v = v * 10 + (p[i] - '0');
  }
  if (negative) v = -v;
  if (v < -2147483648LL || v > 2147483647LL) return EM_NONE;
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

em_ref em_uint_to_string(int32_t n) {
  char buf[16];
  snprintf(buf, sizeof buf, "%" PRIu32, (uint32_t)n);
  return em_str_cstr(buf);
}

em_ref em_uint64_to_string(int64_t n) {
  char buf[24];
  snprintf(buf, sizeof buf, "%" PRIu64, (uint64_t)n);
  return em_str_cstr(buf);
}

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

/* JS `Number.prototype.toString` (the shortest digits that read back as the same number), with
 * `.0` added to a finite integral value (spec 10.6). For a precision p, `%.*e` writes the
 * nearest p-digit decimal, but that is not always the shortest round-tripping one. At a power
 * of two x the rounding interval reaches half an ulp above x and only a quarter of an ulp
 * below, so the nearest p-digit decimal can sit just below x while the p-digit decimal one
 * unit up lies inside. That asymmetry exists only at a normal power of two: elsewhere the
 * interval is symmetric, and a nearest candidate outside it has both neighbours outside. Each
 * precision therefore tests the nearest candidate first and then, at a normal power of two,
 * its upward neighbour; testing the nearest first also keeps the tie-break on the closest
 * value. */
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
  bool power_of_two = (bits & ((1ULL << 52) - 1)) == 0 && ((bits >> 52) & 0x7ff) != 0;
  char buf[40], up[40];
  for (int p = 1; p <= 17; p++) {
    snprintf(buf, sizeof buf, "%.*e", p - 1, x);
    if (strtod(buf, NULL) == x) break;
    if (!power_of_two) continue;
    em_next_decimal(buf, up, sizeof up);
    if (strtod(up, NULL) == x) {
      memcpy(buf, up, sizeof up);
      break;
    }
  }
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
  w.f = strtod(p, NULL);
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

int32_t em_float_floor(double x) { return em_float_to_int(x, floor(x)); }
int32_t em_float_ceil(double x) { return em_float_to_int(x, ceil(x)); }
/* 0.5 rounds away from zero (spec 16.1). */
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

/* A string as written in source (spec 10.6): `"`, `\`, `#` before `{`, and control characters
 * are escaped as the JS runtime's `$showString` does. */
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

void em_raise(em_ref msg) {
  if (em_defect == NULL) {
    em_dup(msg);
    em_defect = msg;
    return;
  }
  /* A release failing while a defect unwinds (spec 14.4): a note of the first one. */
  em_ref first = em_defect;
  em_dup(msg);
  em_defect = msg;
  em_defect_resume(first);
}

/* The locations of failed asserts (spec 13.2): static Strings, numbered from 1 in the order they
 * were first raised. A defect's `aux` holds the number of its location above the
 * self-reference bit, so that the location travels with the defect through `defect_take`, a note
 * and `defect_resume`, however many defects nested cleanups take and restore. */
static em_ref *em_locations = NULL;
static uint32_t em_location_count = 0;

#define EM_AUX_SELF_REFERENCE 1u
#define EM_AUX_LOCATION(aux) ((aux) >> 1)

void em_raise_at(em_ref msg, em_ref at) {
  uint32_t n = 0;
  for (uint32_t i = 0; i < em_location_count; i++) {
    if (em_locations[i] == at) {
      n = i + 1;
      break;
    }
  }
  if (n == 0) {
    em_ref *grown = realloc(em_locations, (em_location_count + 1) * sizeof *em_locations);
    if (grown == NULL) em_out_of_memory();
    em_locations = grown;
    em_locations[em_location_count++] = at;
    n = em_location_count;
  }
  /* A new string, so that marking it cannot affect another use of the message. */
  em_ref d = em_str_from(EM_STR_BYTES(msg), EM_STR_LEN(msg));
  d->hdr.u.h.aux = n << 1;
  em_raise(d);
  em_drop(d);
}

/* The location of the defect `d` (a static String), or NULL. */
static em_ref em_defect_location(em_ref d) {
  uint32_t n = EM_AUX_LOCATION(d->hdr.u.h.aux);
  return n == 0 ? NULL : em_locations[n - 1];
}

void em_raise_cstr(const char *msg) {
  em_ref s = em_str_cstr(msg);
  em_raise(s);
  em_drop(s);
}

/* em_raise, taking the reference to `d` (a String, or an interruption). */
static void em_raise_take(em_ref d) {
  em_raise(d);
  em_drop(d);
}

em_ref em_defect_take(void) {
  em_ref d = em_defect;
  em_defect = NULL;
  if (d == NULL) d = em_str_cstr("");
  return d;
}

void em_defect_resume(em_ref d) {
  em_ref later = em_defect;
  em_defect = d;
  if (later == NULL) return;
  /* Unwinding as interrupted: a defect of the cleanup replaces the interruption, and so does an
   * interruption (a suspend operation of a release dropped). Unwinding a defect: an
   * interruption of the cleanup is no note (spec 14.4). */
  if (em_is_interrupted(d)) {
    em_drop(d);
    em_defect = later;
    return;
  }
  if (em_is_interrupted(later)) {
    em_drop(later);
    return;
  }
  em_buf b = {NULL, 0, 0};
  em_buf_put(&b, EM_STR_BYTES(d), EM_STR_LEN(d));
  em_buf_puts(&b, "\nnote: the release of handler ");
  if (em_last_retired != NULL) {
    em_buf_put(&b, EM_STR_BYTES(em_last_retired), EM_STR_LEN(em_last_retired));
  }
  em_buf_puts(&b, " also failed: ");
  em_buf_put(&b, EM_STR_BYTES(later), EM_STR_LEN(later));
  em_defect = em_buf_finish(&b);
  /* The note keeps the first defect's self-reference marker (spec 5.6) and location (`aux`). */
  em_defect->hdr.u.h.aux = d->hdr.u.h.aux;
  em_drop(d);
  em_drop(later);
}

void em_retire(em_ref handler, em_ref name) {
  (void)handler;
  em_dup(name);
  em_drop(em_last_retired);
  em_last_retired = name;
}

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
      em_raise(c->defect);
      return false;
    case 1: {
      char msg[256];
      snprintf(msg, sizeof msg, "const %s refers to itself while being evaluated", c->name);
      /* Bit 0 of `aux` marks the self-reference defect. The string is new, so no other use sees
       * the marker; it travels through `defect_take`, a note and `defect_resume` (spec 5.6). */
      em_ref self = em_str_cstr(msg);
      self->hdr.u.h.aux = EM_AUX_SELF_REFERENCE;
      em_raise(self);
      em_drop(self);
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
  if (em_is_interrupted(em_defect) || (em_defect->hdr.u.h.aux & EM_AUX_SELF_REFERENCE) != 0) {
    c->state = 0;
    return;
  }
  em_buf b = {NULL, 0, 0};
  em_buf_puts(&b, "while evaluating const ");
  em_buf_puts(&b, c->name);
  em_buf_puts(&b, ": ");
  em_buf_put(&b, EM_STR_BYTES(em_defect), EM_STR_LEN(em_defect));
  uint32_t aux = em_defect->hdr.u.h.aux;
  em_drop(em_defect);
  em_defect = em_buf_finish(&b);
  /* The remembered defect keeps the location of a failed assert. */
  em_defect->hdr.u.h.aux = aux;
  em_dup(em_defect);
  c->defect = em_defect;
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

/* ---- Suspension and fibers (spec chapter 11, 14.5) ----
 *
 * This follows the JS runtime's scheduler (crates/emela-codegen-js/src/runtime.mjs: `$Root`,
 * `$Fiber`, `$Scope`, `$performOp`) step by step, so that both targets switch fibers in the same
 * order. Continuations are lists of frames (see the header) instead of generators:
 *
 * - A run (`em_root`: main or one test) is a scheduler of fibers on one thread. Jobs run in the
 *   order they are queued. A fiber woken by another (a child that ended, a completed Deferred, a
 *   resume from another fiber) is queued and runs after the running one suspends.
 * - A suspension starts at a request: a fairness yield, a `suspend fn` operation not resumed in
 *   place, or a fiber operation that waits. The request makes a wait (`em_wait`) and sets
 *   `em_suspending`; the frames bubble up, and the driver loop (`em_advance`) attaches the
 *   captured frames to the wait. Waking the wait continues them, on the spot within the same
 *   fiber (spec 14.5, item 4) or as a queued job.
 * - An interruption is delivered as the pending defect (an `em_desc_interrupted` object), so the
 *   defect landings of the Heap IR unwind it and run the releases. A continuation abandoned while
 *   suspended (the run stalls, the fiber is interrupted) is resumed with it.
 * - Where the host's event loop would wait for timers and I/O (`em_run`), the C event loop runs
 *   (see "`suspend fn` external functions and the event loop" below).
 * - The fairness budget and the passes through the host are the JS runtime's too: a fiber
 *   yields after EM_BUDGET suspending calls, and every EM_HOST_EVERY-th yield goes to the
 *   `later` queue, which runs after a turn of the event loop that does not wait (JS:
 *   `setImmediate`). */

#define EM_BUDGET 1000
#define EM_HOST_EVERY 16

enum { EM_VALUE = 0, EM_FAIL = 1, EM_THROW = 2 };

/* What a continuation goes on with: a value, a failure (the error) or a thrown defect or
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

static bool em_vec_has(const em_vec *v, const void *x) {
  for (size_t i = 0; i < v->len; i++) {
    if (v->items[i] == x) return true;
  }
  return false;
}

/* Removes every occurrence, keeping the order. */
static void em_vec_remove(em_vec *v, const void *x) {
  size_t k = 0;
  for (size_t i = 0; i < v->len; i++) {
    if (v->items[i] != x) v->items[k++] = v->items[i];
  }
  v->len = k;
}

static void em_vec_free(em_vec *v) {
  free(v->items);
  v->items = NULL;
  v->len = v->cap = 0;
}

/* A vector whose elements remember their position, so that one is taken out in constant time and
 * the others keep their order: the run's fibers and a scope's children, of which a program may
 * have many thousands, each removed once. A removed element leaves a hole (NULL), which readers
 * skip; `live` counts the elements that are not holes. The holes are squeezed out on a push once
 * they are the majority, which keeps the order and updates the positions, and costs constant
 * time per removal on average. `at` is the offset of the `size_t` position field in an element. */
typedef struct em_ivec {
  void **items;
  size_t len, cap, live;
} em_ivec;

#define EM_IVEC_AT(x, at) (*(size_t *)((char *)(x) + (at)))

static void em_ivec_push(em_ivec *v, void *x, size_t at) {
  if (v->len > 16 && v->live * 2 < v->len) {
    size_t k = 0;
    for (size_t i = 0; i < v->len; i++) {
      void *y = v->items[i];
      if (y == NULL) continue;
      EM_IVEC_AT(y, at) = k;
      v->items[k++] = y;
    }
    v->len = k;
  }
  if (v->len == v->cap) {
    size_t cap = v->cap == 0 ? 8 : v->cap * 2;
    void **items = realloc(v->items, cap * sizeof(void *));
    if (items == NULL) em_out_of_memory();
    v->items = items;
    v->cap = cap;
  }
  EM_IVEC_AT(x, at) = v->len;
  v->items[v->len++] = x;
  v->live++;
}

/* Takes `x` out, if it is in `v`. */
static void em_ivec_remove(em_ivec *v, void *x, size_t at) {
  size_t i = EM_IVEC_AT(x, at);
  if (i < v->len && v->items[i] == x) {
    v->items[i] = NULL;
    v->live--;
  }
}

static void em_ivec_free(em_ivec *v) {
  free(v->items);
  v->items = NULL;
  v->len = v->cap = v->live = 0;
}

/* Calls the closure `f` with no arguments, or with `a`, returning a value of `repr`. */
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

static em_word em_call1(em_ref f, em_ref a, int32_t repr) {
  em_fnptr fn = em_closure_fn(f);
  em_word w = em_zero();
  switch (repr) {
    case EM_REPR_I32:
      w.i = ((int32_t (*)(em_ref, em_ref))fn)(f, a);
      break;
    case EM_REPR_I64:
      w.l = ((int64_t (*)(em_ref, em_ref))fn)(f, a);
      break;
    case EM_REPR_F64:
      w.f = ((double (*)(em_ref, em_ref))fn)(f, a);
      break;
    case EM_REPR_REF:
      w.p = ((em_ref (*)(em_ref, em_ref))fn)(f, a);
      break;
    default:
      ((void (*)(em_ref, em_ref))fn)(f, a);
      break;
  }
  return w;
}

/* A value of `Any` (owned) as a value of `repr`: a reference is itself, anything else is boxed. */
static em_word em_unbox(em_ref any, int32_t repr) {
  if (repr == EM_REPR_REF) {
    em_word w;
    w.p = any;
    return w;
  }
  em_word w = repr == EM_REPR_VOID ? em_zero() : any->slots[0];
  em_drop(any);
  return w;
}

/* ---- Interruptions, causes and Exit ---- */

static const uint8_t em_refs_frame1[4] = {0, 0, 1, 0};
static const uint8_t em_refs_cause[2] = {0, 1};

/* An interruption (`$Interrupted`), pending as a defect: slot 0 the scope whose body it unwinds,
 * or NULL for the whole fiber. */
static const em_desc em_desc_interrupted = {EM_KIND_FIELDS, 1, 0, -1, "interrupted", NULL,
                                            em_refs_one, 0, NULL};
/* A `Cause[E]`: slot 0 the kind (CauseKind's tag), slot 1 the error (Fail) or the defect
 * message (Die). */
static const em_desc em_desc_cause = {EM_KIND_FIELDS, 2, 0, -1, "Cause", NULL, em_refs_cause,
                                      0, NULL};
/* `Exit`: `Success(A)` is 0, `Failure(Cause[E])` is 1. */
static const em_desc em_desc_success_val = {EM_KIND_FIELDS, 1, 0, -1, "Success", NULL,
                                            em_refs_none, 0, NULL};
static const em_desc em_desc_success_ref = {EM_KIND_FIELDS, 1, 0, -1, "Success", NULL,
                                            em_refs_one, 0, NULL};
static const em_desc em_desc_failure = {EM_KIND_FIELDS, 1, 1, -1, "Failure", NULL, em_refs_one,
                                        0, NULL};

/* `CauseKind` (`Fail`, `Die`). How an interrupted fiber ended is kept as a third kind, which is
 * never a value of `CauseKind` (an interruption is not a cause, `[task.cause]`). */
enum { EM_CAUSE_FAIL = 0, EM_CAUSE_DIE = 1, EM_CAUSE_INTERRUPT = 2 };

static bool em_is_interrupted(em_ref x) {
  return x != NULL && x->hdr.desc == &em_desc_interrupted;
}

static em_ref em_interrupted_new(em_ref scope) {
  em_ref o = em_alloc(&em_desc_interrupted, 1);
  em_dup(scope);
  o->slots[0].p = scope;
  return o;
}

/* Takes `value` (the error or the defect, or NULL). */
static em_ref em_cause_new(int32_t kind, em_ref value) {
  em_ref c = em_alloc(&em_desc_cause, 2);
  c->slots[0].l = 0;
  c->slots[0].i = kind;
  c->slots[1].p = value;
  return c;
}

/* The cause of how a fiber ended, or NULL for a value. */
static em_ref em_cause_of(em_input in) {
  switch (in.mode) {
    case EM_FAIL:
      em_dup(in.value.p);
      return em_cause_new(EM_CAUSE_FAIL, in.value.p);
    case EM_THROW:
      if (em_is_interrupted(in.value.p)) return em_cause_new(EM_CAUSE_INTERRUPT, NULL);
      em_dup(in.value.p);
      return em_cause_new(EM_CAUSE_DIE, in.value.p);
    default:
      return NULL;
  }
}

static em_ref em_exit_new(int32_t tag, em_word value, bool ref) {
  em_ref o = em_alloc(tag == 0 ? (ref ? &em_desc_success_ref : &em_desc_success_val)
                               : &em_desc_failure,
                      1);
  o->slots[0] = value;
  return o;
}

/* Notes of later failures shown after a failure (spec 11.2): the error values they belong to,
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

/* Adds the note to the error in `*slot`. A static error (a constructor without fields) is
 * copied first, so that the notes stay with this failure. */
static void em_notes_add(em_ref *slot, em_ref note) {
  em_ref e = *slot;
  if (e->hdr.u.h.rc == 0) {
    const em_desc *d = e->hdr.desc;
    em_ref copy = em_alloc(d, d->nfields);
    for (uint32_t i = 0; i < d->nfields; i++) {
      copy->slots[i] = e->slots[i];
      if (d->refs[i]) em_dup(copy->slots[i].p);
    }
    *slot = copy;
    e = copy;
  }
  for (size_t i = 0; i < em_note_errors.len; i++) {
    if (em_note_errors.items[i] == e) {
      em_ref old = em_note_lines.items[i];
      em_buf b = {NULL, 0, 0};
      em_buf_put(&b, EM_STR_BYTES(old), EM_STR_LEN(old));
      em_buf_puts(&b, "\n");
      em_buf_put(&b, EM_STR_BYTES(note), EM_STR_LEN(note));
      em_note_lines.items[i] = em_buf_finish(&b);
      em_drop(old);
      return;
    }
  }
  em_dup(e);
  em_dup(note);
  em_vec_push(&em_note_errors, e);
  em_vec_push(&em_note_lines, note);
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

em_ref em_cause_to_string(em_ref c) {
  switch (c->slots[0].i) {
    case EM_CAUSE_FAIL: {
      em_dup(c->slots[1].p);
      em_ref shown = em_show_failure(c->slots[1].p);
      em_buf b = {NULL, 0, 0};
      em_buf_puts(&b, "error: ");
      if (shown != NULL) em_buf_put(&b, EM_STR_BYTES(shown), EM_STR_LEN(shown));
      em_drop(shown);
      return em_buf_finish(&b);
    }
    default: {
      em_ref d = c->slots[1].p;
      em_buf b = {NULL, 0, 0};
      em_buf_puts(&b, "defect: ");
      em_buf_put(&b, EM_STR_BYTES(d), EM_STR_LEN(d));
      return em_buf_finish(&b);
    }
  }
}

int32_t em_cause_kind(em_ref c) { return c->slots[0].i; }

void em_cause_raise(em_ref c) {
  em_ref v = c->slots[1].p;
  em_dup(v);
  if (c->slots[0].i == EM_CAUSE_FAIL) em_failure = v;
  else em_raise_take(v);
}

/* Adds the later failure `other` as a note to the display of `first` (`[task.group]`). */
static void em_cause_note(em_ref first, em_ref other) {
  em_ref shown = em_cause_to_string(other);
  em_buf b = {NULL, 0, 0};
  em_buf_puts(&b, "note: another task also failed: ");
  em_buf_put(&b, EM_STR_BYTES(shown), EM_STR_LEN(shown));
  em_drop(shown);
  em_ref note = em_buf_finish(&b);
  switch (first->slots[0].i) {
    case EM_CAUSE_FAIL:
      em_notes_add(&first->slots[1].p, note);
      break;
    case EM_CAUSE_DIE: {
      em_ref d = first->slots[1].p;
      em_buf m = {NULL, 0, 0};
      em_buf_put(&m, EM_STR_BYTES(d), EM_STR_LEN(d));
      em_buf_puts(&m, "\n");
      em_buf_put(&m, EM_STR_BYTES(note), EM_STR_LEN(note));
      first->slots[1].p = em_buf_finish(&m);
      /* The defect keeps its markers (`aux`): the location of a failed assert. */
      first->slots[1].p->hdr.u.h.aux = d->hdr.u.h.aux;
      em_drop(d);
      break;
    }
    default:
      break;
  }
  em_drop(note);
}

/* ---- The scheduler's structures ---- */

typedef struct em_root em_root;
typedef struct em_fiber em_fiber;
typedef struct em_scope em_scope;
typedef struct em_perform em_perform;
/* A task's record (the host sees a handle, `em_task *`; see the event loop's section). */
typedef struct em_htask em_htask;

/* Who receives a continuation's result: the fiber (its main continuation), or the operation call
 * whose implementation it runs. An implementation waits only before it resumes: after resume it
 * does not suspend (E4305). */
enum { EM_END_MAIN, EM_END_IMPL };

/* What a wait waits for. */
enum { EM_WAIT_PAUSE, EM_WAIT_PERFORM, EM_WAIT_FIBER, EM_WAIT_HOST, EM_WAIT_KERNEL };

/* Code that `Std.Kernel` runs (see "The kernel"). */
typedef struct em_code em_code;
static em_code *em_code_cur = NULL;
/* How many wait for the host. */
static int em_code_waits = 0;
static void em_kernel_host_done(em_code *c, em_input in);
static void em_kernel_hold(int by);

/* A continuation waiting to be continued (JS: the `wait` of `$advance`). Counted by hand. */
typedef struct em_wait {
  int refs;
  int kind;
  /* In the run's list of waits: suspended and not yet taken or dropped. */
  bool live;
  /* A scope waiting for its children: not cut short when the run is unwound. */
  bool closing;
  em_ref chain;
  /* Counted through the fiber's handle. */
  em_fiber *fiber;
  int end;
  /* EM_END_IMPL: the operation call (counted). */
  em_perform *impl;
  /* A caller waiting for a resume: the operation call whose implementation is unwound when the
   * caller is dropped (counted). */
  em_perform *on_drop;
  /* EM_WAIT_HOST: the task of the `suspend fn` external function (not counted; the task counts
   * the wait). Cancelled when the wait is dropped. */
  em_htask *task;
  /* A wait in a line of the Semaphore or Queue `owner` (counted): `leave` takes it out of the
   * line when the wait is dropped (the fiber was interrupted while it waited, spec 11.9, 11.10).
   * A wait that is served is taken out of the line by whoever serves it. */
  void (*leave)(struct em_wait *w);
  em_ref owner;
  /* The code of `Std.Kernel` that waits for the host, instead of a fiber (not counted). */
  em_code *code;
  /* For `em_exhaustion` (`em_wait_on`): the operation waited for (a static string), the age of what
   * answers it, the name of its capability (a String, counted) and of its handler (a static
   * string). `counts`: only the program can answer it, so it counts in the scopes around it. */
  const char *op;
  int64_t seq;
  em_ref label;
  const char *driver;
  bool counts;
  struct em_wait *prev, *next;
} em_wait;

static void em_task_cancel(em_htask *t);

/* A waiter of join or of a Deferred. */
enum { EM_VERB_JOIN, EM_VERB_DEFERRED };

typedef struct em_watch {
  em_wait *w;
  int verb;
  int32_t repr;
} em_watch;

struct em_fiber {
  /* The handle (`Task[A]`), which owns this structure. */
  em_ref self;
  /* Its positions in the run's `fibers` and in its scope's `children` (`em_ivec`). */
  size_t root_at, scope_at;
  em_root *root;
  /* The scope it was forked into (its object counted), or NULL for the root fiber. */
  em_scope *scope;
  /* The innermost scope it is in: the last one whose body runs on it, or `scope` (not counted). */
  em_scope *inner;
  /* The main continuation's wait while it is suspended (not counted). */
  em_wait *wait;
  /* Interruptions not yet delivered: NULL (the whole fiber) or a scope whose body runs on it. */
  em_vec pending;
  bool unwinding;
  /* Scopes whose body unwinds by an interruption delivered to this fiber. */
  em_vec unwinds;
  /* Above 0 while it runs a release that may suspend or a scope waits for its children. */
  int holds;
  /* The scope of a background whose release waits for its tasks on this fiber (not counted). */
  em_scope *waiting;
  int scopes;
  int budget;
  bool ended;
  /* In the run's list of fibers, which counts it. */
  bool listed;
  /* Once ended: how (a child's value is `Any`, a reference). */
  em_input result;
  em_ref cause;
  em_vec watchers;
};

struct em_scope {
  /* The capability value (`fiber_scope`), which owns this structure. */
  em_ref self;
  /* The fiber its body runs on (not counted). */
  em_fiber *fiber;
  int depth;
  /* Children that have not ended (not counted: the run's list counts them). */
  em_ivec children;
  /* No more starts (a group only): the body ended or a task failed. A background does not close
   * (`[task.background]`). */
  bool closed;
  /* A background whose with was interrupted from outside after its body ended (the body unwound
   * by an interruption, or one arrived while the release waits). While the body runs,
   * `em_scope_interrupted` looks at the fiber instead. */
  bool interrupted;
  bool body_done;
  bool ended;
  /* A background (`[task.background]`): its tasks are not interrupted when the body ends or a
   * task fails. */
  bool background;
  /* The first failure (a Fail or Die cause) of the body or a child. */
  em_ref first;
  /* The scope's wait for its last child (counted). */
  em_wait *closer;
  /* For `em_exhaustion` (`$Scope`): the scope around this one (not counted), its age, the age of its
   * with, the fibers inside it, how many of them wait inside it, and whether it was exhausted. */
  em_scope *parent;
  int64_t seq, from;
  size_t total, blocked;
  bool exhausted;
};

/* What the exhaustion knows of a Deferred, a Semaphore or a Queue: its age and its name (a String,
 * counted, or NULL). The first field of each of them, since `em_fiber_label` takes any. */
typedef struct em_cell {
  int64_t seq;
  em_ref label;
} em_cell;

typedef struct em_deferred {
  em_cell cell;
  em_ref self;
  bool full;
  bool ref;
  em_word value;
  em_vec waiters;
} em_deferred;

enum {
  EM_JOB_ENTRY,
  EM_JOB_BEGIN,
  EM_JOB_RESUME,
  EM_JOB_GO,
  EM_JOB_INTERRUPT,
  EM_JOB_ROOT_THROW,
  EM_JOB_DROP_IMPL,
};

typedef struct em_job {
  int kind;
  em_wait *w;
  em_fiber *fiber;
  em_ref fn;
  em_input in;
  /* EM_JOB_RESUME of a fiber that was given what it waited for (permits, a value of a queue):
   * an interruption that arrived after the wake takes effect at its next suspension point
   * instead (`wake("served", …)` of the JS runtime). */
  bool served;
} em_job;

/* A call of a `suspend fn` operation (JS: the closures of `$performOp`). Counted by hand. */
struct em_perform {
  int refs;
  /* The run it belongs to (`em_run_id`): a resume after the run is ignored. */
  uint64_t run;
  char *where;
  /* Made inside a non-suspending function (spec 8.7). */
  bool sync;
  /* For the notes of an exhaustion: the names of the operation and the handler (static strings). */
  const char *op;
  const char *handler;
  /* The implementation is still being called in place. */
  bool sync_phase;
  bool used;
  bool prev_main;
  /* `em_cur_impl` of the caller (not counted: the strand that called holds it). */
  em_perform *prev_impl;
  /* What to continue with, passed during the call. */
  bool has_now;
  em_input now;
  /* The caller's wait once it suspended (counted). */
  em_wait *caller;
  /* The implementation's wait while it is suspended (counted). */
  em_wait *impl_wait;
  /* The implementation suspended, and has not ended. */
  bool impl_open;
  /* The caller was dropped while the implementation had not ended: the implementation is unwound,
   * and `after` (the job that unwinds the caller) runs once it has ended. */
  bool orphaned;
  em_job after;
};

typedef struct em_queue {
  em_job *items;
  size_t head;
  size_t len;
  size_t cap;
} em_queue;

struct em_root {
  bool over;
  bool running;
  bool has_result;
  em_input result;
  int32_t result_repr;
  em_word (*entry)(void);
  em_queue queue;
  /* Jobs that go through the host's event loop first (`setImmediate` in JS). */
  em_queue later;
  em_wait *first_wait, *last_wait;
  /* Fibers that have not ended (counted). */
  em_ivec fibers;
  int64_t pauses;
  /* The rest is used only with `em_exhaustion` (`$Root`). The root fiber (counted by `fibers` until
   * it ends); the tasks started by the running fiber, which become able to run when it stops; the
   * scopes that may be exhausted (their objects counted); whether the queue waits for a turn of the
   * event loop; and whether the defect of a global exhaustion is unwinding the root fiber. */
  em_fiber *main;
  em_queue started;
  em_vec suspects;
  bool paused;
  bool dying;
};

bool em_suspending = false;
static em_ref em_susp_head = NULL, em_susp_tail = NULL;
static em_wait *em_susp_wait = NULL;
/* Calls of suspending code from non-suspending functions under way (spec 8.7). */
static int em_sync_depth = 0;
/* A defect that ended the run of such a call (a failure after resume): its result. */
static em_ref em_sync_defect = NULL;
/* The fiber being stepped, and whether its main continuation runs (not an operation's). */
static em_fiber *em_cur = NULL;
static bool em_cur_main = false;
/* The operation call whose implementation the current strand is, or NULL (not counted). */
static em_perform *em_cur_impl = NULL;
static em_root *em_root_cur = NULL;
static uint64_t em_run_id = 0;

/* ---- Exhaustion (experimental `generator`, the proposal `exhaustion`) ----
 *
 * The same as the section of this name of the JS runtime, which explains it: nothing yields for
 * fairness, a scope whose fibers all wait for something answered inside it is exhausted, and a launch
 * that stalls while something waits is exhausted as a whole. */
bool em_exhaustion = false;
static int64_t em_ages = 0;
enum { EM_HOST_SWITCHES = 1000, EM_NOTES = 10 };

static void em_root_settle(em_root *r);
static void em_block(em_root *r, em_wait *w, int by);

static em_scope *em_scope_of(em_ref o) { return (em_scope *)o->slots[0].h; }
static em_fiber *em_fiber_of(em_ref o) { return (em_fiber *)o->slots[0].h; }

/* ---- Frames and the captured continuation ---- */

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

/* Starts a suspension at the request `w` (NULL: the run is over, and what bubbles up is dropped
 * without being resumed). */
static void em_suspend_on(em_wait *w) {
  em_suspending = true;
  em_susp_wait = w;
  em_susp_head = em_susp_tail = NULL;
}

/* Takes the bubbled suspension: the captured frames (innermost first, the outermost's next is
 * `rest`) and its request. */
static em_wait *em_take_suspension(em_ref rest, em_ref *chain) {
  em_wait *w = em_susp_wait;
  if (em_susp_tail != NULL) {
    em_susp_tail->slots[2].p = rest;
    *chain = em_susp_head;
  } else {
    *chain = rest;
  }
  em_suspending = false;
  em_susp_wait = NULL;
  em_susp_head = em_susp_tail = NULL;
  return w;
}

/* ---- Waits ---- */

static void em_perform_unref(em_perform *p);

static em_wait *em_wait_new(int kind, bool closing) {
  em_wait *w = em_rt_alloc(sizeof(em_wait));
  w->refs = 1;
  w->kind = kind;
  w->closing = closing;
  return w;
}

static void em_wait_ref(em_wait *w) { w->refs++; }

static void em_wait_unref(em_wait *w) {
  if (w == NULL || --w->refs > 0) return;
  em_drop(w->chain);
  if (w->fiber != NULL) em_drop(w->fiber->self);
  if (w->impl != NULL) em_perform_unref(w->impl);
  if (w->on_drop != NULL) em_perform_unref(w->on_drop);
  em_drop(w->owner);
  em_drop(w->label);
  em_rt_free(w);
}

/* The wait `w` is for the operation `op`, answered by something of age `seq`. */
static void em_wait_on(em_wait *w, const char *op, int64_t seq, em_ref label, const char *driver) {
  w->op = op;
  w->seq = seq;
  w->driver = driver;
  if (label != NULL) em_dup(label);
  w->label = label;
  w->counts = em_exhaustion;
}

static void em_root_unlist(em_root *r, em_wait *w) {
  if (w->prev != NULL) w->prev->next = w->next;
  else r->first_wait = w->next;
  if (w->next != NULL) w->next->prev = w->prev;
  else r->last_wait = w->prev;
  w->prev = w->next = NULL;
}

/* Takes the suspended continuation back to continue it, unless it was unwound meanwhile. The
 * run's reference to the wait passes to the caller. */
static bool em_take(em_root *r, em_wait *w) {
  if (!w->live) return false;
  w->live = false;
  em_root_unlist(r, w);
  if (w->counts) em_block(r, w, -1);
  if (w->fiber->wait == w) w->fiber->wait = NULL;
  if (w->on_drop != NULL) {
    em_perform_unref(w->on_drop);
    w->on_drop = NULL;
  }
  if (w->leave != NULL) {
    w->leave = NULL;
    em_drop(w->owner);
    w->owner = NULL;
  }
  return true;
}

static void em_queue_push(em_queue *q, em_job job) {
  if (q->len == q->cap) {
    size_t cap = q->cap == 0 ? 16 : q->cap * 2;
    em_job *items = malloc(cap * sizeof(em_job));
    if (items == NULL) em_out_of_memory();
    for (size_t i = 0; i < q->len; i++) items[i] = q->items[(q->head + i) % q->cap];
    free(q->items);
    q->items = items;
    q->head = 0;
    q->cap = cap;
  }
  q->items[(q->head + q->len) % q->cap] = job;
  q->len++;
}

static em_job em_queue_pop(em_queue *q) {
  em_job job = q->items[q->head];
  q->head = (q->head + 1) % q->cap;
  q->len--;
  return job;
}

static void em_job_drop(em_job job) {
  em_wait_unref(job.w);
  if (job.fiber != NULL) em_drop(job.fiber->self);
  em_drop(job.fn);
  em_input_drop(job.in);
}

static void em_run_job(em_root *r, em_job job);

static void em_drain(em_root *r) {
  r->running = true;
  int switches = 0;
  while (!r->over && r->queue.len > 0) {
    if (em_exhaustion && ++switches > EM_HOST_SWITCHES) {
      /* `em_run` goes on after a turn of the event loop. */
      r->paused = true;
      break;
    }
    em_run_job(r, em_queue_pop(&r->queue));
    if (em_exhaustion) em_root_settle(r);
  }
  r->running = false;
}

static void em_schedule(em_root *r, em_job job) {
  em_queue_push(&r->queue, job);
  if (!r->running && !r->paused) em_drain(r);
}

static em_job em_job_of(int kind, em_wait *w) {
  em_job job;
  memset(&job, 0, sizeof job);
  job.kind = kind;
  job.w = w;
  return job;
}

/* Drops a waiting continuation that is unwound or abandoned (`$drop`): it will not be continued.
 * A job of `kind`, which unwinds it, is queued, or, while an implementation it waits for has not
 * ended, kept until that implementation has been unwound: the withs of the implementation are
 * inside those of the caller, so their releases end first (spec 14.5). The run's reference to the
 * wait passes to the job. */
static void em_drop_wait(em_root *r, em_wait *w, int kind) {
  w->live = false;
  em_root_unlist(r, w);
  if (w->counts) em_block(r, w, -1);
  if (w->fiber->wait == w) w->fiber->wait = NULL;
  /* `wait.controller.abort()`: the host function is told (`em_on_cancel`). */
  if (w->task != NULL) em_task_cancel(w->task);
  /* `wait.onDrop` of a line: the fiber leaves the line of the Semaphore or Queue. */
  if (w->leave != NULL) {
    void (*leave)(em_wait *) = w->leave;
    w->leave = NULL;
    leave(w);
    em_drop(w->owner);
    w->owner = NULL;
  }
  em_perform *p = w->on_drop;
  w->on_drop = NULL;
  bool kept = p != NULL && p->impl_open;
  if (kept) {
    /* `wait.unwindImpl`. Without a live wait, the implementation has been woken and is queued: it
     * is interrupted when it runs (`em_fiber_resume`). */
    p->orphaned = true;
    p->after = em_job_of(kind, w);
    em_wait *iw = p->impl_wait;
    if (iw != NULL && iw->live) em_drop_wait(r, iw, EM_JOB_DROP_IMPL);
  }
  if (p != NULL) em_perform_unref(p);
  if (!kept) em_queue_push(&r->queue, em_job_of(kind, w));
}

/* Whether the continuation is of an implementation whose caller was dropped, and is not in a
 * release: it unwinds as interrupted at its next suspension point. */
static bool em_orphan_interrupting(em_fiber *f, int end, em_perform *impl) {
  return end == EM_END_IMPL && impl->orphaned && f->holds == 0;
}

/* ---- Fibers ---- */

static void em_fiber_fin(em_ref o);
static void em_scope_fin(em_ref o);
static void em_deferred_fin(em_ref o);
static void em_semaphore_fin(em_ref o);
static void em_qcell_fin(em_ref o);
static void em_resume_fin(em_ref o);

static const em_desc em_desc_fiber = {EM_KIND_RUNTIME, 1, 0, -1, "Fiber", NULL, em_refs_none,
                                      0, em_fiber_fin};
static const em_desc em_desc_scope = {EM_KIND_RUNTIME, 1, 0, -1, "Scope", NULL, em_refs_none,
                                      0, em_scope_fin};
static const em_desc em_desc_deferred = {EM_KIND_RUNTIME, 1, 0, -1, "Deferred", NULL,
                                         em_refs_none, 0, em_deferred_fin};
static const em_desc em_desc_semaphore = {EM_KIND_RUNTIME, 1, 0, -1, "Semaphore", NULL,
                                          em_refs_none, 0, em_semaphore_fin};
static const em_desc em_desc_qcell = {EM_KIND_RUNTIME, 1, 0, -1, "Queue", NULL, em_refs_none,
                                      0, em_qcell_fin};
static const em_desc em_desc_resume = {EM_KIND_RUNTIME, 2, 0, -1, "resume", NULL, em_refs_none,
                                       0, em_resume_fin};

static em_fiber *em_fiber_new(em_root *r, em_scope *scope) {
  em_fiber *f = em_rt_alloc(sizeof(em_fiber));
  f->self = em_alloc(&em_desc_fiber, 1);
  f->self->slots[0].h = f;
  f->root = r;
  f->scope = scope;
  f->inner = scope;
  if (scope != NULL) em_dup(scope->self);
  f->budget = EM_BUDGET;
  f->listed = true;
  em_ivec_push(&r->fibers, f, offsetof(em_fiber, root_at));
  return f;
}

static void em_fiber_fin(em_ref o) {
  em_fiber *f = em_fiber_of(o);
  if (f->scope != NULL) {
    if (!f->ended) em_ivec_remove(&f->scope->children, f, offsetof(em_fiber, scope_at));
    em_drop(f->scope->self);
  }
  if (f->ended) em_input_drop(f->result);
  em_drop(f->cause);
  for (size_t i = 0; i < f->watchers.len; i++) {
    em_watch *watch = f->watchers.items[i];
    em_wait_unref(watch->w);
    free(watch);
  }
  em_vec_free(&f->watchers);
  em_vec_free(&f->pending);
  em_vec_free(&f->unwinds);
  em_rt_free(f);
}

static bool em_interrupting(em_fiber *f) {
  return f->holds == 0 && (f->pending.len > 0 || f->unwinding || f->unwinds.len > 0);
}

static bool em_is_unwinding(em_fiber *f) { return f->unwinding || f->unwinds.len > 0; }

/* Takes the outermost interruption (pending or unwinding) and returns what unwinds it. */
static em_ref em_deliver(em_fiber *f) {
  em_scope *target = NULL;
  if (!f->unwinding && !em_vec_has(&f->pending, NULL)) {
    for (size_t i = 0; i < f->pending.len + f->unwinds.len; i++) {
      em_scope *s = i < f->pending.len ? f->pending.items[i] : f->unwinds.items[i - f->pending.len];
      if (target == NULL || s->depth < target->depth) target = s;
    }
  }
  if (target == NULL) {
    f->unwinding = true;
    f->pending.len = 0;
    f->unwinds.len = 0;
    return em_interrupted_new(NULL);
  }
  em_vec_remove(&f->pending, target);
  if (!em_vec_has(&f->unwinds, target)) em_vec_push(&f->unwinds, target);
  return em_interrupted_new(target->self);
}

/* Delivers a pending interruption at a request of the current fiber's main continuation, or of an
 * implementation whose caller was dropped (spec 11.4): true if it did (the interruption is the
 * pending defect). */
static bool em_interrupt_here(void) {
  if (em_cur == NULL || em_sync_depth > 0) return false;
  if (em_cur_impl != NULL && em_orphan_interrupting(em_cur, EM_END_IMPL, em_cur_impl)) {
    em_defect = em_interrupted_new(NULL);
    return true;
  }
  if (!em_cur_main || !em_interrupting(em_cur)) return false;
  em_defect = em_deliver(em_cur);
  return true;
}

static void em_step(em_root *r, em_fiber *f, em_ref chain, int end, em_perform *impl,
                    em_input in);

/* Asks the fiber to unwind as interrupted (11.4). `target` is NULL for the whole fiber, or a
 * scope whose body runs on it. It takes effect at the next suspension point, not during a
 * release. */
static void em_interrupt_fiber(em_fiber *f, em_scope *target) {
  if (f->ended || f->unwinding) return;
  if (target == NULL ? em_vec_has(&f->pending, NULL)
                     : em_vec_has(&f->pending, target) || em_vec_has(&f->unwinds, target)) {
    return;
  }
  em_vec_push(&f->pending, target);
  /* The release of a background that waits for its tasks passes the interruption on to them
   * (`[task.background]`). */
  if (f->waiting != NULL) {
    em_scope *s = f->waiting;
    s->interrupted = true;
    for (size_t i = 0; i < s->children.len; i++) {
    if (s->children.items[i] != NULL) em_interrupt_fiber(s->children.items[i], NULL);
  }
  }
  if (f->holds > 0) return;
  em_wait *w = f->wait;
  if (w == NULL || !w->live) return;
  em_root *r = f->root;
  em_drop_wait(r, w, EM_JOB_INTERRUPT);
  if (!r->running) em_drain(r);
}

static em_input em_watch_settle(em_fiber *c, int verb, int32_t repr) {
  em_ref cause = c->cause;
  switch (verb) {
    /* A task that failed or was interrupted has unwound its whole group, so a joiner that sees
     * it (only while it runs a release) unwinds as interrupted (`[task.cause]`). */
    case EM_VERB_JOIN:
      if (cause == NULL) {
        em_dup(c->result.value.p);
        return em_in_value(em_unbox(c->result.value.p, repr), repr == EM_REPR_REF);
      }
      return em_in_ref(EM_THROW, em_interrupted_new(NULL));
    default:
      return em_in_value(em_zero(), false);
  }
}

static void em_cont(em_wait *w, em_input in);
static void em_scope_child_ended(em_scope *s, em_fiber *child);
static void em_count(em_root *r, em_scope *scope, int by);
static void em_root_ended(em_root *r, em_input in);

static void em_fiber_finish(em_fiber *f, em_input in) {
  if (f->ended) {
    em_input_drop(in);
    return;
  }
  f->ended = true;
  f->cause = em_cause_of(in);
  f->wait = NULL;
  if (f->scope == NULL) {
    f->result = em_in_value(em_zero(), false);
    em_root_ended(f->root, in);
  } else {
    f->result = in;
    if (em_exhaustion) em_count(f->root, f->scope, -1);
    em_scope_child_ended(f->scope, f);
    em_vec watchers = f->watchers;
    memset(&f->watchers, 0, sizeof f->watchers);
    for (size_t i = 0; i < watchers.len; i++) {
      em_watch *watch = watchers.items[i];
      em_cont(watch->w, em_watch_settle(f, watch->verb, watch->repr));
      em_wait_unref(watch->w);
      free(watch);
    }
    em_vec_free(&watchers);
  }
  if (f->listed) {
    f->listed = false;
    em_ivec_remove(&f->root->fibers, f, offsetof(em_fiber, root_at));
    em_drop(f->self);
  }
}

static void em_watch_add(em_vec *v, em_wait *w, int verb, int32_t repr) {
  em_watch *watch = malloc(sizeof(em_watch));
  if (watch == NULL) em_out_of_memory();
  watch->w = w;
  watch->verb = verb;
  watch->repr = repr;
  em_wait_ref(w);
  em_vec_push(v, watch);
}

/* ---- The driver loop ---- */

static void em_settled(em_perform *p, em_input in);

/* A continuation finished with `in`. */
static void em_strand_end(em_root *r, em_fiber *f, int end, em_perform *impl, em_input in) {
  switch (end) {
    case EM_END_MAIN:
      if (in.mode == EM_VALUE && f->scope != NULL && f->scope->background) {
        /* A task of a background returns `()` (`[task.background]`), which is not a reference and
         * which no one reads (its start returns `()`, so it cannot be joined). The word it returned
         * is not defined. */
        in = em_in_value(em_zero(), false);
      } else if (in.mode == EM_VALUE) {
        in.ref = f->scope != NULL || r->result_repr == EM_REPR_REF;
      }
      em_fiber_finish(f, in);
      break;
    default: {
      impl->impl_open = false;
      em_settled(impl, in);
      em_job after = impl->after;
      memset(&impl->after, 0, sizeof impl->after);
      em_perform_unref(impl);
      if (after.w == NULL) break;
      if (r->over) em_job_drop(after);
      else em_run_job(r, after);
      break;
    }
  }
}

/* Attaches the captured continuation to the request it suspended at (`suspend()` of
 * `$advance`); a fairness yield queues the fiber again. Takes the references to `w`, `chain` and
 * `impl`. */
static void em_suspended(em_root *r, em_fiber *f, em_wait *w, em_ref chain, int end,
                         em_perform *impl) {
  w->chain = chain;
  em_dup(f->self);
  w->fiber = f;
  w->end = end;
  w->impl = impl;
  w->live = true;
  w->prev = r->last_wait;
  w->next = NULL;
  if (r->last_wait != NULL) r->last_wait->next = w;
  else r->first_wait = w;
  r->last_wait = w;
  /* A call under way from a non-suspending function is not a wait of the fiber (`em_sync_leave`). */
  if (em_sync_depth > 0) w->counts = false;
  if (w->counts) em_block(r, w, 1);
  if (end == EM_END_MAIN) {
    f->wait = w;
  } else if (end == EM_END_IMPL) {
    em_wait_ref(w);
    em_wait_unref(impl->impl_wait);
    impl->impl_wait = w;
  }
  if (w->kind == EM_WAIT_PAUSE) {
    em_wait_ref(w);
    em_job go = em_job_of(EM_JOB_GO, w);
    if (++r->pauses % EM_HOST_EVERY == 0) em_queue_push(&r->later, go);
    else em_queue_push(&r->queue, go);
  }
}

/* Advances the continuation with the input until it suspends again or finishes (`$advance`). */
static void em_advance(em_root *r, em_fiber *f, em_ref chain, int end, em_perform *impl,
                       em_input in) {
  for (;;) {
    if (r->over) {
      em_drop(chain);
      em_input_drop(in);
      if (impl != NULL) em_perform_unref(impl);
      return;
    }
    if (chain == NULL) {
      em_strand_end(r, f, end, impl, in);
      return;
    }
    em_ref fr = chain;
    chain = fr->slots[2].p;
    fr->slots[2].p = NULL;
    em_resume_fn resume = (em_resume_fn)fr->slots[0].fn;
    em_word out = resume(fr, em_input_put(in));
    if (em_suspending) {
      em_wait *w = em_take_suspension(chain, &chain);
      if (w == NULL) {
        em_drop(chain);
        if (impl != NULL) em_perform_unref(impl);
        return;
      }
      em_suspended(r, f, w, chain, end, impl);
      return;
    }
    in = em_input_taken(out, false);
  }
}

static void em_step(em_root *r, em_fiber *f, em_ref chain, int end, em_perform *impl,
                    em_input in) {
  em_fiber *prev = em_cur;
  bool prev_main = em_cur_main;
  em_perform *prev_impl = em_cur_impl;
  em_dup(f->self);
  em_cur = f;
  em_cur_main = end == EM_END_MAIN;
  em_cur_impl = end == EM_END_IMPL ? impl : NULL;
  em_advance(r, f, chain, end, impl, in);
  em_cur = prev;
  em_cur_main = prev_main;
  em_cur_impl = prev_impl;
  em_drop(f->self);
}

/* Continues the fiber's continuation queued with `in`; an interruption that arrived meanwhile is
 * delivered instead (`$Fiber#resume`). */
static void em_fiber_resume(em_fiber *f, em_ref chain, int end, em_perform *impl, em_input in) {
  if (end == EM_END_MAIN && in.mode != EM_THROW && em_interrupting(f)) {
    em_input_drop(in);
    in = em_in_ref(EM_THROW, em_deliver(f));
  } else if (in.mode != EM_THROW && em_orphan_interrupting(f, end, impl)) {
    em_input_drop(in);
    in = em_in_ref(EM_THROW, em_interrupted_new(NULL));
  }
  em_step(f->root, f, chain, end, impl, in);
}

/* Wakes the wait with `in` (`cont` of `$advance`): on the spot within the same fiber,
 * otherwise as a queued job. */
static void em_cont_job(em_wait *w, em_input in, bool served);

static void em_cont(em_wait *w, em_input in) { em_cont_job(w, in, false); }

/* `wake("served", …)`: see `em_job::served`. */
static void em_cont_served(em_wait *w, em_input in) { em_cont_job(w, in, true); }

static void em_cont_job(em_wait *w, em_input in, bool served) {
  if (w->code != NULL) {
    em_kernel_host_done(w->code, in);
    return;
  }
  em_root *r = w->fiber == NULL ? em_root_cur : w->fiber->root;
  if (w->fiber == NULL || !em_take(r, w)) {
    em_input_drop(in);
    return;
  }
  if (em_cur == w->fiber) {
    em_ref chain = w->chain;
    em_perform *impl = w->impl;
    w->chain = NULL;
    w->impl = NULL;
    em_fiber *f = w->fiber;
    int end = w->end;
    em_dup(f->self);
    em_wait_unref(w);
    em_step(r, f, chain, end, impl, in);
    em_drop(f->self);
    return;
  }
  em_job job = em_job_of(EM_JOB_RESUME, w);
  job.in = in;
  job.served = served;
  em_schedule(r, job);
}

static void em_fiber_begin(em_root *r, em_fiber *f, em_ref fn);

static void em_run_job(em_root *r, em_job job) {
  em_wait *w = job.w;
  switch (job.kind) {
    case EM_JOB_ENTRY:
    case EM_JOB_BEGIN:
      em_fiber_begin(r, job.fiber, job.fn);
      job.fn = NULL;
      break;
    case EM_JOB_RESUME:
    case EM_JOB_GO:
    case EM_JOB_INTERRUPT:
    case EM_JOB_ROOT_THROW:
    case EM_JOB_DROP_IMPL: {
      if (job.kind == EM_JOB_GO) {
        if (!em_take(r, w)) break;
        em_wait_unref(w);
      }
      em_fiber *f = w->fiber;
      em_ref chain = w->chain;
      em_perform *impl = w->impl;
      w->chain = NULL;
      w->impl = NULL;
      int end = w->end;
      em_input in = job.in;
      job.in = em_in_value(em_zero(), false);
      em_dup(f->self);
      switch (job.kind) {
        case EM_JOB_RESUME:
          if (job.served) em_step(r, f, chain, end, impl, in);
          else em_fiber_resume(f, chain, end, impl, in);
          break;
        case EM_JOB_GO:
          em_fiber_resume(f, chain, end, impl, em_in_value(em_zero(), false));
          break;
        case EM_JOB_INTERRUPT:
          em_step(r, f, chain, end, impl, em_in_ref(EM_THROW, em_deliver(f)));
          break;
        case EM_JOB_ROOT_THROW:
          em_step(r, f, chain, end, impl, em_in_ref(EM_THROW, em_deliver(f)));
          break;
        default:
          em_step(r, f, chain, end, impl, em_in_ref(EM_THROW, em_interrupted_new(NULL)));
          break;
      }
      em_drop(f->self);
      break;
    }
    default:
      break;
  }
  em_job_drop(job);
}

/* Calls the forked function (or the entry) and steps what comes back suspended. */
static void em_fiber_begin(em_root *r, em_fiber *f, em_ref fn) {
  if (f->pending.len > 0) {
    em_drop(fn);
    em_fiber_finish(f, em_in_ref(EM_THROW, em_interrupted_new(NULL)));
    return;
  }
  em_fiber *prev = em_cur;
  bool prev_main = em_cur_main;
  em_perform *prev_impl = em_cur_impl;
  em_cur = f;
  em_cur_main = true;
  em_cur_impl = NULL;
  em_word out;
  if (fn == NULL) {
    out = r->entry();
  } else {
    out.p = ((em_ref (*)(em_ref))em_closure_fn(fn))(fn);
    em_drop(fn);
  }
  em_cur = prev;
  em_cur_main = prev_main;
  em_cur_impl = prev_impl;
  if (em_suspending) {
    em_ref chain;
    em_wait *w = em_take_suspension(NULL, &chain);
    if (w == NULL) {
      em_drop(chain);
      return;
    }
    em_suspended(r, f, w, chain, EM_END_MAIN, NULL);
    return;
  }
  em_strand_end(r, f, EM_END_MAIN, NULL, em_input_taken(out, false));
}

static void em_root_finish(em_root *r, em_input in);

/* ---- `suspend fn` external functions and the event loop (spec 12.6) ----
 *
 * A task (`em_task`) stands for a call of a `suspend fn` external function. The wrapper makes it,
 * calls the host function and then `em_task_end`: a task completed in place gives its value at
 * once (JS: an external function that returns a value that is not a Promise); otherwise the
 * fiber suspends on a wait of its own (EM_WAIT_HOST), which the task counts, and the completion
 * wakes the wait with `em_cont` (JS: the `$Await` request and the settled promise).
 *
 * The event loop runs where the JS host's event loop would: when no job is left (`em_run`). It
 * waits with poll(2) for the file descriptors registered with `em_on_readable` and
 * `em_on_writable`, for the earliest timer of `em_after` (a min-heap ordered by time, then by the
 * order of registration, like Node's timers) and for completions from other threads, which go
 * into a locked inbox and wake the loop through a self-pipe. Callbacks run on the runtime's
 * thread. When nothing is registered and the inbox is empty, the run has stalled: TestClock's
 * earliest sleeper wakes (`em_when_stalled`), and without one the run is unwound as interrupted
 * (`em_root_interrupt`), which cancels the tasks still waiting (`em_on_cancel`; JS: the
 * AbortSignal). poll(2) rather than epoll or kqueue: it behaves the same on macOS and Linux.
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

struct em_htask {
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
  /* The run's wait while the fiber waits (counted), else NULL. */
  em_wait *wait;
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
};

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

/* A TestClock sleeper waiting for the run to stall (spec 8.8). */
typedef struct em_sleeper {
  int64_t at;
  uint64_t seq;
  em_htask *task;
} em_sleeper;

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
static em_vec em_sleepers = {NULL, 0, 0};
static uint64_t em_sleeper_seq = 0;

static pthread_mutex_t em_inbox_lock = PTHREAD_MUTEX_INITIALIZER;
static em_htask *em_inbox_head = NULL, *em_inbox_tail = NULL;
static em_twice *em_inbox_twice = NULL;

/* The task table (the handles of spec 12.6). Guarded by `em_inbox_lock`: completions look handles
 * up from any thread. */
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
 * uses their bytes (spec 12.4). */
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

/* What the completion passes to the waiting continuation (on the runtime's thread). */
static em_input em_task_input(em_htask *t) {
  em_word w = em_zero();
  if (t->got == EM_HOST_DEFECT) {
    em_ref msg = em_str_cstr(t->str);
    free(t->str);
    t->str = NULL;
    return em_in_ref(EM_THROW, msg);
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
    return em_in_ref(EM_THROW, em_buf_finish(&b));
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

/* Ends the run with a defect: a second completion after the first one was delivered (JS throws
 * `resume called twice` into the host's callback, and the run ends). */
static void em_task_fail_run(em_ref msg) {
  if (em_root_cur != NULL && !em_root_cur->over) {
    em_root_finish(em_root_cur, em_in_ref(EM_THROW, msg));
  } else {
    em_drop(msg);
  }
}

/* The completion reached the runtime's thread: wakes the waiting fiber, or leaves the value to
 * `em_task_end`, or discards it (the fiber was interrupted). */
static void em_task_deliver(em_htask *t) {
  em_task_unregister(t);
  if (t->in_place) return;
  em_wait *w = t->wait;
  t->wait = NULL;
  em_task_retire(t);
  if (w == NULL) {
    free(t->str);
    t->str = NULL;
    return;
  }
  w->task = NULL;
  em_input in = em_task_input(t);
  em_cont(w, in);
  em_wait_unref(w);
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

void em_on_cancel(em_task *h, em_callback cb, void *ctx) {
  em_htask *t = em_task_of(h, "em_on_cancel");
  if (t == NULL) return;
  if (t->cancelled) {
    if (cb != NULL && !em_task_done(t)) cb(h, ctx);
    return;
  }
  t->on_cancel = cb;
  t->cancel_ctx = ctx;
}

/* The waiting fiber was interrupted, or the run ended (`AbortController#abort`). */
static void em_task_cancel(em_htask *t) {
  if (t->cancelled) return;
  t->cancelled = true;
  em_wait *w = t->wait;
  t->wait = NULL;
  if (w != NULL) {
    w->task = NULL;
    em_wait_unref(w);
  }
  em_callback cb = t->on_cancel;
  t->on_cancel = NULL;
  if (cb != NULL) cb(t->handle, t->cancel_ctx);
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
    if (in.mode == EM_THROW) {
      em_defect = in.value.p;
      return em_zero();
    }
    return in.value;
  }
  bool dead = em_code_cur != NULL ? false : em_sync_depth > 0 ? em_sync_defect != NULL
                                : em_root_cur == NULL || em_root_cur->over;
  if (dead) {
    em_task_cancel(t);
    em_suspend_on(NULL);
    return em_zero();
  }
  em_wait *w = em_wait_new(EM_WAIT_HOST, false);
  w->task = t;
  em_wait_ref(w);
  t->wait = w;
  em_suspend_on(w);
  return em_zero();
}

/* ---- TestClock (spec 8.8) ---- */

static void em_sleeper_cancel(em_task *t, void *ctx) {
  em_sleeper *s = ctx;
  em_vec_remove(&em_sleepers, s);
  free(s);
  em_complete_unit(t);
}

/* The host function behind TestClock's `sleep` (std/clock.c): completes the task when the run
 * stalls and `at` is the earliest time waited for (JS `$whenStalled`). */
void em_when_stalled(int64_t at, em_task *h) {
  if (em_root_cur == NULL) {
    em_complete_defect(h, "TestClock was used outside a run");
    return;
  }
  em_htask *t = em_task_of(h, "em_when_stalled");
  em_sleeper *s = malloc(sizeof(em_sleeper));
  if (s == NULL) em_out_of_memory();
  s->at = at;
  s->seq = em_sleeper_seq++;
  s->task = t;
  em_vec_push(&em_sleepers, s);
  em_on_cancel(h, em_sleeper_cancel, s);
}

/* The run stalled: wakes the sleeper with the earliest time (the earliest call among equal
 * times). False without one. */
static bool em_wake_sleeper(void) {
  if (em_sleepers.len == 0) return false;
  size_t first = 0;
  for (size_t i = 1; i < em_sleepers.len; i++) {
    em_sleeper *a = em_sleepers.items[i];
    em_sleeper *b = em_sleepers.items[first];
    if (a->at < b->at || (a->at == b->at && a->seq < b->seq)) first = i;
  }
  em_sleeper *s = em_sleepers.items[first];
  em_vec_remove(&em_sleepers, s);
  em_htask *t = s->task;
  free(s);
  t->on_cancel = NULL;
  em_complete_unit(t->handle);
  return true;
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

/* Delivers the completions from other threads, in the order they came. */
static void em_loop_inbox(void) {
  char buf[64];
  while (read(em_wake_fds[0], buf, sizeof buf) > 0) {
  }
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
  cb(h, ctx);
}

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
  em_loop_inbox();
  for (size_t i = 1; ready > 0 && i < n; i++) {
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
  /* Timers registered by these callbacks wait for the next turn. */
  uint64_t limit = em_reg_seq;
  while (em_timers.len > 0) {
    em_reg *g = em_timers.items[0];
    if (g->at > em_loop_now || g->seq >= limit) break;
    em_reg_fire(g);
  }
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

static void em_suspects_drop(em_root *r) {
  for (size_t i = 0; i < r->suspects.len; i++) em_drop(((em_scope *)r->suspects.items[i])->self);
  r->suspects.len = 0;
}

static void em_root_finish(em_root *r, em_input in) {
  if (r->over) {
    em_input_drop(in);
    return;
  }
  r->over = true;
  while (r->queue.len > 0) em_job_drop(em_queue_pop(&r->queue));
  while (r->later.len > 0) em_job_drop(em_queue_pop(&r->later));
  while (r->started.len > 0) em_job_drop(em_queue_pop(&r->started));
  em_suspects_drop(r);
  /* The continuations still waiting will not be resumed: what they wait for is stopped. */
  while (r->first_wait != NULL) {
    em_wait *w = r->first_wait;
    w->live = false;
    em_root_unlist(r, w);
    if (w->fiber->wait == w) w->fiber->wait = NULL;
    em_ref chain = w->chain;
    w->chain = NULL;
    if (w->impl != NULL) {
      em_perform_unref(w->impl);
      w->impl = NULL;
    }
    if (w->on_drop != NULL) {
      em_perform_unref(w->on_drop);
      w->on_drop = NULL;
    }
    if (w->task != NULL) em_task_cancel(w->task);
    em_drop(chain);
    em_wait_unref(w);
  }
  r->result = in;
  r->has_result = true;
}

/* The root fiber ended. */
static void em_root_ended(em_root *r, em_input in) {
  em_root_finish(r, in);
}

/* The run stalled (nothing can go on): unwinds it as interrupted (`$Root#interrupt`). Every fiber
 * is interrupted, and every waiting continuation is resumed with an interruption, which runs the
 * releases of its open withs. This also cuts short releases left suspended. Scopes waiting for
 * their children keep waiting, since the children are unwound too. */
static void em_root_cut(em_root *r, em_scope *scope);
static bool em_inside(em_fiber *f, em_scope *scope);
static void em_suspect(em_root *r, em_scope *s);
static void em_root_exhaust(em_root *r, em_scope *s, em_ref defect);
static void em_scope_failed(em_scope *s, em_ref cause);

static void em_root_interrupt(em_root *r) {
  if (r->over) return;
  for (size_t i = 0; i < r->fibers.len; i++) {
    em_fiber *f = r->fibers.items[i];
    if (f == NULL) continue;
    if (!f->unwinding && !em_vec_has(&f->pending, NULL)) em_vec_push(&f->pending, NULL);
  }
  em_root_cut(r, NULL);
  if (!r->running) em_drain(r);
}

/* Throws an interruption at every continuation that waits inside `scope` (all of them for NULL),
 * also in a release (`$Root#cut`). */
static void em_root_cut(em_root *r, em_scope *scope) {
  em_vec waits = {NULL, 0, 0};
  for (em_wait *w = r->last_wait; w != NULL; w = w->prev) {
    if (!w->closing && em_inside(w->fiber, scope)) {
      em_wait_ref(w);
      em_vec_push(&waits, w);
    }
  }
  for (size_t i = 0; i < waits.len; i++) {
    em_wait *w = waits.items[i];
    /* An implementation waits only before it resumes (E4305), and is unwound by dropping its
     * caller. One whose caller was dropped earlier is in a release that is cut short here. */
    if (w->live && w->end == EM_END_MAIN) em_drop_wait(r, w, EM_JOB_ROOT_THROW);
    else if (w->live && w->impl != NULL && w->impl->orphaned) em_drop_wait(r, w, EM_JOB_DROP_IMPL);
    em_wait_unref(w);
  }
  em_vec_free(&waits);
}

/* Counts `w` in the scopes that answer it (`by` 1), or no longer (`by` -1). */
static void em_block(em_root *r, em_wait *w, int by) {
  for (em_scope *s = w->fiber->inner; s != NULL; s = s->parent) {
    if (w->seq < s->from) continue;
    if (by > 0) s->blocked++;
    else s->blocked--;
    em_suspect(r, s);
  }
}

/* Counts a fiber forked into `scope` (`by` 1), or that ended (`by` -1). */
static void em_count(em_root *r, em_scope *scope, int by) {
  for (em_scope *s = scope; s != NULL; s = s->parent) {
    if (by > 0) s->total++;
    else s->total--;
    em_suspect(r, s);
  }
}

static void em_suspect(em_root *r, em_scope *s) {
  if (s->blocked != s->total) return;
  em_dup(s->self);
  em_vec_push(&r->suspects, s);
}

/* The running fiber waits or ended (`$Root#settle`). */
static void em_root_settle(em_root *r) {
  while (r->started.len > 0) em_queue_push(&r->queue, em_queue_pop(&r->started));
  while (r->suspects.len > 0 && !r->over) {
    em_vec suspects = r->suspects;
    memset(&r->suspects, 0, sizeof r->suspects);
    for (size_t i = 0; i < suspects.len; i++) {
      em_scope *s = suspects.items[i];
      if (!r->over && !s->ended && s->blocked == s->total) em_root_exhaust(r, s, NULL);
      em_drop(s->self);
    }
    em_vec_free(&suspects);
  }
}

/* Whether `scope` (NULL for the run) runs the fiber, directly or through a scope inside it. */
static bool em_inside(em_fiber *f, em_scope *scope) {
  if (scope == NULL) return true;
  for (em_scope *s = f->inner; s != NULL; s = s->parent) {
    if (s == scope) return true;
  }
  return false;
}

/* Whether the notes list `w` for `scope` (`$Root#waiting`). */
static bool em_listed(em_wait *w, em_scope *scope) {
  if (w->closing || !em_inside(w->fiber, scope)) return false;
  em_perform *p = w->on_drop;
  return !(p != NULL && p->impl_open && p->impl_wait != NULL && p->impl_wait->live);
}

/* The note of a wait for the operation `op`. */
static void em_note(em_buf *b, const char *who, const char *op, em_ref label, const char *name) {
  em_buf_puts(b, "\nnote: ");
  em_buf_puts(b, who);
  em_buf_puts(b, " waits in `");
  em_buf_puts(b, op);
  em_buf_puts(b, "`");
  if (label == NULL && name == NULL) return;
  em_buf_puts(b, " of `");
  if (label != NULL) em_buf_put(b, EM_STR_BYTES(label), EM_STR_LEN(label));
  else em_buf_puts(b, name);
  em_buf_puts(b, "`");
}

/* The defect `message` with a note for each listed wait of `scope`, in the order they started.
 * `body` is the fiber that runs the body (`$exhausted`). */
static em_ref em_exhausted(em_root *r, const char *message, const char *function, em_scope *scope,
                           em_fiber *body) {
  em_buf b = {NULL, 0, 0};
  em_buf_puts(&b, message);
  if (function != NULL) {
    em_buf_puts(&b, " `");
    em_buf_puts(&b, function);
    em_buf_puts(&b, "`");
  }
  size_t n = 0;
  for (em_wait *w = r->first_wait; w != NULL; w = w->next) {
    if (!em_listed(w, scope) || ++n > EM_NOTES) continue;
    if (w->task != NULL) {
      em_buf_puts(&b, "\nnote: a task waits for `");
      em_buf_puts(&b, w->task->function);
      em_buf_puts(&b, "`");
      continue;
    }
    const char *who = w->fiber == body ? "the body" : "a task";
    if (w->on_drop != NULL) {
      em_note(&b, who, w->on_drop->op, NULL, w->on_drop->handler);
    } else {
      em_note(&b, who, w->op, w->label, NULL);
    }
  }
  if (n > EM_NOTES) {
    char more[64];
    snprintf(more, sizeof more, "\nnote: and %zu more tasks wait", n - EM_NOTES);
    em_buf_puts(&b, more);
  }
  return em_buf_finish(&b);
}

static size_t em_waits_len(em_root *r) {
  size_t n = 0;
  for (em_wait *w = r->first_wait; w != NULL; w = w->next) n++;
  return n;
}

/* Closes the exhausted scope, which ends with `defect` (taken; NULL: a local exhaustion)
 * (`$Root#exhaust`, `$Scope#close`). */
static void em_root_exhaust(em_root *r, em_scope *s, em_ref defect) {
  size_t before = em_waits_len(r);
  em_dup(s->self);
  if (!s->exhausted) {
    s->exhausted = true;
    if (defect == NULL) {
      defect = em_exhausted(r, s->background ? "deadlock in Task.Background" : "deadlock in Task.Group",
                            NULL, s, s->fiber);
    }
    em_scope_failed(s, em_cause_new(EM_CAUSE_DIE, defect));
    if (s->background) {
      s->interrupted = true;
      for (size_t i = 0; i < s->children.len; i++) {
        if (s->children.items[i] != NULL) em_interrupt_fiber(s->children.items[i], NULL);
      }
      if (!s->body_done) em_interrupt_fiber(s->fiber, s);
    }
  } else {
    em_drop(defect);
  }
  if (em_waits_len(r) == before) em_root_cut(r, s);
  em_drop(s->self);
}

/* The launch stalled while something still waits (`$Root#hostDone`). */
static void em_root_host_done(em_root *r) {
  const char *function = NULL;
  em_wait *wait = NULL;
  for (em_wait *w = r->first_wait; w != NULL; w = w->next) {
    if (!em_listed(w, NULL)) continue;
    if (w->task != NULL && function == NULL) function = w->task->function;
    if (w->fiber == r->main) wait = w;
  }
  em_ref defect = em_exhausted(r, function == NULL ? "deadlock" : "the host will not complete",
                               function, NULL, r->main);
  em_scope *s = r->main->inner;
  r->running = true;
  r->dying = true;
  if (wait != NULL) {
    /* What the host may still hold of the wait is told first: the task will not be delivered. */
    if (wait->task != NULL) em_task_cancel(wait->task);
    em_cont(wait, em_in_ref(EM_THROW, defect));
  } else if (s != NULL && s->body_done) {
    em_root_exhaust(r, s, defect);
  } else {
    em_drop(defect);
    em_root_interrupt(r);
  }
  r->running = false;
  em_drain(r);
}

void em_fiber_label(em_ref o, em_ref name) {
  em_cell *c = o->slots[0].h;
  em_dup(name);
  em_drop(c->label);
  c->label = name;
}

void em_fiber_since(em_ref so, em_ref mark) {
  em_scope_of(so)->from = ((em_cell *)mark->slots[0].h)->seq;
}

void em_run(em_word (*entry)(void), int32_t repr) {
  em_root *r = em_rt_alloc(sizeof(em_root));
  r->entry = entry;
  r->result_repr = repr;
  em_root *prev = em_root_cur;
  em_root_cur = r;
  em_run_id++;
  em_fiber *main = em_fiber_new(r, NULL);
  r->main = main;
  em_dup(main->self);
  em_job job = em_job_of(EM_JOB_ENTRY, NULL);
  job.fiber = main;
  em_schedule(r, job);
  for (;;) {
    if (r->over) break;
    if (r->paused) {
      /* The fibers still run (`em_exhaustion`), and the host's completions get their turn. */
      em_loop_turn(false);
      r->paused = false;
      em_drain(r);
      continue;
    }
    /* No job is left: the event loop runs (JS: the host's event loop). A job that goes through
     * the host (`later`) runs after one turn that does not wait. */
    bool later = r->later.len > 0;
    if (later || em_loop_busy()) {
      em_loop_turn(!later);
      if (!r->over && later && r->later.len > 0) em_schedule(r, em_queue_pop(&r->later));
      continue;
    }
    /* The event loop is empty: the run has stalled. TestClock's earliest sleeper wakes. */
    if (em_wake_sleeper()) continue;
    if (em_exhaustion && r->first_wait != NULL) {
      em_root_host_done(r);
      continue;
    }
    em_root_interrupt(r);
    /* Like the JS host, which only reports the empty loop again after more work went through
     * it, the run ends when unwinding did not queue or register such work. */
    if (r->later.len == 0 && !em_loop_busy()) break;
  }
  if (!r->over) em_root_finish(r, em_in_value(em_zero(), false));
  /* What `Std.Kernel` runs goes on after `main`, as long as the host has something to tell it. */
  while (em_code_waits > 0 && em_loop_busy() && em_defect == NULL) em_loop_turn(true);
  em_loop_reset();
  em_input in = r->result;
  switch (in.mode) {
    case EM_FAIL:
      em_failure = in.value.p;
      break;
    case EM_THROW:
      em_defect = in.value.p;
      break;
    default:
      if (repr == EM_REPR_REF) em_drop(in.value.p);
      break;
  }
  for (size_t i = 0; i < r->fibers.len; i++) {
    em_fiber *f = r->fibers.items[i];
    if (f == NULL) continue;
    f->listed = false;
    em_drop(f->self);
  }
  em_ivec_free(&r->fibers);
  free(r->queue.items);
  free(r->later.items);
  free(r->started.items);
  em_vec_free(&r->suspects);
  em_root_cur = prev;
  em_rt_free(r);
}

/* ---- Fairness and holds (spec 11.1, 11.4) ---- */

void em_yield(bool perform) {
  em_fiber *f = em_cur;
  if (f == NULL || em_sync_depth > 0) return;
  if (em_exhaustion) {
    if (perform) em_interrupt_here();
    return;
  }
  if (--f->budget <= 0) {
    if (em_interrupt_here()) return;
    f->budget = EM_BUDGET;
    em_suspend_on(em_wait_new(EM_WAIT_PAUSE, false));
    return;
  }
  if (perform) em_interrupt_here();
}

void em_hold(void) {
  if (em_code_cur != NULL) em_kernel_hold(1);
  else if (em_cur != NULL) em_cur->holds++;
}

void em_unhold(void) {
  if (em_code_cur != NULL) em_kernel_hold(-1);
  else if (em_cur != NULL) em_cur->holds--;
}

/* ---- suspend fn operations (spec 8.4, 14.5) ---- */

static void em_perform_unref(em_perform *p) {
  if (p == NULL || --p->refs > 0) return;
  if (p->has_now) em_input_drop(p->now);
  em_wait_unref(p->caller);
  em_wait_unref(p->impl_wait);
  if (p->after.w != NULL) em_job_drop(p->after);
  free(p->where);
  em_rt_free(p);
}

static void em_resume_fin(em_ref o) { em_perform_unref((em_perform *)o->slots[1].h); }

/* The run of the operation call ended with the defect `d`. */
static void em_run_fails(em_perform *p, em_ref d) {
  if (p->sync) {
    if (em_sync_defect == NULL) em_sync_defect = d;
    else em_drop(d);
    return;
  }
  if (em_root_cur != NULL && p->run == em_run_id) em_root_finish(em_root_cur, em_in_ref(EM_THROW, d));
  else em_drop(d);
}

/* Passes `in` to the caller: at once if the implementation is still being called, otherwise by
 * waking the caller's wait. */
static void em_pass(em_perform *p, em_input in) {
  p->used = true;
  if (p->sync_phase) {
    p->has_now = true;
    p->now = in;
    return;
  }
  em_wait *w = p->caller;
  p->caller = NULL;
  if (w == NULL) {
    em_input_drop(in);
    return;
  }
  em_cont(w, in);
  em_wait_unref(w);
}

/* How the implementation ended: a defect or failure before resume goes to the caller; after
 * resume it ends the run (spec 14.5). */
static void em_settled(em_perform *p, em_input in) {
  switch (in.mode) {
    case EM_THROW:
      if (p->used) em_run_fails(p, in.value.p);
      else em_pass(p, in);
      break;
    case EM_FAIL:
      if (p->used) {
        em_ref shown = em_show_failure(in.value.p);
        em_buf b = {NULL, 0, 0};
        em_buf_puts(&b, p->where);
        em_buf_puts(&b, " failed after resume: ");
        if (shown != NULL) em_buf_put(&b, EM_STR_BYTES(shown), EM_STR_LEN(shown));
        em_drop(shown);
        em_run_fails(p, em_buf_finish(&b));
      } else {
        em_pass(p, in);
      }
      break;
    default:
      em_input_drop(in);
      break;
  }
}

static void em_resume_with(em_ref env, em_input in) {
  em_perform *p = (em_perform *)env->slots[1].h;
  if (em_code_cur == NULL && (p->run != em_run_id || em_root_cur == NULL || em_root_cur->over)) {
    em_input_drop(in);
    return;
  }
  if (p->used) {
    em_input_drop(in);
    em_buf b = {NULL, 0, 0};
    em_buf_puts(&b, "resume called twice in ");
    em_buf_puts(&b, p->where);
    em_ref msg = em_buf_finish(&b);
    em_raise(msg);
    em_drop(msg);
    return;
  }
  em_pass(p, in);
}

static void em_resume_void(em_ref env) { em_resume_with(env, em_in_value(em_zero(), false)); }

static void em_resume_i32(em_ref env, int32_t v) {
  em_word w = em_zero();
  w.i = v;
  em_resume_with(env, em_in_value(w, false));
}

static void em_resume_i64(em_ref env, int64_t v) {
  em_word w;
  w.l = v;
  em_resume_with(env, em_in_value(w, false));
}

static void em_resume_f64(em_ref env, double v) {
  em_word w;
  w.f = v;
  em_resume_with(env, em_in_value(w, false));
}

static void em_resume_ref(em_ref env, em_ref v) {
  em_word w;
  w.p = v;
  em_resume_with(env, em_in_value(w, true));
}

em_ref em_resume_new(em_ref handler, const char *op, int32_t repr) {
  em_perform *p = em_rt_alloc(sizeof(em_perform));
  p->refs = 1;
  p->run = em_run_id;
  const char *name = handler->hdr.desc->name;
  size_t n = strlen(op) + strlen(name) + 32;
  p->where = malloc(n);
  if (p->where == NULL) em_out_of_memory();
  snprintf(p->where, n, "operation `%s` of handler `%s`", op, name);
  if (em_exhaustion) {
    p->op = op;
    p->handler = name;
  }
  p->sync = em_sync_depth > 0;
  p->sync_phase = true;
  p->prev_main = em_cur_main;
  p->prev_impl = em_cur_impl;
  em_cur_main = false;
  em_cur_impl = NULL;
  em_ref rs = em_alloc(&em_desc_resume, 2);
  switch (repr) {
    case EM_REPR_I32:
      rs->slots[0].fn = (em_fnptr)em_resume_i32;
      break;
    case EM_REPR_I64:
      rs->slots[0].fn = (em_fnptr)em_resume_i64;
      break;
    case EM_REPR_F64:
      rs->slots[0].fn = (em_fnptr)em_resume_f64;
      break;
    case EM_REPR_REF:
      rs->slots[0].fn = (em_fnptr)em_resume_ref;
      break;
    default:
      rs->slots[0].fn = (em_fnptr)em_resume_void;
      break;
  }
  rs->slots[1].h = p;
  em_dup(rs);
  return rs;
}

static em_word em_perform_resume(em_ref fr, em_word in);
static const uint8_t em_refs_perform[4] = {0, 0, 1, 1};
static const em_desc em_desc_perform = {EM_KIND_FIELDS, 4, 0, -1, "operation", NULL,
                                        em_refs_perform, 0, NULL};

em_word em_perform_end(em_ref rs) {
  em_perform *p = (em_perform *)rs->slots[1].h;
  if (em_suspending && em_code_cur != NULL) {
    /* In the kernel, the implementation is part of the code of its caller: this call goes on when
     * the implementation has ended. */
    em_ref fr = em_frame_new(&em_desc_perform, em_perform_resume, 0, 1);
    fr->slots[3].p = rs;
    em_frame_push(fr);
    return em_zero();
  }
  p->refs++;
  em_cur_main = p->prev_main;
  em_cur_impl = p->prev_impl;
  if (em_suspending) {
    /* The implementation suspended before it resumed: it goes on as another continuation of the
     * same fiber, and runs to its end without suspending once it resumes (E4305). */
    em_ref chain;
    em_wait *w = em_take_suspension(NULL, &chain);
    if (w == NULL) {
      em_drop(chain);
    } else {
      p->refs++;
      p->impl_open = true;
      em_suspended(em_root_cur, em_cur, w, chain, EM_END_IMPL, p);
    }
  } else if (em_defect != NULL) {
    em_ref d = em_defect;
    em_defect = NULL;
    em_settled(p, em_in_ref(EM_THROW, d));
  } else if (em_failure != NULL) {
    em_ref e = em_failure;
    em_failure = NULL;
    em_settled(p, em_in_ref(EM_FAIL, e));
  }
  p->sync_phase = false;
  em_drop(rs);
  em_word out = em_zero();
  bool dead = em_code_cur != NULL ? false
              : p->sync          ? em_sync_defect != NULL
                                 : em_root_cur == NULL || em_root_cur->over;
  if (dead) {
    if (p->has_now) em_input_drop(p->now);
    p->has_now = false;
    em_suspend_on(NULL);
  } else if (p->has_now) {
    p->has_now = false;
    out = em_input_put(p->now);
  } else {
    em_wait *w = em_wait_new(EM_WAIT_PERFORM, false);
    p->refs++;
    w->on_drop = p;
    em_wait_ref(w);
    p->caller = w;
    em_suspend_on(w);
  }
  em_perform_unref(p);
  return out;
}

static em_word em_perform_resume(em_ref fr, em_word in) {
  (void)in;
  em_ref rs = fr->slots[3].p;
  em_frame_free(fr);
  return em_perform_end(rs);
}

/* ---- Calls of suspending code from non-suspending functions (spec 8.7) ---- */

void em_sync_enter(void) { em_sync_depth++; }

/* Drops the request of a continuation unwound in place. */
static void em_sync_forget(em_wait *w) {
  if (w->task != NULL) em_task_cancel(w->task);
  /* Out of the line of the Semaphore or Queue, which would keep the wait, and the wait it. */
  if (w->leave != NULL) {
    void (*leave)(em_wait *) = w->leave;
    w->leave = NULL;
    leave(w);
  }
  em_perform *p = w->on_drop;
  if (p != NULL) {
    w->on_drop = NULL;
    if (p->caller == w) {
      p->caller = NULL;
      em_wait_unref(w);
    }
    em_perform_unref(p);
  }
  em_wait_unref(w);
}

/* The continuation to unwind for the request `w` of `chain`: with `em_exhaustion`, the implementation
 * `w` waits for, when it waits itself, is unwound first, and `chain` after it (`$drop`). */
static em_ref em_sync_unwound(em_wait *w, em_ref chain) {
  em_wait *iw = w->on_drop == NULL ? NULL : w->on_drop->impl_wait;
  if (!em_exhaustion || iw == NULL || !iw->live) return chain;
  /* The implementation of an operation it calls itself, before `em_take` lets go of it. */
  em_ref inner = em_sync_unwound(iw, iw->chain);
  iw->chain = NULL;
  em_take(iw->fiber->root, iw);
  /* The operation call keeps the wait of its implementation, so that wait lets go of the call. */
  em_perform *p = iw->impl;
  iw->impl = NULL;
  p->impl_open = false;
  em_perform_unref(p);
  em_wait_unref(iw);
  if (inner == NULL) return chain;
  em_ref tail = inner;
  while (tail->slots[2].p != NULL) tail = tail->slots[2].p;
  tail->slots[2].p = chain;
  return inner;
}

/* The defect of a with whose R is Immediate that stopped at `w` (`$sync`). */
static em_ref em_sync_exhausted(em_wait *w) {
  em_perform *p = w->on_drop;
  /* The implementation of the operation waits itself. */
  if (p != NULL && p->impl_wait != NULL && p->impl_wait->live) return em_sync_exhausted(p->impl_wait);
  const char *driver = p != NULL ? p->handler : w->driver;
  em_buf b = {NULL, 0, 0};
  em_buf_puts(&b, "deadlock in ");
  em_buf_puts(&b, driver);
  em_note(&b, "the body", p != NULL ? p->op : w->op, w->label, p != NULL ? driver : NULL);
  return em_buf_finish(&b);
}

void em_sync_leave(void) {
  em_sync_depth--;
  if (!em_suspending) return;
  em_ref chain;
  em_wait *w = em_take_suspension(NULL, &chain);
  em_input in;
  /* The with is exhausted (`em_exhaustion`): nothing outside can wake what it waits for. */
  em_ref exhausted = w != NULL && em_exhaustion ? em_sync_exhausted(w) : NULL;
  if (w == NULL) {
    em_drop(chain);
    chain = NULL;
    in = em_in_ref(EM_THROW, em_sync_defect != NULL ? em_sync_defect : em_interrupted_new(NULL));
    em_sync_defect = NULL;
  } else {
    /* Not resumed in place, so never resumed: unwound as interrupted at once (spec 14.5). A
     * release that suspends again is cut short the same way. */
    chain = em_sync_unwound(w, chain);
    em_sync_forget(w);
    in = em_in_ref(EM_THROW, em_interrupted_new(NULL));
  }
  em_sync_depth++;
  while (chain != NULL) {
    em_ref fr = chain;
    chain = fr->slots[2].p;
    fr->slots[2].p = NULL;
    em_word out = ((em_resume_fn)fr->slots[0].fn)(fr, em_input_put(in));
    if (em_suspending) {
      em_wait *w2 = em_take_suspension(chain, &chain);
      if (w2 == NULL) {
        em_drop(chain);
        chain = NULL;
        in = em_in_ref(EM_THROW,
                       em_sync_defect != NULL ? em_sync_defect : em_interrupted_new(NULL));
        em_sync_defect = NULL;
        break;
      }
      chain = em_sync_unwound(w2, chain);
      em_sync_forget(w2);
      in = em_in_ref(EM_THROW, em_interrupted_new(NULL));
      continue;
    }
    in = em_input_taken(out, false);
  }
  em_sync_depth--;
  if (exhausted != NULL) {
    if (in.mode == EM_THROW && !em_is_interrupted(in.value.p)) {
      /* A release failed: a note, as for a task of a group. */
      em_ref cause = em_cause_new(EM_CAUSE_DIE, exhausted);
      em_ref other = em_cause_new(EM_CAUSE_DIE, in.value.p);
      em_cause_note(cause, other);
      exhausted = cause->slots[1].p;
      em_dup(exhausted);
      em_drop(cause);
      em_drop(other);
    } else {
      em_input_drop(in);
    }
    em_defect = exhausted;
    return;
  }
  if (in.mode == EM_THROW) {
    em_defect = in.value.p;
  } else {
    em_input_drop(in);
    em_defect = em_interrupted_new(NULL);
  }
}

/* ---- Run-time scopes of groups and backgrounds (`[task.group]`, `[task.background]`) ---- */

static em_word em_scope_body_resume(em_ref fr, em_word in);
static em_word em_scope_close_resume(em_ref fr, em_word in);
static em_word em_attempt_resume(em_ref fr, em_word in);

static const uint8_t em_refs_scope_body[5] = {0, 0, 1, 1, 0};
static const uint8_t em_refs_scope_close_ref[7] = {0, 0, 1, 1, 0, 0, 1};
static const uint8_t em_refs_scope_close_val[7] = {0, 0, 1, 1, 0, 0, 0};
static const em_desc em_desc_scope_body = {EM_KIND_FIELDS, 5, 0, -1, "Task.Group", NULL,
                                           em_refs_scope_body, 0, NULL};
static const em_desc em_desc_scope_close_ref = {EM_KIND_FIELDS, 7, 0, -1, "Task.Group", NULL,
                                                em_refs_scope_close_ref, 0, NULL};
static const em_desc em_desc_scope_close_val = {EM_KIND_FIELDS, 7, 0, -1, "Task.Group", NULL,
                                                em_refs_scope_close_val, 0, NULL};
static const em_desc em_desc_attempt = {EM_KIND_FIELDS, 4, 0, -1, "Exit.attempt", NULL,
                                        em_refs_frame1, 0, NULL};

static void em_scope_fin(em_ref o) {
  em_scope *s = em_scope_of(o);
  em_drop(s->first);
  em_wait_unref(s->closer);
  em_ivec_free(&s->children);
  em_rt_free(s);
}

/* A failure of the body or a task. In a group the first becomes the result and interrupts the
 * others; later ones are notes (`[task.group]`). A failure of a task of a background (a defect of
 * `on_failure`) stops nothing; the body's result decides what it becomes (`em_scope_finish`).
 * Takes the cause. */
static void em_scope_failed(em_scope *s, em_ref cause) {
  if (s->first != NULL) {
    em_cause_note(s->first, cause);
    em_drop(cause);
    return;
  }
  s->first = cause;
  if (s->background) return;
  s->closed = true;
  for (size_t i = 0; i < s->children.len; i++) {
    if (s->children.items[i] != NULL) em_interrupt_fiber(s->children.items[i], NULL);
  }
  if (!s->body_done) em_interrupt_fiber(s->fiber, s);
}

static void em_scope_child_ended(em_scope *s, em_fiber *child) {
  em_ivec_remove(&s->children, child, offsetof(em_fiber, scope_at));
  em_ref cause = child->cause;
  if (cause != NULL && cause->slots[0].i != EM_CAUSE_INTERRUPT) {
    em_dup(cause);
    em_scope_failed(s, cause);
  }
  if (s->children.live == 0 && s->closer != NULL) {
    em_wait *w = s->closer;
    s->closer = NULL;
    em_cont(w, em_in_value(em_zero(), false));
    em_wait_unref(w);
  }
}

/* After every task ended: for a group, the first failure, or how the body ended. For a background,
 * how the body ended, unless a task failed (a defect of `on_failure`): that is a defect of the
 * release of `Task.Background` (`[task.background]`, `[dyn.defect]`): the result when the body
 * ended with a value, an error or an interruption, and a note on the body's defect otherwise.
 * Takes `so` and `in`. */

static em_word em_scope_finish(em_ref so, em_input in) {
  em_scope *s = em_scope_of(so);
  s->ended = true;
  s->fiber->inner = s->parent;
  em_ref first = s->first;
  em_word out = em_zero();
  if (s->background && first != NULL) {
    em_ref d = first->slots[1].p;
    if (in.mode == EM_THROW && !em_is_interrupted(in.value.p)) {
      em_ref body = in.value.p;
      em_buf b = {NULL, 0, 0};
      em_buf_put(&b, EM_STR_BYTES(body), EM_STR_LEN(body));
      em_buf_puts(&b, "\nnote: the release of handler Task.Background also failed: ");
      em_buf_put(&b, EM_STR_BYTES(d), EM_STR_LEN(d));
      em_defect = em_buf_finish(&b);
      em_defect->hdr.u.h.aux = body->hdr.u.h.aux;
      em_drop(body);
    } else {
      em_input_drop(in);
      em_dup(d);
      em_defect = d;
    }
  } else if (first != NULL) {
    em_input_drop(in);
    em_ref v = first->slots[1].p;
    em_dup(v);
    if (first->slots[0].i == EM_CAUSE_FAIL) em_failure = v;
    else em_defect = v;
  } else {
    out = em_input_put(in);
  }
  em_drop(so);
  return out;
}

/* The body ended with `in`: a group closes, and the scope waits for the tasks left (`$scope`
 * after the body). A group interrupts them first; a background only when the body unwound by an
 * interruption or one is pending. Takes `so` and `in`. */
static em_word em_scope_body_done(em_ref so, int32_t repr, em_input in) {
  em_scope *s = em_scope_of(so);
  em_fiber *f = s->fiber;
  f->scopes--;
  em_vec_remove(&f->pending, s);
  em_vec_remove(&f->unwinds, s);
  s->body_done = true;
  if (!s->background) s->closed = true;
  bool interrupted = in.mode == EM_THROW && em_is_interrupted(in.value.p);
  /* Nothing can wake the tasks of a background either at a global exhaustion (`em_root::dying`). */
  bool dying = in.mode == EM_THROW && f->root->dying;
  if (!s->background) {
    if (in.mode == EM_FAIL) {
      em_dup(in.value.p);
      em_scope_failed(s, em_cause_new(EM_CAUSE_FAIL, in.value.p));
    } else if (in.mode == EM_THROW && !interrupted) {
      em_dup(in.value.p);
      em_scope_failed(s, em_cause_new(EM_CAUSE_DIE, in.value.p));
    }
  }
  if (s->background && (interrupted || dying || f->pending.len > 0)) s->interrupted = true;
  if (!s->background || interrupted || dying || f->pending.len > 0) {
    for (size_t i = 0; i < s->children.len; i++) {
    if (s->children.items[i] != NULL) em_interrupt_fiber(s->children.items[i], NULL);
  }
  }
  if (s->children.live == 0) return em_scope_finish(so, in);
  f->holds++;
  if (s->background) f->waiting = s;
  em_wait *w = em_wait_new(EM_WAIT_FIBER, true);
  em_wait_on(w, NULL, s->seq, NULL, NULL);
  em_wait_ref(w);
  em_wait_unref(s->closer);
  s->closer = w;
  em_suspend_on(w);
  em_ref fr = em_frame_new(in.ref ? &em_desc_scope_close_ref : &em_desc_scope_close_val,
                           em_scope_close_resume, 0, 4);
  fr->slots[3].p = so;
  fr->slots[4].l = 0;
  fr->slots[4].i = repr;
  fr->slots[5].l = 0;
  fr->slots[5].i = in.mode;
  fr->slots[6] = in.value;
  em_frame_push(fr);
  return em_zero();
}

static em_word em_scope_body_resume(em_ref fr, em_word in) {
  em_ref so = fr->slots[3].p;
  int32_t repr = fr->slots[4].i;
  em_frame_free(fr);
  return em_scope_body_done(so, repr, em_input_taken(in, repr == EM_REPR_REF));
}

static em_word em_scope_close_resume(em_ref fr, em_word in) {
  (void)in;
  em_ref so = fr->slots[3].p;
  em_input body = {fr->slots[5].i, fr->hdr.desc == &em_desc_scope_close_ref, fr->slots[6]};
  em_frame_free(fr);
  em_scope *s = em_scope_of(so);
  s->fiber->holds--;
  if (s->fiber->waiting == s) s->fiber->waiting = NULL;
  return em_scope_finish(so, body);
}

em_word em_fiber_scope(em_ref body, int32_t repr, bool background) {
  em_fiber *f = em_cur;
  if (f == NULL) em_unreachable();
  em_scope *s = em_rt_alloc(sizeof(em_scope));
  em_ref so = em_alloc(&em_desc_scope, 1);
  so->slots[0].h = s;
  s->self = so;
  s->fiber = f;
  s->background = background;
  s->depth = f->scopes++;
  s->parent = f->inner;
  s->seq = s->from = ++em_ages;
  s->total = 1;
  f->inner = s;
  em_dup(so);
  em_word out = em_call1(body, so, repr);
  if (em_suspending) {
    em_ref fr = em_frame_new(&em_desc_scope_body, em_scope_body_resume, 0, 2);
    fr->slots[3].p = so;
    fr->slots[4].l = 0;
    fr->slots[4].i = repr;
    em_frame_push(fr);
    return em_zero();
  }
  return em_scope_body_done(so, repr, em_input_taken(out, repr == EM_REPR_REF));
}

/* Whether the with of a background was interrupted from outside (`[task.background]`). While the
 * body runs, an interruption of the whole fiber or of the body of an enclosing scope (a smaller
 * depth), pending or unwinding, reaches the with from outside; one of an inner scope does not. */
static bool em_scope_interrupted(em_scope *s) {
  if (s->interrupted) return true;
  if (s->body_done) return false;
  em_fiber *f = s->fiber;
  if (f->unwinding) return true;
  for (size_t i = 0; i < f->pending.len + f->unwinds.len; i++) {
    em_scope *t = i < f->pending.len ? f->pending.items[i] : f->unwinds.items[i - f->pending.len];
    if (t == NULL || t->depth < s->depth) return true;
  }
  return false;
}

/* `tasks.start(f)` (`[task.group]`) and `bg.start(f)` (`[task.background]`). A background does not
 * close: a task started after its with was interrupted from outside is interrupted before it
 * starts running, so it ends without calling `f` and `on_failure` is not called for it. The
 * release waits for it like any other task. */
em_ref em_fiber_fork(em_ref so, em_ref fn) {
  em_scope *s = em_scope_of(so);
  if (s->closed) {
    em_raise_cstr("task group was used after it closed");
    return NULL;
  }
  em_root *r = em_root_cur;
  em_fiber *child = em_fiber_new(r, s);
  em_ivec_push(&s->children, child, offsetof(em_fiber, scope_at));
  if (s->background && em_scope_interrupted(s)) em_vec_push(&child->pending, NULL);
  em_job job = em_job_of(EM_JOB_BEGIN, NULL);
  em_dup(child->self);
  job.fiber = child;
  em_dup(fn);
  job.fn = fn;
  if (em_exhaustion) {
    em_count(r, s, 1);
    em_queue_push(&r->started, job);
  } else {
    em_schedule(r, job);
  }
  em_dup(child->self);
  return child->self;
}

em_word em_fiber_join(em_ref h, int32_t repr) {
  if (em_interrupt_here()) return em_zero();
  em_fiber *c = em_fiber_of(h);
  if (c->ended) return em_input_put(em_watch_settle(c, EM_VERB_JOIN, repr));
  em_wait *w = em_wait_new(EM_WAIT_FIBER, false);
  em_wait_on(w, "join", c->scope == NULL ? 0 : c->scope->seq, NULL, NULL);
  em_watch_add(&c->watchers, w, EM_VERB_JOIN, repr);
  em_suspend_on(w);
  return em_zero();
}

/* ---- Exit.attempt (spec 11.5) ---- */

static em_ref em_attempt_finish(int32_t repr, em_input in) {
  em_word v;
  switch (in.mode) {
    case EM_THROW:
      if (em_is_interrupted(in.value.p) || (em_cur != NULL && em_is_unwinding(em_cur))) {
        em_defect = in.value.p;
        return NULL;
      }
      if (em_cur != NULL) em_cur->root->dying = false;
      v.p = em_cause_new(EM_CAUSE_DIE, in.value.p);
      return em_exit_new(1, v, true);
    case EM_FAIL:
      v.p = em_cause_new(EM_CAUSE_FAIL, in.value.p);
      return em_exit_new(1, v, true);
    default:
      return em_exit_new(0, in.value, repr == EM_REPR_REF);
  }
}

static em_word em_attempt_resume(em_ref fr, em_word in) {
  int32_t repr = fr->slots[3].i;
  em_frame_free(fr);
  em_word out;
  out.p = em_attempt_finish(repr, em_input_taken(in, repr == EM_REPR_REF));
  return out;
}

em_ref em_fiber_attempt(em_ref fn, int32_t repr) {
  em_word out = em_call0(fn, repr);
  if (em_suspending) {
    em_ref fr = em_frame_new(&em_desc_attempt, em_attempt_resume, 0, 1);
    fr->slots[3].l = 0;
    fr->slots[3].i = repr;
    em_frame_push(fr);
    return NULL;
  }
  return em_attempt_finish(repr, em_input_taken(out, repr == EM_REPR_REF));
}

/* ---- Deferred (`[task.deferred]`) ----
 *
 * A Deferred, a Semaphore and a Queue live as long as the with of their built-in handler, and the
 * types keep their capabilities from leaving it, so they are not tied to a scope. */

static void em_deferred_fin(em_ref o) {
  em_deferred *d = (em_deferred *)o->slots[0].h;
  if (d->full && d->ref) em_drop(d->value.p);
  for (size_t i = 0; i < d->waiters.len; i++) {
    em_watch *watch = d->waiters.items[i];
    em_wait_unref(watch->w);
    free(watch);
  }
  em_vec_free(&d->waiters);
  em_drop(d->cell.label);
  em_rt_free(d);
}

static em_deferred *em_deferred_of(em_ref o) { return (em_deferred *)o->slots[0].h; }

em_ref em_fiber_deferred(void) {
  em_deferred *d = em_rt_alloc(sizeof(em_deferred));
  em_ref o = em_alloc(&em_desc_deferred, 1);
  o->slots[0].h = d;
  d->self = o;
  d->cell.seq = ++em_ages;
  return o;
}

int32_t em_deferred_complete(em_ref o, em_word value, int32_t repr) {
  em_deferred *d = em_deferred_of(o);
  if (d->full) return 0;
  d->full = true;
  d->ref = repr == EM_REPR_REF;
  d->value = value;
  if (d->ref) em_dup(value.p);
  em_vec waiters = d->waiters;
  memset(&d->waiters, 0, sizeof d->waiters);
  for (size_t i = 0; i < waiters.len; i++) {
    em_watch *watch = waiters.items[i];
    if (d->ref) em_dup(value.p);
    em_cont(watch->w, em_in_value(value, d->ref));
    em_wait_unref(watch->w);
    free(watch);
  }
  em_vec_free(&waiters);
  return 1;
}

em_word em_deferred_await(em_ref o, int32_t repr) {
  if (em_interrupt_here()) return em_zero();
  em_deferred *d = em_deferred_of(o);
  if (d->full) {
    if (d->ref) em_dup(d->value.p);
    return d->value;
  }
  em_wait *w = em_wait_new(EM_WAIT_FIBER, false);
  em_wait_on(w, "await", d->cell.seq, d->cell.label, "Deferred");
  em_watch_add(&d->waiters, w, EM_VERB_DEFERRED, repr);
  em_suspend_on(w);
  return em_zero();
}

em_ref em_deferred_poll(em_ref o, int32_t repr) {
  em_deferred *d = em_deferred_of(o);
  if (!d->full) return EM_NONE;
  if (d->ref) em_dup(d->value.p);
  return em_some(d->value, repr == EM_REPR_REF);
}

/* ---- Semaphore and Queue (`[task.semaphore]`, `[task.queue]`) ----
 *
 * Fibers wait in first-in first-out lines (`em_line` of `em_line_entry`). A fiber given what it
 * waits for (permits, a value, the news that the queue is closed) is taken out of the line and
 * woken with `em_cont_served`. A fiber interrupted while it waits leaves its line when its wait is
 * dropped (`em_wait::leave`). Each operation that serves others holds its object meanwhile, since
 * a served wait drops its reference to it. */

/* A fiber in a line (`w`, counted), or a value in a queue (`w` is NULL). */
typedef struct em_line_entry {
  em_wait *w;
  int32_t n;
  em_word value;
  bool ref;
} em_line_entry;

/* A first-in first-out line: the entries from `head` to `v.len`. Taking the front moves `head`
 * instead of moving the rest, so a line or a queue of many entries costs constant time per entry;
 * the taken prefix is squeezed out once it is most of the array. */
typedef struct em_line {
  em_vec v;
  size_t head;
} em_line;

static size_t em_line_len(const em_line *l) { return l->v.len - l->head; }
static em_line_entry *em_line_front(const em_line *l) { return l->v.items[l->head]; }

typedef struct em_semaphore {
  em_cell cell;
  em_ref self;
  int32_t permits;
  int32_t free;
  em_line line;
} em_semaphore;

typedef struct em_qcell {
  em_cell cell;
  em_ref self;
  int32_t capacity;
  bool closed;
  /* Values, front first. */
  em_line items;
  /* Fibers waiting to take (only while `items` is empty) and to offer (only while it is full;
   * their entries hold the values). */
  em_line takers;
  em_line offerers;
} em_qcell;

static em_semaphore *em_semaphore_of(em_ref o) { return (em_semaphore *)o->slots[0].h; }
static em_qcell *em_qcell_of(em_ref o) { return (em_qcell *)o->slots[0].h; }

static em_line_entry *em_line_shift(em_line *l) {
  em_line_entry *e = l->v.items[l->head++];
  if (l->head == l->v.len) {
    l->head = 0;
    l->v.len = 0;
  } else if (l->head > 32 && l->head * 2 > l->v.len) {
    memmove(l->v.items, l->v.items + l->head, (l->v.len - l->head) * sizeof(void *));
    l->v.len -= l->head;
    l->head = 0;
  }
  return e;
}

/* Adds the entry `e` at the end. */
static void em_line_append(em_line *l, em_line_entry *e) { em_vec_push(&l->v, e); }

static em_line_entry *em_line_push(em_line *l, em_wait *w, int32_t n, em_word value, bool ref) {
  em_line_entry *e = em_rt_alloc(sizeof(em_line_entry));
  e->w = w;
  e->n = n;
  e->value = value;
  e->ref = ref;
  em_line_append(l, e);
  return e;
}

/* Suspends the current fiber in the line `v` of `owner`. */
static void em_line_wait(em_line *v, em_ref owner, void (*leave)(em_wait *), int32_t n,
                         em_word value, bool ref, const char *op) {
  em_wait *w = em_wait_new(EM_WAIT_FIBER, false);
  em_cell *cell = owner->slots[0].h;
  em_wait_on(w, op, cell->seq, cell->label, owner->hdr.desc->name);
  em_wait_ref(w);
  em_line_push(v, w, n, value, ref);
  w->leave = leave;
  em_dup(owner);
  w->owner = owner;
  em_suspend_on(w);
}

/* Takes the entry of `w` out of `v`; false if it is not there. Drops a value it holds. */
static bool em_line_remove(em_line *l, em_wait *w) {
  em_vec *v = &l->v;
  for (size_t i = l->head; i < v->len; i++) {
    em_line_entry *e = v->items[i];
    if (e->w != w) continue;
    memmove(v->items + i, v->items + i + 1, (v->len - i - 1) * sizeof(void *));
    v->len--;
    if (l->head == v->len) l->head = v->len = 0;
    if (e->ref) em_drop(e->value.p);
    em_wait_unref(w);
    em_rt_free(e);
    return true;
  }
  return false;
}

static void em_line_free(em_line *l) {
  for (size_t i = l->head; i < l->v.len; i++) {
    em_line_entry *e = l->v.items[i];
    if (e->ref) em_drop(e->value.p);
    em_wait_unref(e->w);
    em_rt_free(e);
  }
  em_vec_free(&l->v);
  l->head = 0;
}

static em_word em_word_i32(int32_t i) {
  em_word w = em_zero();
  w.i = i;
  return w;
}

static em_word em_word_ref(em_ref p) {
  em_word w = em_zero();
  w.p = p;
  return w;
}

/* A new Semaphore or Queue object, holding `h`. */
static em_ref em_cell_new(const em_desc *desc, void *h) {
  em_ref o = em_alloc(desc, 1);
  o->slots[0].h = h;
  return o;
}

/* Semaphore */

static void em_semaphore_fin(em_ref o) {
  em_semaphore *s = em_semaphore_of(o);
  em_line_free(&s->line);
  em_drop(s->cell.label);
  em_rt_free(s);
}

/* Gives permits to the fibers at the front of the line while enough are free for the first. */
static void em_semaphore_serve(em_semaphore *s) {
  em_dup(s->self);
  while (em_line_len(&s->line) > 0) {
    em_line_entry *e = em_line_front(&s->line);
    if (e->n > s->free) break;
    em_line_shift(&s->line);
    s->free -= e->n;
    em_wait *w = e->w;
    em_rt_free(e);
    em_cont_served(w, em_in_value(em_zero(), false));
    em_wait_unref(w);
  }
  em_drop(s->self);
}

static void em_semaphore_leave(em_wait *w) {
  em_semaphore *s = em_semaphore_of(w->owner);
  if (em_line_remove(&s->line, w)) em_semaphore_serve(s);
}

/* Raises the defect of a Semaphore asked for a bad number of permits by the handler member
 * `name`; true if it did. */
static bool em_semaphore_defect(em_semaphore *s, int32_t n, const char *name) {
  char buf[160];
  if (n < 1) {
    snprintf(buf, sizeof buf, "`%s` needs at least 1 permit, but got %d", name, (int)n);
    em_raise_cstr(buf);
    return true;
  }
  if (n > s->permits) {
    snprintf(buf, sizeof buf, "`%s` asked for %d permits of a semaphore with %d", name, (int)n,
             (int)s->permits);
    em_raise_cstr(buf);
    return true;
  }
  return false;
}

em_ref em_fiber_semaphore(int32_t permits) {
  if (permits < 1) {
    char buf[96];
    snprintf(buf, sizeof buf, "semaphore needs at least 1 permit, but got %d", (int)permits);
    em_raise_cstr(buf);
    return NULL;
  }
  em_semaphore *s = em_rt_alloc(sizeof(em_semaphore));
  em_ref o = em_cell_new(&em_desc_semaphore, s);
  s->self = o;
  s->cell.seq = ++em_ages;
  s->permits = permits;
  s->free = permits;
  return o;
}

/* The init of `Permits`: waits until `n` permits are free and no fiber is ahead. */
void em_semaphore_acquire(em_ref o, int32_t n) {
  if (em_interrupt_here()) return;
  em_semaphore *s = em_semaphore_of(o);
  if (em_semaphore_defect(s, n, "Permits")) return;
  if (em_line_len(&s->line) == 0 && s->free >= n) {
    s->free -= n;
    return;
  }
  em_line_wait(&s->line, o, em_semaphore_leave, n, em_zero(), false, "Permits");
}

int32_t em_semaphore_try_acquire(em_ref o, int32_t n) {
  em_semaphore *s = em_semaphore_of(o);
  if (em_semaphore_defect(s, n, "TryPermits")) return 0;
  if (em_line_len(&s->line) > 0 || s->free < n) return 0;
  s->free -= n;
  return 1;
}

/* The release of `Permits` and `TryPermits`. */
void em_semaphore_release(em_ref o, int32_t n) {
  em_semaphore *s = em_semaphore_of(o);
  s->free += n;
  em_semaphore_serve(s);
}

int32_t em_semaphore_available(em_ref o) {
  return em_semaphore_of(o)->free;
}

/* Queue */

static void em_qcell_fin(em_ref o) {
  em_qcell *q = em_qcell_of(o);
  for (size_t i = q->items.head; i < q->items.v.len; i++) {
    em_line_entry *e = q->items.v.items[i];
    if (e->ref) em_drop(e->value.p);
    em_rt_free(e);
  }
  em_vec_free(&q->items.v);
  em_line_free(&q->takers);
  em_line_free(&q->offerers);
  em_drop(q->cell.label);
  em_rt_free(q);
}

/* Adds `value` (owned): to the first fiber waiting to take, or at the end. The caller has checked
 * that it fits. */
static void em_qcell_put(em_qcell *q, em_word value, bool ref) {
  if (em_line_len(&q->takers) == 0) {
    em_line_push(&q->items, NULL, 0, value, ref);
    return;
  }
  em_line_entry *e = em_line_shift(&q->takers);
  em_wait *w = e->w;
  em_rt_free(e);
  em_cont_served(w, em_in_value(em_word_ref(em_some(value, ref)), true));
  em_wait_unref(w);
}

/* Removes the value at the front as an Option (owned); the value of the first fiber waiting to
 * offer takes its place at the end. */
static em_ref em_qcell_shift(em_qcell *q) {
  em_line_entry *e = em_line_shift(&q->items);
  em_ref some = em_some(e->value, e->ref);
  em_rt_free(e);
  if (em_line_len(&q->offerers) > 0) {
    em_line_entry *o = em_line_shift(&q->offerers);
    em_wait *w = o->w;
    o->w = NULL;
    em_line_append(&q->items, o);
    em_cont_served(w, em_in_value(em_word_i32(1), false));
    em_wait_unref(w);
  }
  return some;
}

static void em_qcell_leave(em_wait *w) {
  em_qcell *q = em_qcell_of(w->owner);
  if (!em_line_remove(&q->takers, w)) em_line_remove(&q->offerers, w);
}

em_ref em_fiber_queue(int32_t capacity) {
  if (capacity < 1) {
    char buf[96];
    snprintf(buf, sizeof buf, "queue needs a capacity of at least 1, but got %d", (int)capacity);
    em_raise_cstr(buf);
    return NULL;
  }
  em_qcell *q = em_rt_alloc(sizeof(em_qcell));
  em_ref o = em_cell_new(&em_desc_qcell, q);
  q->self = o;
  q->cell.seq = ++em_ages;
  q->capacity = capacity;
  return o;
}

/* `offer` of a Queue: False when the queue is closed (lowering makes it the failure QueueClosed). */
em_word em_queue_offer(em_ref o, em_word value, int32_t repr) {
  if (em_interrupt_here()) return em_zero();
  em_qcell *q = em_qcell_of(o);
  if (q->closed) return em_word_i32(0);
  bool ref = repr == EM_REPR_REF;
  if (ref) em_dup(value.p);
  if (em_line_len(&q->items) < (size_t)q->capacity) {
    em_dup(o);
    em_qcell_put(q, value, ref);
    em_drop(o);
    return em_word_i32(1);
  }
  em_line_wait(&q->offerers, o, em_qcell_leave, 0, value, ref, "offer");
  return em_zero();
}

/* `take` of a Queue: None when the queue is closed and empty. */
em_word em_queue_take(em_ref o, int32_t repr) {
  (void)repr;
  if (em_interrupt_here()) return em_zero();
  em_qcell *q = em_qcell_of(o);
  if (em_line_len(&q->items) > 0) {
    em_dup(o);
    em_ref some = em_qcell_shift(q);
    em_drop(o);
    return em_word_ref(some);
  }
  if (q->closed) return em_word_ref(EM_NONE);
  em_line_wait(&q->takers, o, em_qcell_leave, 0, em_zero(), false, "take");
  return em_zero();
}

int32_t em_queue_try_offer(em_ref o, em_word value, int32_t repr) {
  em_qcell *q = em_qcell_of(o);
  if (q->closed || em_line_len(&q->items) >= (size_t)q->capacity) return 0;
  bool ref = repr == EM_REPR_REF;
  if (ref) em_dup(value.p);
  em_dup(o);
  em_qcell_put(q, value, ref);
  em_drop(o);
  return 1;
}

em_ref em_queue_poll(em_ref o, int32_t repr) {
  (void)repr;
  em_qcell *q = em_qcell_of(o);
  if (em_line_len(&q->items) == 0) return EM_NONE;
  em_dup(o);
  em_ref some = em_qcell_shift(q);
  em_drop(o);
  return some;
}

int32_t em_queue_size(em_ref o) {
  em_qcell *q = em_qcell_of(o);
  return (int32_t)em_line_len(&q->items);
}

/* The fibers waiting to take or to offer stop with QueueClosed. */
void em_queue_close(em_ref o) {
  em_qcell *q = em_qcell_of(o);
  if (q->closed) return;
  q->closed = true;
  em_dup(o);
  while (em_line_len(&q->takers) > 0) {
    em_line_entry *e = em_line_shift(&q->takers);
    em_wait *w = e->w;
    em_rt_free(e);
    em_cont_served(w, em_in_value(em_word_ref(EM_NONE), true));
    em_wait_unref(w);
  }
  while (em_line_len(&q->offerers) > 0) {
    em_line_entry *e = em_line_shift(&q->offerers);
    if (e->ref) em_drop(e->value.p);
    em_wait *w = e->w;
    em_rt_free(e);
    em_cont_served(w, em_in_value(em_word_i32(0), false));
    em_wait_unref(w);
  }
  em_drop(o);
}

/* ---- The kernel (`Std.Kernel`, experiment `docs/runtime-in-emela.md`) ----
 *
 * Code that can stop is the frames of its continuation, as for a fiber, without a scheduler: the
 * scheduler is written in Emela and calls `em_kernel_resume`. */

struct em_code {
  /* The function, until it starts. */
  em_ref f;
  /* The frames while it is stopped, innermost first. */
  em_ref chain;
  /* What it goes on with after an operation of the host, and the wait for it. */
  em_input in;
  em_wait *host;
  em_ref wake;
  int holds;
};

enum { EM_CODE_STOPPED = 0, EM_CODE_HOST = 1, EM_CODE_ENDED = 2, EM_CODE_INTERRUPTED = 3 };

static em_code *em_code_of(em_ref o) { return (em_code *)o->slots[0].h; }

static void em_code_fin(em_ref o) {
  em_code *c = em_code_of(o);
  em_drop(c->f);
  em_drop(c->chain);
  em_drop(c->wake);
  em_input_drop(c->in);
  if (c->host != NULL && c->host->code != NULL) {
    c->host->code = NULL;
    em_code_waits--;
  }
  em_wait_unref(c->host);
  em_rt_free(c);
}

static const em_desc em_desc_code = {EM_KIND_RUNTIME, 1, 0, -1, "Code", NULL,
                                     em_refs_none, 0, em_code_fin};

em_ref em_kernel_create(em_ref f) {
  em_code *c = em_rt_alloc(sizeof(em_code));
  em_ref o = em_alloc(&em_desc_code, 1);
  o->slots[0].h = c;
  em_dup(f);
  c->f = f;
  c->in = em_in_value(em_zero(), false);
  return o;
}

void em_kernel_stop(void) { em_suspend_on(em_wait_new(EM_WAIT_KERNEL, false)); }

static void em_kernel_hold(int by) { em_code_cur->holds += by; }

int32_t em_kernel_held(em_ref o) { return em_code_of(o)->holds > 0; }

static int32_t em_kernel_advance(em_code *c, bool interrupt) {
  em_input in = c->in;
  c->in = em_in_value(em_zero(), false);
  if (interrupt) {
    em_input_drop(in);
    in = em_in_ref(EM_THROW, em_interrupted_new(NULL));
  }
  em_word out = em_zero();
  bool started = c->f == NULL;
  if (!started) {
    em_ref f = c->f;
    c->f = NULL;
    if (interrupt) {
      em_drop(f);
      em_input_drop(in);
      return EM_CODE_INTERRUPTED;
    }
    out = em_call0(f, EM_REPR_VOID);
    em_drop(f);
  }
  em_ref chain = c->chain;
  c->chain = NULL;
  for (;;) {
    if (started) {
      if (chain == NULL) {
        if (in.mode != EM_THROW) {
          em_input_drop(in);
          return EM_CODE_ENDED;
        }
        if (em_is_interrupted(in.value.p)) {
          em_input_drop(in);
          return EM_CODE_INTERRUPTED;
        }
        em_input_put(in);
        return EM_CODE_ENDED;
      }
      em_ref fr = chain;
      chain = fr->slots[2].p;
      fr->slots[2].p = NULL;
      out = ((em_resume_fn)fr->slots[0].fn)(fr, em_input_put(in));
    }
    started = true;
    if (!em_suspending) {
      in = em_input_taken(out, false);
      continue;
    }
    em_wait *w = em_take_suspension(chain, &chain);
    int kind = w == NULL ? EM_WAIT_KERNEL : w->kind;
    if (kind == EM_WAIT_HOST) {
      c->chain = chain;
      c->host = w;
      return EM_CODE_HOST;
    }
    if (kind == EM_WAIT_KERNEL) {
      c->chain = chain;
      em_wait_unref(w);
      return EM_CODE_STOPPED;
    }
    /* A yield for fairness goes on at once. The rest needs a fiber of this runtime. */
    in = kind == EM_WAIT_PAUSE
             ? em_in_value(em_zero(), false)
             : em_in_ref(EM_THROW, em_str_cstr("this operation cannot wait in the kernel"));
    em_wait_unref(w);
  }
}

int32_t em_kernel_resume(em_ref o, int32_t interrupt) {
  em_code *prev = em_code_cur;
  em_code_cur = em_code_of(o);
  em_dup(o);
  int32_t status = em_kernel_advance(em_code_cur, interrupt != 0);
  em_code_cur = prev;
  em_drop(o);
  return status;
}

void em_kernel_host_wait(em_ref o, em_ref wake) {
  em_code *c = em_code_of(o);
  em_dup(wake);
  c->wake = wake;
  c->host->code = c;
  em_code_waits++;
}

static void em_kernel_host_done(em_code *c, em_input in) {
  em_ref wake = c->wake;
  c->wake = NULL;
  c->in = in;
  c->host->code = NULL;
  em_code_waits--;
  em_wait_unref(c->host);
  c->host = NULL;
  em_call1(wake, NULL, EM_REPR_VOID);
  em_drop(wake);
}

void em_kernel_host_cancel(em_ref o) {
  em_code *c = em_code_of(o);
  if (c->host == NULL) return;
  em_wait *w = c->host;
  c->host = NULL;
  if (w->code != NULL) em_code_waits--;
  w->code = NULL;
  if (w->task != NULL) em_task_cancel(w->task);
  em_wait_unref(w);
  em_drop(c->wake);
  c->wake = NULL;
}

void em_kernel_note(em_ref cause, em_ref later) { em_cause_note(cause, later); }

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
 * return normally: every other fiber of the run is interrupted (11.4), the fiber that wrote
 * unwinds as interrupted, and later writes to standard output are discarded. `em_exit` then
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

/* Standard output has been found closed. Raises the interruption that unwinds the current fiber
 * (the pending defect), unless the run has already ended. */
static void em_close_stdout(void) {
  em_stdout_closed = true;
  em_root *r = em_root_cur;
  if (r != NULL && !r->over) {
    for (size_t i = 0; i < r->fibers.len; i++) {
      em_fiber *f = r->fibers.items[i];
      if (f == NULL) continue;
      if (f != em_cur) em_interrupt_fiber(f, NULL);
    }
  }
  if (em_defect == NULL) em_raise_take(em_interrupted_new(NULL));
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

/* The arguments of the process after the name of the program (`Args` of `Std.Process`). */
static int em_argc = 0;
static char **em_argv = NULL;

void em_start(int argc, char **argv) {
  if (em_started) return;
  em_started = true;
  /* A write to a closed pipe fails with EPIPE instead (`[target.native.run]`). */
  signal(SIGPIPE, SIG_IGN);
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
  /* `em_root_cur` is the running launch: the mark that Emela code is running on this thread. */
  if (em_root_cur != NULL) {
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

/* ---- Tests (spec 13.4) ---- */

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

void em_test_result(const char *name) {
  const char *outcome = "ok";
  em_ref message = NULL;
  if (em_is_interrupted(em_defect)) {
    outcome = "interrupted";
    em_drop(em_defect);
    em_defect = NULL;
  } else if (em_defect != NULL) {
    outcome = "defect";
    message = em_defect;
    em_defect = NULL;
  } else if (em_failure != NULL) {
    outcome = "error";
    em_ref e = em_failure;
    em_failure = NULL;
    message = em_show_failure(e);
    if (em_defect != NULL) {
      em_drop(message);
      message = em_defect;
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
    em_ref at = strcmp(outcome, "defect") == 0 ? em_defect_location(message) : NULL;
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
    em_write_line(stderr, "defect: ", em_defect);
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
  em_drop(em_last_retired);
  em_last_retired = NULL;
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
