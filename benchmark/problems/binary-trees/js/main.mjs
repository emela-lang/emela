const build = (depth) => ({
  left: depth > 0 ? build(depth - 1) : null,
  right: depth > 0 ? build(depth - 1) : null,
});
const check = (t) => (t === null ? 0 : 1 + check(t.left) + check(t.right));

const max = Number(process.argv[2] ?? 10);
console.log(String(check(build(max + 1))));
const kept = build(max);
for (let depth = 4; depth <= max; depth += 2) {
  const count = 1 << (max - depth + 4);
  let sum = 0;
  for (let i = 0; i < count; i++) sum += check(build(depth));
  console.log(`${count} ${depth} ${sum}`);
}
console.log(String(check(kept)));
