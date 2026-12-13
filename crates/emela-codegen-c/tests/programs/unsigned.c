/* The host side of `unsigned_external.emel` on C. */
#include <stdint.h>

#include "emela.h"

uint8_t emela_test_half8(uint8_t n) { return n >> 1; }
uint32_t emela_test_half32(uint32_t n) { return n >> 1; }
uint64_t emela_test_half64(uint64_t n) { return n >> 1; }
uint8_t emela_test_odd8(uint8_t n) { return (uint8_t)(n * 2 + 1); }
uint32_t emela_test_odd32(uint32_t n) { return n * 2 + 1; }
uint64_t emela_test_odd64(uint64_t n) { return n * 2 + 1; }

/* Completes at once, with the value it was given (`[ext.c-host]`). */
void emela_test_later8(uint8_t n, em_task *task) { em_complete_uint8(task, n); }
void emela_test_later32(uint32_t n, em_task *task) { em_complete_uint(task, n); }
void emela_test_later64(uint64_t n, em_task *task) { em_complete_uint64(task, n); }
