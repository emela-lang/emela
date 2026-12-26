/* A host function that drops the task without a registration and without completing it
 * (`@external(c, "./never.c", "emela_test_never")`). */
#include "emela.h"

void emela_test_never(em_task *task) { (void)task; }
