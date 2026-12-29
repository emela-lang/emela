#include <stdio.h>
#include <stdlib.h>

int main(int argc, char **argv) {
  int n = argc > 1 ? atoi(argv[1]) : 7;
  int *perm = malloc(sizeof(int) * n), *perm1 = malloc(sizeof(int) * n), *count = malloc(sizeof(int) * n);
  int max = 0, sum = 0, index = 0, r = n;
  for (int i = 0; i < n; i++) { perm1[i] = i; count[i] = 0; }
  for (;;) {
    for (; r != 1; r--) count[r - 1] = r;
    for (int i = 0; i < n; i++) perm[i] = perm1[i];
    int flips = 0, k;
    while ((k = perm[0]) != 0) {
      for (int lo = 0, hi = k; lo < hi; lo++, hi--) { int t = perm[lo]; perm[lo] = perm[hi]; perm[hi] = t; }
      flips++;
    }
    if (flips > max) max = flips;
    sum += index % 2 == 0 ? flips : -flips;
    for (;;) {
      if (r == n) {
        printf("%d\n%d\n", sum, max);
        free(perm); free(perm1); free(count);
        return 0;
      }
      int first = perm1[0];
      for (int i = 0; i < r; i++) perm1[i] = perm1[i + 1];
      perm1[r] = first;
      if (--count[r] > 0) break;
      r++;
    }
    index++;
  }
}
