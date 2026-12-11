// The script of the worker of `worker.html`: it counts the prime numbers below a limit in parts, and it sends
// the progress after each part.
const isPrime = (n) => {
  if (n < 2) return false;
  for (let d = 2; d * d <= n; d++) {
    if (n % d === 0) return false;
  }
  return true;
};

onmessage = (e) => {
  const { limit } = e.data;
  const part = Math.ceil(limit / 4);
  let count = 0;
  for (let n = 0; n < limit; n++) {
    if (isPrime(n)) count++;
    if ((n + 1) % part === 0 && n + 1 < limit) postMessage({ kind: 'progress', limit, done: n + 1 });
  }
  postMessage({ kind: 'result', limit, done: limit, count });
};
