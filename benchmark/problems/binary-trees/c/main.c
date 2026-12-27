#include <stdio.h>
#include <stdlib.h>

typedef struct node { struct node *left, *right; } node;

static node *build(int depth) {
  node *t = malloc(sizeof(node));
  t->left = depth > 0 ? build(depth - 1) : NULL;
  t->right = depth > 0 ? build(depth - 1) : NULL;
  return t;
}

static int check(const node *t) { return t == NULL ? 0 : 1 + check(t->left) + check(t->right); }

static void drop(node *t) {
  if (t == NULL) return;
  drop(t->left);
  drop(t->right);
  free(t);
}

int main(int argc, char **argv) {
  int max = argc > 1 ? atoi(argv[1]) : 10;
  node *stretch = build(max + 1);
  printf("%d\n", check(stretch));
  drop(stretch);
  node *kept = build(max);
  for (int depth = 4; depth <= max; depth += 2) {
    int count = 1 << (max - depth + 4), sum = 0;
    for (int i = 0; i < count; i++) {
      node *t = build(depth);
      sum += check(t);
      drop(t);
    }
    printf("%d %d %d\n", count, depth, sum);
  }
  printf("%d\n", check(kept));
  drop(kept);
  return 0;
}
