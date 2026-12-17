// A loop with i32 loads and stores over 64 KiB of memory. The same algorithm as memory-loop.js, in JavaScript.
function run(times) {
  const memory = new Int32Array(16384);
  let sum = 0;
  do {
    let p = 0;
    do {
      sum = (Math.imul(sum, 31) + (memory[p >> 2] ^ p)) | 0;
      memory[p >> 2] = sum;
      p = (p + 4) | 0;
    } while (p < 65536);
  } while (--times);
  return sum;
}
run(100);
