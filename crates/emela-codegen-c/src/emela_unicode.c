/* Grapheme clusters (UAX #29, Unicode 17.0.0): `String.length`, `String.chars` and
 * `String.split` with an empty separator (spec 16.2).
 *
 * Appended to emela_runtime.c after the generated emela_unicode_tables.c (`RUNTIME_C` in
 * lib.rs), so it reads the runtime's static helpers and the tables directly. The rules are those
 * of the WASM runtime (crates/emela-codegen-wasm/src/emit/runtime/text/unicode.rs), whose Rust
 * reference model is tested against the whole GraphemeBreakTest.txt; this file follows that
 * model step for step.
 *
 * `em_grapheme_end` walks the code points from a boundary and applies GB3 to GB13, carrying the
 * state the rules need: the previous `Grapheme_Cluster_Break` class, the
 * `Extended_Pictographic` run of GB11, the regional indicator run of GB12/GB13, and the
 * `Indic_Conjunct_Break` chain of GB9c. */

/* The class of `cp` in a table with `count` entries, or 0 if no range has it. The search finds
 * the last entry whose `first` is at most `cp`; `cp` is in that range when it is at most `last`. */
static uint8_t em_ucd_class(const em_ucd_range *table, size_t count, uint32_t cp) {
  if (count == 0 || cp < table[0].first) return 0;
  size_t lo = 0, hi = count;
  while (hi - lo > 1) {
    size_t mid = lo + (hi - lo) / 2;
    if (table[mid].first <= cp) {
      lo = mid;
    } else {
      hi = mid;
    }
  }
  uint32_t last = table[lo].last_class & 0xFFFFFF;
  return cp <= last ? (uint8_t)(table[lo].last_class >> 24) : 0;
}

#define EM_UCD_COUNT(table) (sizeof(table) / sizeof((table)[0]))

/* The `Grapheme_Cluster_Break` class of `cp`. ASCII is computed without a search, and the Hangul
 * syllables from the code point (LV is index 0 mod 28, LVT any other). */
static uint8_t em_gcb(uint32_t cp) {
  if (cp < 0x80) {
    if (cp == 0x0D) return EM_GCB_CR;
    if (cp == 0x0A) return EM_GCB_LF;
    if (cp < 0x20 || cp == 0x7F) return EM_GCB_CONTROL;
    return 0;
  }
  if (cp >= 0xAC00 && cp <= 0xD7A3) {
    return (cp - 0xAC00) % 28 == 0 ? EM_GCB_LV : EM_GCB_LVT;
  }
  return em_ucd_class(em_ucd_gcb, EM_UCD_COUNT(em_ucd_gcb), cp);
}

static bool em_ext_pict(uint32_t cp) {
  return em_ucd_class(em_ucd_extended_pictographic, EM_UCD_COUNT(em_ucd_extended_pictographic),
                      cp) != 0;
}

static uint8_t em_incb(uint32_t cp) {
  return em_ucd_class(em_ucd_incb, EM_UCD_COUNT(em_ucd_incb), cp);
}

static bool em_gcb_control(uint8_t cls) {
  return cls == EM_GCB_CONTROL || cls == EM_GCB_CR || cls == EM_GCB_LF;
}

/* The state the rules carry from the code points already in the cluster. */
typedef struct {
  uint8_t prev;
  /* GB11: 0 none, 1 after `Extended_Pictographic Extend*`, 2 after its ZWJ. */
  uint8_t ep;
  /* GB12/GB13: the length of the regional indicator run ending at `prev`. Only its parity is
   * read, so wrapping around at 256 does not matter. */
  uint8_t ri;
  /* GB9c: 0 none, 1 after a consonant, 2 after a consonant and a linker. */
  uint8_t chain;
} em_break_state;

static em_break_state em_break_state_after(uint32_t cp) {
  em_break_state st;
  st.prev = em_gcb(cp);
  st.ep = em_ext_pict(cp) ? 1 : 0;
  st.ri = st.prev == EM_GCB_REGIONAL_INDICATOR ? 1 : 0;
  st.chain = em_incb(cp) == EM_INCB_CONSONANT ? 1 : 0;
  return st;
}

/* The byte offset where the cluster that starts at `start` (a boundary, below `n`) ends. */
static size_t em_grapheme_end(const unsigned char *s, size_t n, size_t start) {
  uint32_t cp;
  size_t i = start + em_utf8_next(s, start, &cp);
  /* ASCII other than CR is a cluster of its own unless the next code point extends it; the
   * common case of ASCII followed by ASCII needs no table. */
  if (cp < 0x80 && cp != 0x0D && (i >= n || s[i] < 0x80)) return i;
  em_break_state st = em_break_state_after(cp);
  while (i < n) {
    size_t len = em_utf8_next(s, i, &cp);
    uint8_t cls = em_gcb(cp);
    uint8_t cur = em_incb(cp);
    bool pict = em_ext_pict(cp);
    /* GB3 to GB13: a break unless one of the rules says no break. */
    bool no_break =
        (st.prev == EM_GCB_CR && cls == EM_GCB_LF) ||
        (!em_gcb_control(st.prev) && !em_gcb_control(cls) &&
         (
             /* GB6: L x (L | V | LV | LVT) */
             (st.prev == EM_GCB_L && (cls == EM_GCB_L || cls == EM_GCB_V || cls == EM_GCB_LV ||
                                      cls == EM_GCB_LVT)) ||
             /* GB7: (LV | V) x (V | T) */
             ((st.prev == EM_GCB_LV || st.prev == EM_GCB_V) &&
              (cls == EM_GCB_V || cls == EM_GCB_T)) ||
             /* GB8: (LVT | T) x T */
             ((st.prev == EM_GCB_LVT || st.prev == EM_GCB_T) && cls == EM_GCB_T) ||
             /* GB9: x (Extend | ZWJ). GB9a: x SpacingMark. GB9b: Prepend x */
             cls == EM_GCB_EXTEND || cls == EM_GCB_ZWJ || cls == EM_GCB_SPACING_MARK ||
             st.prev == EM_GCB_PREPEND ||
             /* GB9c: a consonant after a consonant and a linker */
             (cur == EM_INCB_CONSONANT && st.chain == 2) ||
             /* GB11: Extended_Pictographic Extend* ZWJ x Extended_Pictographic */
             (st.ep == 2 && pict) ||
             /* GB12/GB13: an even number of regional indicators before this one */
             (st.prev == EM_GCB_REGIONAL_INDICATOR && cls == EM_GCB_REGIONAL_INDICATOR &&
              st.ri % 2 == 1)));
    if (!no_break) return i;
    if (pict || (cls == EM_GCB_EXTEND && st.ep == 1)) {
      st.ep = 1;
    } else if (cls == EM_GCB_ZWJ && st.ep == 1) {
      st.ep = 2;
    } else {
      st.ep = 0;
    }
    st.ri = cls == EM_GCB_REGIONAL_INDICATOR ? (uint8_t)(st.ri + 1) : 0;
    if (cur == EM_INCB_CONSONANT) {
      st.chain = 1;
    } else if (st.chain >= 1 && cur == EM_INCB_LINKER) {
      st.chain = 2;
    } else if (!(st.chain >= 1 && cur == EM_INCB_EXTEND)) {
      st.chain = 0;
    }
    st.prev = cls;
    i += len;
  }
  return n;
}

int32_t em_string_length(em_ref s) {
  const unsigned char *bytes = (const unsigned char *)EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s);
  int32_t count = 0;
  for (size_t i = 0; i < n; i = em_grapheme_end(bytes, n, i)) count++;
  return count;
}

em_ref em_string_chars(em_ref s) {
  em_list_builder b = {NULL, NULL};
  const char *bytes = EM_STR_BYTES(s);
  size_t n = EM_STR_LEN(s);
  for (size_t i = 0; i < n;) {
    size_t end = em_grapheme_end((const unsigned char *)bytes, n, i);
    em_push_str(&b, bytes + i, end - i);
    i = end;
  }
  return b.head;
}

#undef EM_UCD_COUNT
