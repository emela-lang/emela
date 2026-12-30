function fannkuch(n) {
  const perm = new Array(n).fill(0), perm1 = new Array(n).fill(0), count = new Array(n).fill(0);
  let max = 0, sum = 0, index = 0, r = n;
  for (let i = 0; i < n; i++) perm1[i] = i;
  for (;;) {
    for (; r !== 1; r--) count[r - 1] = r;
    for (let i = 0; i < n; i++) perm[i] = perm1[i];
    let flips = 0, k;
    while ((k = perm[0]) !== 0) {
      for (let lo = 0, hi = k; lo < hi; lo++, hi--) { const t = perm[lo]; perm[lo] = perm[hi]; perm[hi] = t; }
      flips++;
    }
    if (flips > max) max = flips;
    sum += index % 2 === 0 ? flips : -flips;
    for (;;) {
      if (r === n) return [sum, max];
      const first = perm1[0];
      for (let i = 0; i < r; i++) perm1[i] = perm1[i + 1];
      perm1[r] = first;
      if (--count[r] > 0) break;
      r++;
    }
    index++;
  }
}
const [sum, max] = fannkuch(Number(process.argv[2] ?? 7));
console.log(`${sum}\n${max}`);
