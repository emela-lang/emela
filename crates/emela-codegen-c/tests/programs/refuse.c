/* A host function that completes only when it is canceled, and then with a defect
 * (`@external(c, "./refuse.c", "emela_test_refuse")`). */
#include <stdio.h>

#include "emela.h"

static void emela_test_refused(em_task *task, void *ctx) {
  (void)ctx;
  puts("canceled");
  em_complete_defect(task, "refused");
}

void emela_test_refuse(em_task *task) {
  puts("started");
  em_on_cancel(task, emela_test_refused, NULL);
}
