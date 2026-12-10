// Integer loops: a sieve, Collatz sequences, and bit operations.
function sieve(n) {
  var flags = [];
  for (var i = 0; i <= n; i++) flags[i] = true;
  var count = 0;
  for (var p = 2; p <= n; p++) {
    if (flags[p]) {
      count++;
      for (var m = p + p; m <= n; m += p) flags[m] = false;
    }
  }
  return count;
}
function collatz(limit) {
  var best = 0;
  for (var s = 1; s < limit; s++) {
    var n = s, len = 0;
    while (n !== 1) {
      n = (n & 1) === 0 ? n >> 1 : 3 * n + 1;
      len++;
    }
    if (len > best) best = len;
  }
  return best;
}
function bits(n) {
  var x = 0x12345678, acc = 0;
  for (var i = 0; i < n; i++) {
    x ^= x << 13; x ^= x >>> 17; x ^= x << 5;
    acc = (acc + (x & 0xff) * (i % 7)) | 0;
  }
  return acc;
}
sieve(200000) + collatz(15000) + bits(400000);
